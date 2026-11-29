//! Office 2-tier RBAC (spec §7).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{TriageError, TriageErrorCode};

/// Role names are identical to the `role_acl` values used by Module #2.
pub const ROLE_USER_KANTOR: &str = "user_kantor";
pub const ROLE_ADMIN_SOP: &str = "admin_sop";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    UserKantor,
    AdminSop,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::UserKantor => ROLE_USER_KANTOR,
            Role::AdminSop => ROLE_ADMIN_SOP,
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            ROLE_USER_KANTOR => Some(Role::UserKantor),
            ROLE_ADMIN_SOP => Some(Role::AdminSop),
            _ => None,
        }
    }

    pub fn is_admin(self) -> bool {
        matches!(self, Role::AdminSop)
    }
}

impl std::fmt::Display for Role {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Authenticated caller identity derived only from a verified access token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub user_id: Uuid,
    pub username: String,
    pub role: Role,
    pub family_id: Uuid,
}

impl Principal {
    pub fn new(user_id: Uuid, username: impl Into<String>, role: Role, family_id: Uuid) -> Self {
        Self {
            user_id,
            username: username.into(),
            role,
            family_id,
        }
    }

    pub fn require_admin(&self) -> Result<(), TriageError> {
        if self.role.is_admin() {
            Ok(())
        } else {
            Err(TriageError::new(
                TriageErrorCode::Forbidden,
                "admin_sop role required",
            ))
        }
    }
}
