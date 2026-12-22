//! Work kept safe in case SheetForge doesn't close cleanly. Each running window keeps its own
//! file in `<config>/autosave/`, with a lock held for as long as the window runs. So two windows
//! never write over each other's work, and a file whose lock is free was left by a window that
//! crashed: that's the work to offer back at the next start.

use sheetforge_core::Document;
use std::fs::File;
use std::path::{Path, PathBuf};

/// This window's own file.
pub struct Slot {
    file: PathBuf,
    lock: PathBuf,
    /// Held, not used: closing it (or crashing) lets go of the lock.
    _held: File,
}

/// Unsaved work left behind by an earlier window.
pub struct Leftover {
    file: PathBuf,
    pub doc: Document,
    /// Minutes since it was written.
    pub age_min: u64,
}

fn dir(config: &Path) -> PathBuf {
    config.join("autosave")
}

impl Slot {
    /// None when there's nowhere to write (a browser, a full or read-only disk).
    pub fn new(config: &Path) -> Option<Slot> {
        if crate::files::WEB {
            return None;
        }
        let dir = dir(config);
        std::fs::create_dir_all(&dir).ok()?;
        // Locks left by windows that crashed with nothing unsaved.
        for lock in std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "lock")) {
            let old = lock.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() > 24 * 3600));
            if old && !lock.with_extension("sfg").exists() && !in_use(&lock) {
                let _ = std::fs::remove_file(&lock);
            }
        }
        let name = sheetforge_core::control_auth::new_token()[..12].to_string();
        let lock = dir.join(format!("{name}.lock"));
        let held = File::create_new(&lock).ok()?;
        held.try_lock().ok()?;
        Some(Slot { file: dir.join(format!("{name}.sfg")), lock, _held: held })
    }

    pub fn write(&self, doc: &Document) -> Result<(), String> {
        sheetforge_core::util::write_atomic(&self.file, doc.save_json().as_bytes()).map_err(|e| e.to_string())
    }

    /// The work is saved or not wanted: nothing to offer back.
    pub fn clear(&self) {
        let _ = std::fs::remove_file(&self.file);
    }

    /// A clean exit.
    pub fn close(self) {
        self.clear();
        let _ = std::fs::remove_file(&self.lock);
    }
}

/// Is the window this lock belongs to still running?
fn in_use(lock: &Path) -> bool {
    File::open(lock).is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
}

/// Unsaved work from windows that aren't running any more, newest first.
pub fn leftovers(config: &Path) -> Vec<Leftover> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir(config)).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "sfg") && !in_use(&p.with_extension("lock"))).collect();
    // Where earlier versions kept theirs.
    files.push(config.join("autosave.sfg"));
    let mut v: Vec<Leftover> = files
        .into_iter()
        .filter_map(|file| {
            let age_min = file.metadata().ok()?.modified().ok()?.elapsed().map_or(0, |d| d.as_secs() / 60);
            let doc = Document::load_json(&std::fs::read_to_string(&file).ok()?).ok()?;
            Some(Leftover { file, doc, age_min })
        })
        .filter(|l| !l.doc.entities.is_empty())
        .collect();
    v.sort_by_key(|l| l.age_min);
    v
}

/// The browser has no files: there, unsaved work is one text in the page's own storage, written
/// whenever the page saves its settings (every half minute, and when it's closed or hidden).
pub fn to_text(doc: &Document) -> String {
    let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    format!("{now}\n{}", doc.save_json())
}

pub fn from_text(s: &str) -> Option<Leftover> {
    let (at, json) = s.split_once('\n')?;
    let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let doc = Document::load_json(json).ok()?;
    (!doc.entities.is_empty()).then(|| Leftover { file: PathBuf::new(), doc, age_min: now.saturating_sub(at.parse().unwrap_or(now)) / 60 })
}

impl Leftover {
    pub fn delete(&self) {
        let _ = std::fs::remove_file(&self.file);
        let _ = std::fs::remove_file(self.file.with_extension("lock"));
    }

    /// "5 minutes ago"
    pub fn age(&self) -> String {
        let n = |k: u64, what: &str| format!("{k} {what}{} ago", if k == 1 { "" } else { "s" });
        match self.age_min {
            0 => "just now".into(),
            m if m < 120 => n(m, "minute"),
            m if m < 48 * 60 => n(m / 60, "hour"),
            m => n(m / 60 / 24, "day"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsaved_work_survives_as_text() {
        let mut d = Document::default();
        assert!(from_text(&to_text(&d)).is_none(), "an empty drawing isn't worth offering");
        assert!(from_text("").is_none());
        let l = d.default_layer();
        d.add_entity(l, vec![sheetforge_core::Contour::circle(sheetforge_core::geom::v2(5.0, 5.0), 2.0)], None);
        let back = from_text(&to_text(&d)).unwrap();
        assert_eq!((back.doc.entities.len(), back.age_min), (1, 0));
    }

    #[test]
    fn only_work_from_a_window_that_is_gone_is_offered_back() {
        let config = std::env::temp_dir().join(format!("sf-autosave-{}", sheetforge_core::control_auth::new_token()));
        let mut doc = Document::default();
        let l = doc.default_layer();
        doc.add_entity(l, vec![sheetforge_core::Contour::circle(sheetforge_core::geom::v2(10.0, 10.0), 5.0)], None);
        let (a, b) = (Slot::new(&config).unwrap(), Slot::new(&config).unwrap());
        a.write(&doc).unwrap();
        b.write(&doc).unwrap();
        assert_eq!(leftovers(&config).len(), 0, "both windows are still open");
        // One closes properly, the other crashes (its lock goes, its file stays).
        a.close();
        drop(b);
        let left = leftovers(&config);
        assert_eq!(left.len(), 1);
        assert!(left[0].doc == doc);
        left[0].delete();
        assert_eq!(leftovers(&config).len(), 0);
        std::fs::remove_dir_all(&config).unwrap();
    }
}
