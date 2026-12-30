// SPDX-License-Identifier: AGPL-3.0-only
//! The helper is a second process of this exact executable, started before
//! the tray quits. Only an anonymous pipe carries the release identity.
use super::*;
use std::{
    ffi::OsStr,
    io::Write,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    process::Child,
};

fn current_bundle() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|_| FAILED)?;
    let canonical = exe.canonicalize().map_err(|_| FAILED)?;
    if exe != canonical {
        return Err(WRITE.into());
    }
    bundle_for(&exe).map(Path::to_owned)
}

fn archive(pkg: &Package) -> PathBuf {
    crate::settings::data_dir().join("updates").join(&pkg.name)
}

fn same_parent_process(exe: &Path) -> Result<libc::pid_t, String> {
    // Do not let a standalone invocation of --apply-update supply a hash.
    let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: proc_pidpath receives the exact size of the writable buffer.
    let parent = unsafe { libc::getppid() };
    let n = unsafe { libc::proc_pidpath(parent, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 || parent <= 1 {
        return Err(FAILED.into());
    }
    let path = OsStr::from_bytes(buf.split(|b| *b == 0).next().ok_or(FAILED)?);
    if Path::new(path) != exe {
        return Err(FAILED.into());
    }
    Ok(parent)
}

fn reply(child: &mut Child, timeout: Duration) -> Result<String, String> {
    let mut out = child.stdout.take().ok_or(FAILED)?;
    let mut poll = libc::pollfd {
        fd: out.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let start = Instant::now();
    let mut line = Vec::new();
    loop {
        let remaining = timeout.saturating_sub(start.elapsed());
        if remaining.is_zero() || line.len() >= 2048 {
            return Err(FAILED.into());
        }
        // SAFETY: the single borrowed descriptor stays open for the full wait.
        let result = unsafe { libc::poll(&mut poll, 1, remaining.as_millis() as i32) };
        if result < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        if result <= 0 {
            return Err(FAILED.into());
        }
        // Do not let a partial line from a hung process defeat the deadline.
        let mut buf = [0; 256];
        let n = out.read(&mut buf).map_err(|_| FAILED)?;
        if n == 0 {
            return Err(FAILED.into());
        }
        if let Some(end) = buf[..n].iter().position(|&b| b == b'\n') {
            line.extend_from_slice(&buf[..end]);
            return String::from_utf8(line).map_err(|_| FAILED.into());
        }
        line.extend_from_slice(&buf[..n]);
    }
}

pub(in crate::updates) fn launch(pkg: &Package, path: &Path) -> Result<(), String> {
    let live = current_bundle()?;
    if path != archive(pkg) {
        return Err(BAD.into());
    }
    let mut child = Command::new(live.join(EXE))
        .arg("--apply-update")
        .current_dir(live.parent().ok_or(WRITE)?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| FAILED)?;
    let result = (|| {
        let input = child.stdin.take().ok_or(FAILED)?;
        serde_json::to_writer(input, &(&pkg.tag, pkg.size, &pkg.digest)).map_err(|_| FAILED)?;
        let response = reply(&mut child, Duration::from_secs(90))?;
        if response != "ready" {
            return Err(response);
        }
        Ok(())
    })();
    if let Err(err) = result {
        let _ = child.kill();
        let _ = child.wait();
        return Err(err);
    }
    unsafe extern "C" {
        fn miaostep_quit_for_update();
    }
    // SAFETY: no arguments, the Swift hook dispatches to the main queue.
    unsafe { miaostep_quit_for_update() };
    Ok(())
}

fn restart(live: &Path) -> Result<(), String> {
    let failed = "新版未能完成启动。";
    let mut child = Command::new(live.join(EXE))
        .arg("--update-relaunch")
        .current_dir(live.parent().ok_or(WRITE)?)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| failed)?;
    if reply(&mut child, Duration::from_secs(30)).as_deref() == Ok("ready") {
        thread::sleep(Duration::from_millis(750));
        if matches!(child.try_wait(), Ok(None)) {
            return Ok(());
        }
    }
    // Only the process we just spawned can be stopped here. The old app
    // is still recoverable until the new event loop responds.
    let _ = child.kill();
    let _ = child.wait();
    Err(failed.into())
}

fn run(ready: &mut bool) -> Result<(), String> {
    let live = current_bundle()?;
    let exe = live.join(EXE);
    let parent = same_parent_process(&exe)?;
    let original = fs::metadata(&exe).map_err(|_| FAILED)?;
    let unchanged =
        || fs::metadata(&exe).is_ok_and(|m| m.dev() == original.dev() && m.ino() == original.ino());
    let (tag, size, hash): (String, u64, String) =
        serde_json::from_reader(io::stdin().lock().take(512)).map_err(|_| BAD)?;
    let pkg = identity(tag, size, &hash)?;
    let prepared = prepare(&live, &pkg, &archive(&pkg))?;
    if same_parent_process(&exe)? != parent || !unchanged() {
        return Err(FAILED.into());
    }
    let mut out = io::stdout().lock();
    writeln!(out, "ready")
        .and_then(|()| out.flush())
        .map_err(|_| FAILED)?;
    drop(out);
    *ready = true;
    let start = Instant::now();
    // getppid changes on exit, so a reused PID cannot point to another app.
    while unsafe { libc::getppid() } == parent {
        if start.elapsed() >= Duration::from_secs(30) {
            return Err(FAILED.into());
        }
        thread::sleep(Duration::from_millis(80));
    }
    if !unchanged() {
        return Err(WRITE.into());
    }
    if let Err(err) = prepared.commit(&live, || restart(&live)) {
        if unchanged() {
            Command::new(&exe)
                .arg("--update-rollback")
                .current_dir(live.parent().ok_or(WRITE)?)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| FAILED)?;
            return Ok(());
        }
        return Err(err);
    }
    Ok(())
}

pub(crate) fn helper() -> Result<(), String> {
    let mut ready = false;
    if let Err(err) = run(&mut ready) {
        if !ready {
            let _ = writeln!(io::stdout(), "{err}");
        } else if let Ok(message) = CString::new(err.as_str()) {
            unsafe extern "C" {
                fn miaostep_update_error(message: *const libc::c_char);
            }
            // SAFETY: the helper runs on the main thread. Swift copies the
            // message synchronously while its C string is still alive.
            unsafe { miaostep_update_error(message.as_ptr()) };
        }
        return Err(err);
    }
    Ok(())
}
