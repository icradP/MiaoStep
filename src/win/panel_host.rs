// SPDX-License-Identifier: AGPL-3.0-only
//! The tray and standalone launcher share a window. A separate STA keeps
//! WebView2 and the interactive sizing loop off the desktop animation thread.
#[path = "panel_window.rs"]
pub(crate) mod window;

use crate::panel;
use std::{
    path::PathBuf,
    process::Command,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError},
        System::Threading::CreateMutexW,
        UI::Shell::ShellExecuteW,
    },
    w,
};

fn find_edge_binary() -> Option<PathBuf> {
    for var in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        if let Some(root) = std::env::var_os(var) {
            let candidate = PathBuf::from(root).join(r"Microsoft\Edge\Application\msedge.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn panel_profile_dir() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        PathBuf::from(local).join(r"MiaoStep\PanelWebView")
    } else {
        std::env::temp_dir().join("MiaoStep-PanelWebView")
    }
}

fn open_browser(url: &str) -> Result<(), String> {
    if let Some(edge) = find_edge_binary() {
        let profile = panel_profile_dir();
        let _ = std::fs::create_dir_all(&profile);
        let status = Command::new(edge)
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg(format!("--app={url}"))
            .arg("--window-size=1140,790")
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .spawn();
        if status.is_ok() {
            return Ok(());
        }
    }
    unsafe {
        let wide: Vec<u16> = url.encode_utf16().chain([0]).collect();
        let res = ShellExecuteW(null_mut(), w!("open"), wide.as_ptr(), null(), null(), 1);
        if res as usize <= 32 {
            return Err("无法打开统一控制面板窗口".into());
        }
    }
    Ok(())
}

/// Invoked directly from the running tray application ("打开控制面板…"):
/// serves from the tray process itself so settings & 3D painted skins sync instantaneously.
pub fn open_from_tray() -> Result<(), String> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static OPEN: AtomicBool = AtomicBool::new(false);
    if window::activate() {
        return Ok(());
    }
    panel::refresh_from_disk();
    let ep = panel::ensure_loopback()?;
    if OPEN.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    std::thread::Builder::new()
        .name("panel".into())
        .spawn(move || {
            if let Err(err) = window::run(&ep.url()) {
                eprintln!("WebView2: {err}");
                if let Err(message) = open_browser(&ep.url()) {
                    crate::alert(&message);
                }
            }
            OPEN.store(false, Ordering::Release);
        })
        .map(|_| ())
        .map_err(|e| {
            OPEN.store(false, Ordering::Release);
            e.to_string()
        })
}

/// Invoked via `MiaoStep.exe --panel` (or `--settings`).
pub fn run_standalone() -> Result<(), String> {
    if window::activate() {
        return Ok(());
    }
    unsafe {
        let mutex = CreateMutexW(null(), 1, w!("Local\\MiaoStep-UnifiedPanel-v1"));
        if mutex.is_null() {
            return Err("无法初始化面板单实例锁".into());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // If a standalone panel host is already running, let the existing
            // instance keep serving; bring or open its window cleanly.
            CloseHandle(mutex);
            return Ok(());
        }
        let result = (|| {
            let ep = panel::ensure_loopback()?;
            crate::updates::start(|_| {});
            if let Err(err) = window::run(&ep.url()) {
                eprintln!("WebView2: {err}");
                open_browser(&ep.url())?;
                panel::wait_for_standalone_close();
            }
            Ok(())
        })();
        CloseHandle(mutex);
        result
    }
}
