use std::{env, path::PathBuf, process::Command};
fn main() {
    println!("cargo:rerun-if-changed=cat.ico");
    println!("cargo:rerun-if-changed=cat.rc");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let root = PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap_or_default())
        .join("Windows Kits/10/bin");
    let rc = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("x64/rc.exe"))
        .filter(|p| p.is_file())
        .max();
    let Some(rc) = rc else {
        println!(
            "cargo:warning=Windows SDK resource compiler unavailable. Building without app icon."
        );
        return;
    };
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("cat.res");
    let status = Command::new(rc)
        .args(["/nologo", "/fo"])
        .arg(&out)
        .arg("cat.rc")
        .status();
    if matches!(status,Ok(s) if s.success()) {
        println!("cargo:rustc-link-arg={}", out.display());
    } else {
        println!("cargo:warning=Could not compile the optional app icon.");
    }
}
