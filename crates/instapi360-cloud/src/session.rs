//! Session / token state and the pluggable persistence trait.
//!
//! A [`Session`] holds the tokens returned by login. Persistence is delegated
//! to a [`SessionStore`] the caller provides — the CLI uses a JSON file (and
//! optionally the OS keyring); a future Android build uses
//! `EncryptedSharedPreferences`. Keeping this behind a trait keeps the core crate
//! free of any filesystem assumption.

use serde::{Deserialize, Serialize};

/// The bearer material for authenticated requests.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    /// Sent as `X-User-Token`.
    pub user_token: String,
    /// Unix seconds at which `user_token` expires, if known.
    pub expires_at: Option<i64>,
    /// The account id this session belongs to (for cache/scoping).
    pub user_id: Option<String>,
}

impl Session {
    /// Build a session from just a captured `X-User-Token` (auth strategy 5c).
    pub fn from_token(user_token: impl Into<String>) -> Self {
        Session {
            user_token: user_token.into(),
            expires_at: None,
            user_id: None,
        }
    }

    /// True when the token is known to be expired at `now_unix`.
    #[must_use]
    pub fn is_expired(&self, now_unix: i64) -> bool {
        self.expires_at.is_some_and(|e| now_unix >= e)
    }
}

/// Persistence for a [`Session`]. Implementations decide *where* (file, keyring,
/// Android secure storage). All methods are synchronous and cheap.
pub trait SessionStore: Send + Sync {
    /// Reads the stored session. Returns `Ok(None)` when no session is stored.
    ///
    /// # Errors
    ///
    /// Returns an error when the store exists but cannot be read or decoded.
    fn load(&self) -> crate::Result<Option<Session>>;

    /// Stores `session` and replaces any session stored before.
    ///
    /// # Errors
    ///
    /// Returns an error when the session cannot be encoded or written.
    fn save(&self, session: &Session) -> crate::Result<()>;

    /// Removes the stored session. Removing a session that does not exist is not an error.
    ///
    /// # Errors
    ///
    /// Returns an error when the store exists but cannot be removed.
    fn clear(&self) -> crate::Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_token_and_expiry_boundary() {
        let mut s = Session::from_token("t");
        assert_eq!(s.user_token, "t");
        assert!(!s.is_expired(i64::MAX), "unknown expiry is not expired");
        s.expires_at = Some(100);
        assert!(!s.is_expired(99));
        assert!(s.is_expired(100));
        assert!(s.is_expired(101));
    }

    #[test]
    fn old_session_file_with_refresh_token_still_loads() {
        let s: Session = serde_json::from_str(
            r#"{"user_token":"t","refresh_token":null,"expires_at":1,"user_id":null}"#,
        )
        .unwrap();
        assert_eq!((s.user_token.as_str(), s.expires_at), ("t", Some(1)));
    }

    #[test]
    fn json_round_trip() {
        let mut s = Session::from_token("t");
        s.expires_at = Some(5);
        s.user_id = Some("u".into());
        let back: Session = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(
            (back.user_token, back.expires_at, back.user_id),
            ("t".into(), Some(5), Some("u".into()))
        );
    }
}
