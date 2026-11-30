//! Roles and the authorisation rule shared by agent and clients.
//!
//! See `docs/adr/0011-secure-channel-and-pairing.md`.

use serde::{Deserialize, Serialize};

/// Role granted to a paired device. Ordered: `Viewer < Operator < Admin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Role {
    /// Read-only: metrics, container list, logs.
    Viewer,
    /// Viewer + non-destructive container actions (start, stop, restart).
    Operator,
    /// Operator + destructive actions and device management.
    Admin,
}

/// Something a session may ask the agent to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Read metrics and host information.
    ReadMetrics,
    /// Start, stop or restart a container (M4).
    ContainerControl,
    /// Remove a container or other destructive operations (M4).
    ContainerDestructive,
    /// List, promote or revoke paired devices.
    ManageDevices,
}

impl Action {
    /// Minimum role required for this action.
    pub const fn required_role(self) -> Role {
        match self {
            Self::ReadMetrics => Role::Viewer,
            Self::ContainerControl => Role::Operator,
            Self::ContainerDestructive | Self::ManageDevices => Role::Admin,
        }
    }
}

/// Whether `role` may perform `action`.
pub fn authorize(role: Role, action: Action) -> bool {
    role >= action.required_role()
}

impl Role {
    /// Lower-case name (`viewer`, `operator`, `admin`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Operator => "operator",
            Self::Admin => "admin",
        }
    }

    /// Parses a lower-case role name.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "viewer" => Some(Self::Viewer),
            "operator" => Some(Self::Operator),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorisation_matrix() {
        use Action::{ContainerControl, ContainerDestructive, ManageDevices, ReadMetrics};
        let expect = [
            (Role::Viewer, [true, false, false, false]),
            (Role::Operator, [true, true, false, false]),
            (Role::Admin, [true, true, true, true]),
        ];
        for (role, allowed) in expect {
            let actions = [
                ReadMetrics,
                ContainerControl,
                ContainerDestructive,
                ManageDevices,
            ];
            for (action, ok) in actions.into_iter().zip(allowed) {
                assert_eq!(authorize(role, action), ok, "{role:?} {action:?}");
            }
        }
    }

    #[test]
    fn names_roundtrip() {
        for r in [Role::Viewer, Role::Operator, Role::Admin] {
            assert_eq!(Role::parse(r.as_str()), Some(r));
        }
        assert_eq!(Role::parse("root"), None);
    }
}
