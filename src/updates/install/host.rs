// SPDX-License-Identifier: AGPL-3.0-only
//! The helper is a copy of the running build. Only its actual parent can
//! hand it a release identity. No install path or command comes from RPC.
use super::*;
use crate::win::{self, panel_host::window};
use std::{
    ffi::OsString,
    io::{BufRead, BufReader, Write},
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::{
    Foundation::{HWND, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
    System::{Diagnostics::ToolHelp::*, Threading::*},
    UI::WindowsAndMessaging::*,
};

const HELPER: &str = "MiaoStep-Installer.exe";
const FAILED: &str = "无法启动更新助手。可以打开下载文件夹手动安装。";
static CLOSING: AtomicBool = AtomicBool::new(false);
pub(crate) fn closing() -> bool {
    CLOSING.load(Ordering::Acquire)
}

pub(in crate::updates) fn launch(pkg: &Package, archive: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|_| FAILED)?;
    let root = exe.parent().ok_or(FAILED)?;
    let dir = root.join("updates");
    if !ordinary(&dir, true)? || dir.join(&pkg.name) != archive || exe != root.join(PROGRAM) {
        return Err("请在可写的便携目录运行 MiaoStep.exe，或打开下载文件夹手动安装。".into());
    }
    let installer = dir.join(HELPER);
    ordinary(&installer, false)?;
    let copy = dir.join(format!("installer-{}.tmp", std::process::id()));
    let mut output = File::create_new(&copy).map_err(|_| WRITE)?;
    let result = io::copy(&mut File::open(&exe).map_err(|_| FAILED)?, &mut output);
    drop(output);
    if result.is_err() || fs::rename(&copy, &installer).is_err() {
        let _ = fs::remove_file(copy);
        return Err(FAILED.into());
    }
    let mut child = Command::new(installer)
        .arg("--apply-update")
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| FAILED)?;
    let mut input = child.stdin.take().ok_or(FAILED)?;
    serde_json::to_writer(&mut input, &(&pkg.tag, pkg.size, &pkg.digest)).map_err(|_| FAILED)?;
    drop(input);
    let mut reply = String::new();
    BufReader::new(child.stdout.take().ok_or(FAILED)?)
        .read_line(&mut reply)
        .map_err(|_| FAILED)?;
    match reply.trim() {
        "ready" => {
            CLOSING.store(true, Ordering::Release);
            Ok(())
        }
        "" => Err(FAILED.into()),
        err => Err(err.to_owned()),
    }
}

fn parent_id() -> Option<u32> {
    unsafe {
        let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let _snapshot = OwnedHandle::from_raw_handle(handle);
        let mut info = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut next = Process32FirstW(handle, &mut info);
        while next != 0 {
            if info.th32ProcessID == std::process::id() {
                return Some(info.th32ParentProcessID);
            }
            next = Process32NextW(handle, &mut info);
        }
        None
    }
}

fn process_at(pid: u32, exe: &Path) -> Option<OwnedHandle> {
    unsafe {
        let raw = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        );
        if raw.is_null() {
            return None;
        }
        let handle = OwnedHandle::from_raw_handle(raw);
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        if QueryFullProcessImageNameW(raw, 0, buf.as_mut_ptr(), &mut len) == 0 {
            return None;
        }
        let actual = PathBuf::from(OsString::from_wide(&buf[..len as usize]));
        (actual.canonicalize().ok()? == exe.canonicalize().ok()?).then_some(handle)
    }
}
fn owner(class: *const u16, exe: &Path) -> Option<(HWND, OwnedHandle)> {
    unsafe {
        let window = FindWindowW(class, null_mut());
        let mut pid = 0;
        if window.is_null() || GetWindowThreadProcessId(window, &mut pid) == 0 {
            return None;
        }
        Some((window, process_at(pid, exe)?))
    }
}

