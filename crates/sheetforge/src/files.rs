//! Opening and saving files on the desktop (native dialogs) and in a browser (the phone's or
//! browser's file picker, and downloads).
//!
//! The rest of the app works with paths. In the browser a picked file has no real path: its
//! bytes are kept in memory under `/upload/<name>` (see `sheetforge_core::util::put_file`), and
//! the usual open/import code reads it from there. Saving "to a path" downloads the file.

use std::path::{Path, PathBuf};

/// What a picked file is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Open anything (project, drawing, image, G-code).
    Open,
    /// Trace a picture.
    Trace,
    /// A reference picture under the drawing.
    Underlay,
}

pub type Filters<'a> = &'a [(&'a str, &'a [&'a str])];

pub const IMAGES: &[&str] = &["png", "jpg", "jpeg", "bmp", "webp", "gif"];

/// Ask for a file. On the desktop the answer comes back at once; in a browser the picker runs
/// in the background and the file arrives through `take_picked` a moment later.
pub fn pick(kind: Pick, filters: Filters, ctx: &egui::Context) -> Option<PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (kind, ctx);
        let mut d = rfd::FileDialog::new();
        for (name, exts) in filters {
            d = d.add_filter(*name, exts);
        }
        d.pick_file()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let mut d = rfd::AsyncFileDialog::new();
        for (name, exts) in filters {
            d = d.add_filter(*name, exts);
        }
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            if let Some(h) = d.pick_file().await {
                let bytes = h.read().await;
                let path = PathBuf::from(format!("/upload/{}", h.file_name()));
                sheetforge_core::util::put_file(&path, bytes);
                PICKED.with(|p| p.borrow_mut().push((kind, path)));
                ctx.request_repaint();
            }
        });
        None
    }
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static PICKED: std::cell::RefCell<Vec<(Pick, PathBuf)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Files dropped on the browser window: read them in the background, then open them.
#[cfg(target_arch = "wasm32")]
pub fn read_dropped(handles: Vec<egui::DroppedFileHandle>, ctx: &egui::Context) {
    let ctx = ctx.clone();
    wasm_bindgen_futures::spawn_local(async move {
        for h in handles {
            let name = h.path().file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "dropped".into());
            if let Ok(bytes) = h.bytes_async().await {
                let path = PathBuf::from(format!("/upload/{name}"));
                sheetforge_core::util::put_file(&path, bytes);
                PICKED.with(|p| p.borrow_mut().push((Pick::Open, path)));
            }
        }
        ctx.request_repaint();
    });
}

/// Files the browser's picker has handed over since last time.
pub fn take_picked() -> Vec<(Pick, PathBuf)> {
    #[cfg(target_arch = "wasm32")]
    {
        PICKED.with(|p| std::mem::take(&mut *p.borrow_mut()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        vec![]
    }
}

/// Where to save. Desktop: a save dialog (None = cancelled). Browser: no dialog; the file is
/// downloaded under `default_name` when it's written.
pub fn save_path(title: Option<&str>, filters: Filters, default_name: &str) -> Option<PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut d = rfd::FileDialog::new().set_file_name(default_name);
        if let Some(t) = title {
            d = d.set_title(t);
        }
        for (name, exts) in filters {
            d = d.add_filter(*name, exts);
        }
        d.save_file()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (title, filters);
        Some(PathBuf::from(format!("/download/{default_name}")))
    }
}

/// Write a file, all of it or nothing: a full disk or a crash can't leave half a program or half
/// a project where the good one was. In the browser this downloads it (to the phone's Downloads, or wherever the
/// browser saves files).
pub fn write(path: &Path, bytes: impl AsRef<[u8]>) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        // A link the user keeps (to a synced folder, say) stays one: write the file it points to.
        let real = std::fs::canonicalize(path);
        sheetforge_core::util::write_atomic(real.as_deref().unwrap_or(path), bytes.as_ref()).map_err(|e| e.to_string())
    }
    #[cfg(target_arch = "wasm32")]
    {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "download".into());
        download(&name, bytes.as_ref())
    }
}

/// "Saved …" for the status bar: the full path on the desktop, the file name in a browser.
pub fn shown(path: &Path) -> String {
    if WEB {
        format!("Downloaded {}", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
    } else {
        format!("Saved {}", path.display())
    }
}

/// Hand bytes to the browser as a download.
#[cfg(target_arch = "wasm32")]
fn download(name: &str, bytes: &[u8]) -> Result<(), String> {
    use wasm_bindgen::JsCast;
    let err = |e: wasm_bindgen::JsValue| format!("download failed: {e:?}");
    let arr = js_sys::Uint8Array::from(bytes);
    let parts = js_sys::Array::new();
    parts.push(&arr.buffer());
    let opts = web_sys::BlobPropertyBag::new();
    opts.set_type("application/octet-stream");
    let blob = web_sys::Blob::new_with_buffer_source_sequence_and_options(&parts, &opts).map_err(err)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(err)?;
    let doc = web_sys::window().and_then(|w| w.document()).ok_or("no document")?;
    let a: web_sys::HtmlAnchorElement = doc.create_element("a").map_err(err)?.dyn_into().map_err(|_| "no anchor".to_string())?;
    a.set_href(&url);
    a.set_download(name);
    // Firefox and Safari only download from a link that's in the page, and need the file's URL
    // to stay valid until the download has started: add the link, click it, take it away, and
    // free the URL a minute later.
    let body = doc.body().ok_or("no page body")?;
    let _ = a.set_attribute("style", "display:none");
    body.append_child(&a).map_err(err)?;
    a.click();
    a.remove();
    let free = wasm_bindgen::closure::Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    if let Some(w) = web_sys::window() {
        let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(free.unchecked_ref(), 60_000);
    }
    Ok(())
}

/// Run `f` in the background on the desktop; in a browser (no threads) run it now.
pub fn spawn(f: impl FnOnce() + Send + 'static) {
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(f);
    #[cfg(target_arch = "wasm32")]
    f();
}

/// The device is mainly used with a finger (phones, tablets). Known from the start only in a
/// browser; elsewhere the first touch tells.
pub fn finger_first() -> bool {
    #[cfg(target_arch = "wasm32")]
    return web_sys::window().and_then(|w| w.match_media("(pointer: coarse)").ok().flatten()).is_some_and(|m| m.matches());
    #[cfg(not(target_arch = "wasm32"))]
    false
}

/// True in the browser build.
pub const WEB: bool = cfg!(target_arch = "wasm32");
