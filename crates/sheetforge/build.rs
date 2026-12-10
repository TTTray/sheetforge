//! Embed the app icon into the Windows .exe (Explorer, taskbar, Alt-Tab).
//! Uses llvm-rc (cross builds) or rc.exe (Windows SDK); skips quietly if neither is found.
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=../../packaging/sheetforge.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ico = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../packaging/sheetforge.ico");
    let rc = out.join("sheetforge.rc");
    std::fs::write(&rc, format!("1 ICON \"{}\"\n", ico.display().to_string().replace('\\', "/"))).unwrap();
    let res = out.join("sheetforge.res");
    for tool in ["llvm-rc", "rc"] {
        let ok = Command::new(tool).arg("/fo").arg(&res).arg(&rc).status().map(|s| s.success()).unwrap_or(false);
        if ok {
            println!("cargo:rustc-link-arg-bins={}", res.display());
            return;
        }
    }
    println!("cargo:warning=no resource compiler (llvm-rc or rc.exe) found; the .exe will have no icon");
}