fn shutdown(parent: &OwnedHandle, exe: &Path) -> Result<bool, String> {
    let tray = owner(win::CLASS, exe);
    let panel = owner(window::CLASS, exe);
    let failed = "原程序未能正常退出，未覆盖任何文件。请关闭喵步后重试。";
    unsafe {
        // The WebView flushes pending settings in its ordinary WM_CLOSE.
        if let Some((hwnd, _)) = panel.as_ref() {
            PostMessageW(*hwnd, WM_CLOSE, 0, 0);
            for _ in 0..50 {
                if IsWindow(*hwnd) == 0 {
                    break;
                }
                thread::sleep(Duration::from_millis(40));
            }
        }
        if let Some((hwnd, _)) = tray.as_ref() {
            // Same exit as the tray menu, including cursor restoration.
            PostMessageW(*hwnd, win::CMD, 9, 0);
        }
        for handle in std::iter::once(parent).chain(tray.iter().chain(&panel).map(|(_, p)| p)) {
            if WaitForSingleObject(handle.as_raw_handle(), 12000) != WAIT_OBJECT_0 {
                return Err(failed.into());
            }
        }
    }
    Ok(tray.is_some())
}

fn restart(root: &Path, desktop: bool) -> Result<(), String> {
    let mut cmd = Command::new(root.join(PROGRAM));
    cmd.current_dir(root);
    if !desktop {
        cmd.arg("--panel");
    }
    let mut next = cmd.spawn().map_err(|e| format!("无法启动喵步。{e}"))?;
    // Catch a missing runtime or an immediate startup failure. A slow
    // WebView may still be starting and must not be terminated.
    for _ in 0..40 {
        thread::sleep(Duration::from_millis(100));
        if let Ok(Some(status)) = next.try_wait() {
            return Err(format!("喵步启动后意外退出。{status}"));
        }
        let class = if desktop { win::CLASS } else { window::CLASS };
        unsafe {
            let h = FindWindowW(class, null_mut());
            let mut pid = 0;
            if !h.is_null() && GetWindowThreadProcessId(h, &mut pid) != 0 && pid == next.id() {
                return Ok(());
            }
        }
    }
    Ok(())
}

fn run(ready: &mut bool) -> Result<(), String> {
    let helper = std::env::current_exe().map_err(|_| FAILED)?;
    let dir = helper.parent().ok_or(FAILED)?;
    let root = dir.parent().ok_or(FAILED)?;
    if helper != root.join("updates").join(HELPER) || !ordinary(dir, true)? {
        return Err(FAILED.into());
    }
    let exe = root.join(PROGRAM);
    let parent = process_at(parent_id().ok_or(FAILED)?, &exe).ok_or(FAILED)?;
    let (tag, size, hash): (String, u64, String) =
        serde_json::from_reader(io::stdin().lock().take(512)).map_err(|_| BAD)?;
    let target = super::super::version(&tag).ok_or(BAD)?;
    if target <= super::super::version(super::super::VERSION).ok_or(BAD)? {
        return Err(BAD.into());
    }
    let name = format!(
        "MiaoStep-{}-Windows-x64-Portable.zip",
        tag.trim_start_matches('v')
    );
    let pkg = Package {
        tag,
        name,
        size,
        digest: Some(super::super::checksum(&hash).ok_or(BAD)?),
    };
    let file = verified(&pkg, &dir.join(&pkg.name))?;
    let work = dir.join(format!(".install-{}", std::process::id()));
    fs::create_dir(&work).map_err(|_| WRITE)?;
    let result = (|| {
        let staging = work.join("new");
        let files = extract(file, &staging)?;
        preflight(&staging, target)?;
        for rel in &files {
            destination(root, rel)?;
        }
        let mut reply = io::stdout().lock();
        writeln!(reply, "ready")
            .and_then(|_| reply.flush())
            .map_err(|_| FAILED)?;
        drop(reply);
        *ready = true;
        let desktop = shutdown(&parent, &exe)?;
        if let Err(err) = commit(root, &work, &files, || restart(root, desktop)) {
            if binary_version(&exe) != Some(target)
                && let Err(retry) = restart(root, desktop)
            {
                return Err(format!("{err} 原版重启失败。{retry}"));
            }
            return Err(err);
        }
        Ok(())
    })();
    if result.is_ok() || !*ready {
        let _ = fs::remove_dir_all(&work);
    }
    result
}

pub(crate) fn helper() -> Result<(), String> {
    let mut ready = false;
    if let Err(err) = run(&mut ready) {
        if ready {
            crate::alert(&format!("更新未完成。{err}"));
        } else {
            let _ = writeln!(io::stdout(), "{err}");
        }
        return Err(err);
    }
    Ok(())
}
