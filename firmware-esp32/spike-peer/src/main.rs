//! Host-side peer for the M0 ESP32 spike: accepts TCP connections, runs a
//! Noise `XX` handshake as responder and answers one encrypted "ping".
//!
//! Usage: `cargo run --release -- [bind-addr]` (default `0.0.0.0:7878`).
//! Throw-away code: the real transport is designed in Milestone 3.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

const NOISE_PARAMS: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";
const MAX_FRAME: usize = 1024;

fn main() -> Res<()> {
    let bind = std::env::args().nth(1).unwrap_or_else(|| "0.0.0.0:7878".into());
    let listener = TcpListener::bind(&bind)?;
    eprintln!("spike-peer listening on {bind} ({NOISE_PARAMS})");
    for stream in listener.incoming() {
        let stream = stream?;
        let peer = stream.peer_addr()?;
        match serve(stream) {
            Ok(ms) => eprintln!("{peer}: handshake + round trip ok in {ms} ms"),
            Err(e) => eprintln!("{peer}: error: {e}"),
        }
    }
    Ok(())
}

fn serve(mut stream: TcpStream) -> Res<u128> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let t0 = Instant::now();
    let builder = snow::Builder::new(NOISE_PARAMS.parse()?);
    let keys = builder.generate_keypair()?;
    let mut hs = builder.local_private_key(&keys.private)?.build_responder()?;
    let (mut msg, mut payload) = (vec![0u8; MAX_FRAME], vec![0u8; MAX_FRAME]);

    hs.read_message(&recv(&mut stream)?, &mut payload)?; // <- e
    let n = hs.write_message(&[], &mut msg)?; // -> e, ee, s, es
    send(&mut stream, &msg[..n])?;
    hs.read_message(&recv(&mut stream)?, &mut payload)?; // <- s, se

    let mut transport = hs.into_transport_mode()?;
    let n = transport.read_message(&recv(&mut stream)?, &mut payload)?;
    eprintln!("received {:?}", String::from_utf8_lossy(&payload[..n]));
    let n = transport.write_message(b"pong", &mut msg)?;
    send(&mut stream, &msg[..n])?;
    Ok(t0.elapsed().as_millis())
}

fn send(stream: &mut TcpStream, data: &[u8]) -> Res<()> {
    stream.write_all(&u16::try_from(data.len())?.to_be_bytes())?;
    stream.write_all(data)?;
    Ok(())
}

fn recv(stream: &mut TcpStream) -> Res<Vec<u8>> {
    let mut len = [0u8; 2];
    stream.read_exact(&mut len)?;
    let len = usize::from(u16::from_be_bytes(len));
    if len > MAX_FRAME {
        return Err(format!("frame too large: {len}").into());
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf)?;
    Ok(buf)
}
