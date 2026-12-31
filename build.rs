use std::{env, path::PathBuf, process::Command};
fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
        && env::var_os("CARGO_FEATURE_MACOS_APP").is_some()
    {
        appkit();
        return;
    }
    println!("cargo:rerun-if-changed=cat.ico");
    println!("cargo:rerun-if-changed=cat.rc");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Native MSVC uses the Windows SDK below. Cross builds can embed
    // the same icon and version resource using MinGW's resource compiler.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        println!("cargo:rerun-if-env-changed=WINDRES");
        let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("cat.o");
        let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
        let tool = env::var("WINDRES").unwrap_or_else(|_| format!("{arch}-w64-mingw32-windres"));
        let status = Command::new(tool)
            .args(["-i", "cat.rc", "-O", "coff", "-o"])
            .arg(&out)
            .status();
        if matches!(status, Ok(s) if s.success()) {
            println!("cargo:rustc-link-arg={}", out.display());
        } else {
            println!(
                "cargo:warning=MinGW resource compiler unavailable. Building without app icon."
            );
        }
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

// Keep the same Rust entry point for CLI exports and for the .app. Swift
// provides the AppKit event loop, and calls the renderer on the main thread.
fn appkit() {
    println!("cargo:rerun-if-changed=macos");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let object = out.join("MiaoStep.o");
    let swiftc = Command::new("xcrun")
        .args(["--find", "swiftc"])
        .output()
        .expect("Failed to run xcrun --find swiftc");
    assert!(
        swiftc.status.success(),
        "xcrun could not locate swiftc; please install Xcode Command Line Tools"
    );
    let path = PathBuf::from(String::from_utf8(swiftc.stdout).unwrap().trim());
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        _ => panic!("Unsupported macOS architecture"),
    };
    let deploy = env::var("MACOSX_DEPLOYMENT_TARGET")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "14.0".into());
    let target = format!("{arch}-apple-macosx{deploy}");
    let project = env::var("CARGO_MANIFEST_DIR").expect("Cargo project directory");
    let status = Command::new("xcrun")
        .args(["--sdk", "macosx", "swiftc"])
        .arg("-file-prefix-map")
        .arg(format!("{project}=."))
        .arg("-file-prefix-map")
        .arg(format!("{}=.", out.display()))
        .args([
            "-O",
            "-parse-as-library",
            "-whole-module-optimization",
            "-emit-object",
            "-target",
            &target,
            "-import-objc-header",
            "macos/bridge.h",
            "macos/App.swift",
            "macos/Focus.swift",
            "macos/Fence.swift",
            "macos/Chalk.swift",
            "macos/Input.swift",
            "macos/Hotkeys.swift",
            "macos/Panel.swift",
            "-module-cache-path",
        ])
        .arg(out.join("swift-modules"))
        .arg("-o")
        .arg(&object)
        .status()
        .expect("Failed to invoke swiftc");
    assert!(status.success(), "AppKit/WebKit Swift compilation failed");
    let lib = path
        .parent()
        .and_then(|p| p.parent())
        .expect("Invalid swiftc toolchain path")
        .join("lib/swift/macosx");
    println!("cargo:rustc-link-search=native={}", lib.display());
    println!("cargo:rustc-link-arg-bin=MiaoStep={}", object.display());
    println!("cargo:rustc-link-arg-bin=MiaoStep=-framework");
    println!("cargo:rustc-link-arg-bin=MiaoStep=WebKit");
    println!("cargo:rustc-link-arg-bin=MiaoStep=-framework");
    println!("cargo:rustc-link-arg-bin=MiaoStep=ScreenCaptureKit");
    println!("cargo:rustc-link-arg-bin=MiaoStep=-Wl,-rpath,/usr/lib/swift");
}
