//! SPAKE2 pairing bound to the Noise handshake (ADR-0011).
//!
//! Sans-IO: the two sides exchange the byte strings produced here inside an
//! established Noise XX session.
//!
//! ```text
//! client (A)                                   agent (B)
//! ClientPairing::start  ── spake2_a ─────────▶ AgentPairing::respond
//!                       ◀─ spake2_b, confirm_B ─
//! ClientPairing::finish ── confirm_A ────────▶ AgentPending::verify
//! ```
//!
//! `K` is the SPAKE2 key with identities = the two static public keys;
//! `confirm_X = HMAC-SHA256(K, label_X ‖ handshake_hash)`. A man in the middle
//! terminating two Noise sessions sees two different handshake hashes and can
//! only guess the code online, one guess per session.

use core::fmt;

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use spake2::{Ed25519Group, Identity, Password, Spake2};
use zeroize::Zeroizing;

use crate::identity::PublicKey;

/// Number of digits of a pairing code.
pub const CODE_DIGITS: usize = 6;

const LABEL_AGENT: &[u8] = b"quasar/v0/pair/agent";
const LABEL_CLIENT: &[u8] = b"quasar/v0/pair/client";

/// A one-time numeric pairing code (6 decimal digits).
#[derive(Clone, PartialEq, Eq)]
pub struct PairingCode(Zeroizing<String>);

impl PairingCode {
    /// Generates a uniformly random code.
    ///
    /// # Errors
    /// Fails only if the operating system cannot provide random bytes.
    pub fn generate() -> Result<Self, getrandom::Error> {
        // Rejection sampling: uniform over 0..10^6.
        loop {
            let mut buf = [0u8; 4];
            getrandom::fill(&mut buf)?;
            let v = u32::from_le_bytes(buf) & 0x00FF_FFFF; // 0..16_777_216
            if v < 16_000_000 {
                return Ok(Self(Zeroizing::new(format!("{:06}", v % 1_000_000))));
            }
        }
    }

    /// Parses user input: exactly 6 ASCII digits, spaces and dashes ignored.
    pub fn parse(input: &str) -> Option<Self> {
        let digits: String = input.chars().filter(|c| !matches!(c, ' ' | '-')).collect();
        (digits.len() == CODE_DIGITS && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| Self(Zeroizing::new(digits)))
    }

    /// The digits (to display them to the user).
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PairingCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PairingCode(******)")
    }
}

/// Pairing failure. Deliberately uninformative towards the peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PairingError {
    /// Malformed SPAKE2 message.
    #[error("malformed pairing message")]
    Malformed,
    /// Key confirmation failed: wrong code or man in the middle.
    #[error("pairing confirmation failed")]
    ConfirmationFailed,
}

fn confirm(key: &[u8], label: &[u8], handshake_hash: &[u8]) -> [u8; 32] {
    // HMAC accepts keys of any length; `new_from_slice` cannot fail here.
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key)
        .unwrap_or_else(|_| unreachable!("HMAC accepts any key length"));
    mac.update(label);
    mac.update(handshake_hash);
    mac.finalize().into_bytes().into()
}

fn verify(key: &[u8], label: &[u8], handshake_hash: &[u8], tag: &[u8; 32]) -> bool {
    let Ok(mut mac) = <Hmac<Sha256> as KeyInit>::new_from_slice(key) else {
        return false;
    };
    mac.update(label);
    mac.update(handshake_hash);
    mac.verify_slice(tag).is_ok() // constant time
}

/// Client side, waiting for the agent's reply.
pub struct ClientPairing {
    spake: Spake2<Ed25519Group>,
    handshake_hash: Vec<u8>,
}

impl ClientPairing {
    /// Starts pairing. Returns the state and the SPAKE2 message to send.
    pub fn start(
        code: &PairingCode,
        client: &PublicKey,
        agent: &PublicKey,
        handshake_hash: &[u8],
    ) -> (Self, Vec<u8>) {
        let (spake, msg) = Spake2::<Ed25519Group>::start_a(
            &Password::new(code.as_str().as_bytes()),
            &Identity::new(&client.0),
            &Identity::new(&agent.0),
        );
        (
            Self {
                spake,
                handshake_hash: handshake_hash.to_vec(),
            },
            msg,
        )
    }

    /// Processes the agent reply; on success returns the client confirmation.
    ///
    /// # Errors
    /// [`PairingError`] if the message is malformed or the agent confirmation
    /// does not verify (wrong code or man in the middle).
    pub fn finish(
        self,
        agent_msg: &[u8],
        agent_confirm: &[u8; 32],
    ) -> Result<[u8; 32], PairingError> {
        let key = Zeroizing::new(
            self.spake
                .finish(agent_msg)
                .map_err(|_| PairingError::Malformed)?,
        );
        if !verify(&key, LABEL_AGENT, &self.handshake_hash, agent_confirm) {
            return Err(PairingError::ConfirmationFailed);
        }
        Ok(confirm(&key, LABEL_CLIENT, &self.handshake_hash))
    }
}

