//! A secret for the app's local control port.
//!
//! The running app listens on 127.0.0.1 so the MCP server, `sheetforge send` and CAD add-ins can
//! drive it. Loopback alone isn't private: other user accounts on the same computer, sandboxed
//! apps and even web pages can reach it. So the app makes a random token at start-up and keeps
//! it in a file only this user can read (`<config>/control-token`); every request must carry it.

use std::path::{Path, PathBuf};

pub const TOKEN_FILE: &str = "control-token";

pub fn token_path(config_dir: &Path) -> PathBuf {
    config_dir.join(TOKEN_FILE)
}

/// 256 random bits from the operating system's secure random source, as hex.
pub fn new_token() -> String {
    let mut b = [0u8; 32];
    if getrandom::fill(&mut b).is_err() {
        // No OS randomness (shouldn't happen): fall back to hashing with per-process random keys.
        use std::collections::hash_map::RandomState;
        use std::hash::{BuildHasher, Hasher};
        for (i, chunk) in b.chunks_mut(8).enumerate() {
            let mut h = RandomState::new().build_hasher();
            h.write_usize(i);
            h.write_u128(web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
            chunk.copy_from_slice(&h.finish().to_le_bytes());
        }
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Save the token where only this user can read it. Written to a private temporary file first
/// and then renamed over the old one, so there's never a moment with no token or a readable one.
/// (On Windows the config folder under %APPDATA% is already private to the user.)
pub fn write_token(config_dir: &Path, token: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir)?;
    let path = token_path(config_dir);
    let tmp = config_dir.join(format!("{TOKEN_FILE}.{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    use std::io::Write;
    let mut f = opts.open(&tmp)?;
    f.write_all(token.as_bytes())?;
    f.sync_all()?;
    drop(f);
    // rename replaces a link at `path` rather than writing through it.
    std::fs::rename(&tmp, &path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

pub fn read_token(config_dir: &Path) -> Option<String> {
    std::fs::read_to_string(token_path(config_dir)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Compare without stopping at the first difference (no timing hint about the token).
pub fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Default config folder (same rules as the app): $SHEETFORGE_CONFIG, else %APPDATA%\SheetForge
/// on Windows, else $XDG_CONFIG_HOME/sheetforge or ~/.config/sheetforge.
pub fn default_config_dir() -> PathBuf {
    if let Ok(x) = std::env::var("SHEETFORGE_CONFIG") {
        return PathBuf::from(x);
    }
    #[cfg(windows)]
    if let Ok(a) = std::env::var("APPDATA") {
        return PathBuf::from(a).join("SheetForge");
    }
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME") {
        return PathBuf::from(x).join("sheetforge");
    }
    std::env::var("HOME").map(|h| PathBuf::from(h).join(".config/sheetforge")).unwrap_or_else(|_| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_private_and_unique() {
        let a = new_token();
        let b = new_token();
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert!(same(&a, &a.clone()) && !same(&a, &b) && !same(&a, "x"));
        let dir = std::env::temp_dir().join(format!("sf-token-test-{}", std::process::id()));
        write_token(&dir, &a).unwrap();
        assert_eq!(read_token(&dir).as_deref(), Some(a.as_str()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(token_path(&dir)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        // Rewriting replaces it.
        write_token(&dir, &b).unwrap();
        assert_eq!(read_token(&dir).as_deref(), Some(b.as_str()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
