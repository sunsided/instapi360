//! File-backed [`SessionStore`] and config-dir helpers for the CLI.

use std::path::{Path, PathBuf};

use instapi360_cloud::{Result as CloudResult, Session, SessionStore};
use serde::{Deserialize, Serialize};

/// Small persisted CLI config (non-secret), e.g. the equipment code so it need
/// not be re-typed. Stored as JSON next to the session file.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct AppConfig {
    /// `X-Equipment-Code` to send (a MAC-format id).
    pub equipment_code: Option<String>,
}

impl AppConfig {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_vec_pretty(self).unwrap_or_default())
    }
}

/// Best-effort detect the host's primary MAC as a MAC-format equipment code.
/// Any stable value is accepted by the API; this avoids hardcoding a real one.
pub fn detect_equipment_code() -> Option<String> {
    let iface_dir = std::fs::read_dir("/sys/class/net").ok()?;
    let mut macs: Vec<String> = iface_dir
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name() != "lo")
        .filter_map(|e| std::fs::read_to_string(e.path().join("address")).ok())
        .map(|s| s.trim().to_uppercase())
        .filter(|m| m.len() == 17 && m != "00:00:00:00:00:00")
        .collect();
    macs.sort();
    macs.into_iter().next()
}

/// Stores the session as JSON under the user's config dir.
pub struct FileSessionStore {
    path: PathBuf,
}

impl FileSessionStore {
    pub fn new(path: PathBuf) -> Self {
        FileSessionStore { path }
    }
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl SessionStore for FileSessionStore {
    fn load(&self) -> CloudResult<Option<Session>> {
        match std::fs::read(&self.path) {
            Ok(bytes) => {
                let s: Session = serde_json::from_slice(&bytes)?;
                Ok(Some(s))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&self, session: &Session) -> CloudResult<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let bytes = serde_json::to_vec_pretty(session)?;
        std::fs::write(&self.path, bytes)?;
        Ok(())
    }

    fn clear(&self) -> CloudResult<()> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("instapi360-store-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn session_store_round_trip_and_clear() {
        let dir = tmp("rt");
        let store = FileSessionStore::new(dir.join("nested").join("session.json"));
        assert!(
            store.load().unwrap().is_none(),
            "missing file is no session"
        );
        let mut s = Session::from_token("t");
        s.expires_at = Some(9);
        store.save(&s).unwrap();
        let back = store.load().unwrap().unwrap();
        assert_eq!((back.user_token.as_str(), back.expires_at), ("t", Some(9)));
        store.clear().unwrap();
        assert!(!store.path().exists());
        store.clear().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_session_file_is_an_error() {
        let dir = tmp("bad");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("session.json");
        std::fs::write(&p, b"not json").unwrap();
        assert!(FileSessionStore::new(p).load().is_err());
        // A directory where the file should be is an I/O error, not "none".
        assert!(FileSessionStore::new(dir.clone()).load().is_err());
        assert!(FileSessionStore::new(dir.clone()).clear().is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn app_config_round_trip_and_defaults() {
        let dir = tmp("cfg");
        let p = dir.join("a").join("config.json");
        assert!(AppConfig::load(&p).equipment_code.is_none());
        AppConfig {
            equipment_code: Some("AA:BB:CC:DD:EE:FF".into()),
        }
        .save(&p)
        .unwrap();
        assert_eq!(
            AppConfig::load(&p).equipment_code.as_deref(),
            Some("AA:BB:CC:DD:EE:FF")
        );
        std::fs::write(&p, b"{garbage").unwrap();
        assert!(
            AppConfig::load(&p).equipment_code.is_none(),
            "corrupt config falls back to default"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn detected_equipment_code_is_mac_shaped() {
        if let Some(m) = detect_equipment_code() {
            assert_eq!(m.len(), 17);
            assert_eq!(m, m.to_uppercase());
            assert_ne!(m, "00:00:00:00:00:00");
        }
    }
}