/// Agent side, waiting for the client confirmation.
pub struct AgentPending {
    key: Zeroizing<Vec<u8>>,
    handshake_hash: Vec<u8>,
}

/// Agent side entry point.
pub struct AgentPairing;

impl AgentPairing {
    /// Answers a client's first message. Returns the pending state, the SPAKE2
    /// message and the agent confirmation to send back.
    ///
    /// # Errors
    /// [`PairingError::Malformed`] if the client message is invalid.
    pub fn respond(
        code: &PairingCode,
        client: &PublicKey,
        agent: &PublicKey,
        handshake_hash: &[u8],
        client_msg: &[u8],
    ) -> Result<(AgentPending, Vec<u8>, [u8; 32]), PairingError> {
        let (spake, msg) = Spake2::<Ed25519Group>::start_b(
            &Password::new(code.as_str().as_bytes()),
            &Identity::new(&client.0),
            &Identity::new(&agent.0),
        );
        let key = Zeroizing::new(
            spake
                .finish(client_msg)
                .map_err(|_| PairingError::Malformed)?,
        );
        let tag = confirm(&key, LABEL_AGENT, handshake_hash);
        Ok((
            AgentPending {
                key,
                handshake_hash: handshake_hash.to_vec(),
            },
            msg,
            tag,
        ))
    }
}

impl AgentPending {
    /// Verifies the client confirmation.
    ///
    /// # Errors
    /// [`PairingError::ConfirmationFailed`] on a wrong code or a MITM.
    pub fn verify(self, client_confirm: &[u8; 32]) -> Result<(), PairingError> {
        if verify(
            &self.key,
            LABEL_CLIENT,
            &self.handshake_hash,
            client_confirm,
        ) {
            Ok(())
        } else {
            Err(PairingError::ConfirmationFailed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DeviceIdentity;

    fn keys() -> (PublicKey, PublicKey) {
        (
            DeviceIdentity::generate().unwrap().public_key(),
            DeviceIdentity::generate().unwrap().public_key(),
        )
    }

    fn run(
        client_code: &str,
        agent_code: &str,
        client_hh: &[u8],
        agent_hh: &[u8],
    ) -> Result<(), PairingError> {
        let (c, a) = keys();
        let cc = PairingCode::parse(client_code).unwrap();
        let ac = PairingCode::parse(agent_code).unwrap();
        let (client, msg_a) = ClientPairing::start(&cc, &c, &a, client_hh);
        let (pending, msg_b, confirm_b) = AgentPairing::respond(&ac, &c, &a, agent_hh, &msg_a)?;
        let confirm_a = client.finish(&msg_b, &confirm_b)?;
        pending.verify(&confirm_a)
    }

    #[test]
    fn same_code_same_session_succeeds() {
        run("123456", "123456", b"hh", b"hh").unwrap();
    }

    #[test]
    fn wrong_code_fails_on_the_client() {
        assert_eq!(
            run("123456", "654321", b"hh", b"hh"),
            Err(PairingError::ConfirmationFailed)
        );
    }

    /// A MITM relaying SPAKE2 between two different Noise sessions (different
    /// handshake hashes) is detected even with the right code.
    #[test]
    fn different_handshake_hash_fails() {
        assert_eq!(
            run("123456", "123456", b"session-1", b"session-2"),
            Err(PairingError::ConfirmationFailed)
        );
    }

    #[test]
    fn forged_client_confirmation_is_rejected() {
        let (c, a) = keys();
        let code = PairingCode::parse("111111").unwrap();
        let (_client, msg_a) = ClientPairing::start(&code, &c, &a, b"hh");
        let (pending, _, _) = AgentPairing::respond(&code, &c, &a, b"hh", &msg_a).unwrap();
        assert_eq!(
            pending.verify(&[0u8; 32]),
            Err(PairingError::ConfirmationFailed)
        );
    }

    #[test]
    fn malformed_messages_are_rejected() {
        let (c, a) = keys();
        let code = PairingCode::parse("111111").unwrap();
        assert!(AgentPairing::respond(&code, &c, &a, b"hh", b"short").is_err());
        assert!(AgentPairing::respond(&code, &c, &a, b"hh", &[0xFF; 33]).is_err());
    }

    #[test]
    fn code_parsing_and_generation() {
        assert_eq!(PairingCode::parse("123 456").unwrap().as_str(), "123456");
        assert_eq!(PairingCode::parse("123-456").unwrap().as_str(), "123456");
        for bad in ["12345", "1234567", "12a456", "", "１２３４５６"] {
            assert!(PairingCode::parse(bad).is_none(), "{bad}");
        }
        for _ in 0..100 {
            let c = PairingCode::generate().unwrap();
            assert!(PairingCode::parse(c.as_str()).is_some());
        }
        assert_eq!(
            format!("{:?}", PairingCode::parse("123456").unwrap()),
            "PairingCode(******)"
        );
    }
}
