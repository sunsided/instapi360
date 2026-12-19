//! File-backed [`SessionStore`] and config-dir helpers for the CLI.

use std::io::Write;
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
    /// Reads the config at `path`. A missing or corrupt file gives the default config.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Writes the config to `path`, owner-only and atomic (see [`write_private`]).
    ///
    /// # Errors
    ///
    /// Returns an error when the config cannot be encoded or written.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        write_private(path, &serde_json::to_vec_pretty(self)?)
    }
}

/// Write `bytes` to `path` via a temp file and a rename, so a crash never
/// leaves a half-written file. On unix the file is readable by the owner only.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    // A stale temp file may carry looser permissions: never reuse it.
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

/// Restrict an existing file to its owner (files written by older versions
/// were world-readable). No-op off unix.
fn make_private(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)?.permissions().mode();
        if mode & 0o077 != 0 {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// A random, locally administered MAC-format equipment code. The API accepts
/// any stable value; a random one avoids sending a real hardware id.
pub fn generate_equipment_code() -> String {
    use std::hash::{BuildHasher, Hasher};
    // RandomState is seeded from OS randomness; mixing in the time only adds
    // uniqueness. Not a secret, so no crypto RNG is needed.
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    if let Ok(d) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        h.write_u128(d.as_nanos());
    }
    let mut b = h.finish().to_be_bytes();
    b[0] = (b[0] & 0xFE) | 0x02; // unicast, locally administered
    b[..6]
        .iter()
        .map(|x| format!("{x:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Stores the session as JSON under the user's config dir.
pub struct FileSessionStore {
    /// The session file, normally `<config dir>/session.json`.
    path: PathBuf,
}

impl FileSessionStore {
    /// A store for the session file at `path`. Nothing is read or written yet.
    pub fn new(path: PathBuf) -> Self {
        FileSessionStore { path }
    }

    /// The path of the session file.
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl SessionStore for FileSessionStore {
    fn load(&self) -> CloudResult<Option<Session>> {
        match std::fs::read(&self.path) {
            Ok(bytes) => {
                make_private(&self.path)?;
                let s: Session = serde_json::from_slice(&bytes)?;
                Ok(Some(s))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&self, session: &Session) -> CloudResult<()> {
        write_private(&self.path, &serde_json::to_vec_pretty(session)?)?;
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
    fn session_file_is_private_and_replaced_atomically() {
        let dir = tmp("perm");
        let p = dir.join("session.json");
        // A stale, world-readable temp file must not be reused.
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("session.json.tmp"), b"stale").unwrap();
        let store = FileSessionStore::new(p.clone());
        store.save(&Session::from_token("a")).unwrap();
        store.save(&Session::from_token("b")).unwrap();
        assert_eq!(store.load().unwrap().unwrap().user_token, "b");
        assert!(!dir.join("session.json.tmp").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&p).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn loading_tightens_an_old_world_readable_session_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp("old");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("session.json");
        std::fs::write(&p, br#"{"user_token":"t"}"#).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o664)).unwrap();
        FileSessionStore::new(p.clone()).load().unwrap().unwrap();
        let mode = std::fs::metadata(&p).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn generated_equipment_code_is_random_local_mac() {
        let m = generate_equipment_code();
        assert_eq!(m.len(), 17);
        assert_eq!(m.matches(':').count(), 5);
        let first = u8::from_str_radix(&m[..2], 16).unwrap();
        assert_eq!(first & 0x03, 0x02, "unicast + locally administered");
        assert_ne!(m, generate_equipment_code());
    }
}
