//! Small helpers without extra dependencies.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use web_time::{SystemTime, UNIX_EPOCH};

/// "YYYY-MM-DD HH:MM UTC" from the system clock.
pub fn now_string() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02} UTC", rem / 3600, (rem % 3600) / 60)
}

/// Howard Hinnant's days-to-civil algorithm.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Format seconds as "1h 02m 03s" / "2m 03s" / "12.3s".
pub fn fmt_duration(s: f64) -> String {
    let t = s.max(0.0);
    if t < 60.0 {
        return format!("{t:.1}s");
    }
    let total = t.round() as u64;
    let (h, m, sec) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 { format!("{h}h {m:02}m {sec:02}s") } else { format!("{m}m {sec:02}s") }
}


// ---------------------------------------------------------------------------------------------
// Files handed in without a real path (the web build: uploads, the phone's file picker)
// ---------------------------------------------------------------------------------------------

static MEMORY_FILES: Mutex<Vec<(PathBuf, Arc<Vec<u8>>)>> = Mutex::new(Vec::new());

/// Keep a file's bytes under `path` so the importers can read it like a file on disk.
pub fn put_file(path: &Path, bytes: Vec<u8>) {
    if let Ok(mut m) = MEMORY_FILES.lock() {
        m.retain(|(p, _)| p != path);
        // A handful at most: drop the oldest past that.
        if m.len() >= 8 {
            m.remove(0);
        }
        m.push((path.to_path_buf(), Arc::new(bytes)));
    }
}

/// Read a file: one handed in with `put_file` first, else from disk.
pub fn read_file(path: &Path) -> std::io::Result<Vec<u8>> {
    if let Ok(m) = MEMORY_FILES.lock()
        && let Some((_, b)) = m.iter().find(|(p, _)| p == path)
    {
        return Ok(b.as_ref().clone());
    }
    std::fs::read(path)
}

/// `read_file` as text.
pub fn read_text(path: &Path) -> std::io::Result<String> {
    String::from_utf8(read_file(path)?).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Write a file without ever writing through a link: the bytes go into a brand-new file next
/// to it (creating a new file never follows a link), which is then renamed over the target
/// (a rename replaces a link at the target rather than following it). Also atomic: readers see
/// the old file or the whole new one, never half of it.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
    let tag = crate::control_auth::new_token();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", &tag[..12]));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let r = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = r.and_then(|_| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// `<stem>.<ext>`, or `<stem>-2.<ext>`… when that's taken by something else.
pub fn free_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut path = dir.join(format!("{stem}.{ext}"));
    let mut k = 2;
    while path.exists() {
        path = dir.join(format!("{stem}-{k}.{ext}"));
        k += 1;
    }
    path
}
