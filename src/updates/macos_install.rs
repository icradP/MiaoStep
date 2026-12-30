// SPDX-License-Identifier: AGPL-3.0-only
//! Prepare the bundle on its destination volume. No path, executable name
//! or download URL is accepted from the settings panel or helper arguments.
#[path = "macos_install/host.rs"]
mod host;
#[cfg(test)]
#[path = "macos_install/tests.rs"]
mod tests;

use super::{Digest, MAX_PACKAGE, Package, Sha256, VERSION, checksum, version};
pub(crate) use host::helper;
pub(super) use host::launch;
use std::{
    ffi::CString,
    fs::{self, File, Permissions},
    io::{self, Cursor, Read},
    os::unix::{
        ffi::OsStrExt,
        fs::{OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::{Builder, TempDir};

const EXE: &str = "Contents/MacOS/MiaoStep";
const ID: &str = "app.miaostep.desktop";
const BAD: &str = "Mac 更新包结构不正确，已取消安装。";
const HASH: &str = "更新包大小或 SHA-256 不匹配，请重新下载。";
const WRITE: &str =
    "无法在原位置安装。请检查应用所在目录的写入权限和磁盘空间，或打开下载目录手动安装。";
const SIGNATURE: &str = "应用签名或身份验证失败，已保留当前版本。";
const FAILED: &str = "无法启动更新助手，请打开下载目录手动安装。";

fn identity(tag: String, size: u64, digest: &str) -> Result<Package, String> {
    let v = version(&tag).ok_or(BAD)?;
    if v <= version(VERSION).ok_or(BAD)? || size == 0 || size > MAX_PACKAGE {
        return Err(BAD.into());
    }
    let number = tag.strip_prefix('v').unwrap_or(&tag);
    Ok(Package {
        name: format!("MiaoStep-{number}-macOS-Universal.zip"),
        tag,
        size,
        digest: Some(checksum(digest).ok_or(HASH)?),
    })
}

// Extract exactly the bytes that passed verification, never re-open a path
// after hashing. The download directory can change between panel visits.
fn verified(package: &Package, path: &Path) -> Result<Vec<u8>, String> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| HASH)?;
    let meta = file.metadata().map_err(|_| HASH)?;
    if !meta.is_file() || meta.len() != package.size || package.size > MAX_PACKAGE {
        return Err(HASH.into());
    }
    let mut data = Vec::with_capacity(package.size as usize);
    file.take(package.size + 1)
        .read_to_end(&mut data)
        .map_err(|_| HASH)?;
    let hash: String = Sha256::digest(&data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if data.len() as u64 != package.size || package.digest.as_ref() != Some(&hash) {
        return Err(HASH.into());
    }
    Ok(data)
}

pub(super) fn cached(package: &Package, dir: &Path) -> Option<PathBuf> {
    package.digest.as_ref()?;
    let path = dir.join(&package.name);
    verified(package, &path).ok().map(|_| path)
}

fn extract(bytes: &[u8], bundle: &Path) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| BAD)?;
    if zip.len() > 4096 {
        return Err(BAD.into());
    }
    let mut remaining = 512_u64 * 1024 * 1024;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|_| BAD)?;
        if entry.is_symlink() || entry.enclosed_name().is_none() {
            return Err(BAD.into());
        }
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().map_err(|_| BAD)?;
        if !entry.is_file()
            || name.contains(['\\', '\0'])
            || name.split('/').any(|s| matches!(s, "" | "." | ".."))
        {
            return Err(BAD.into());
        }
        let Some(relative) = name.strip_prefix("MiaoStep/MiaoStep.app/") else {
            // The archive also ships documentation outside the bundle.
            continue;
        };
        if !(matches!(
            relative,
            EXE | "Contents/Info.plist" | "Contents/_CodeSignature/CodeResources"
        ) || relative.starts_with("Contents/Resources/"))
        {
            return Err(BAD.into());
        }
        let size = entry.size();
        remaining = remaining.checked_sub(size).ok_or(BAD)?;
        let path = bundle.join(relative);
        fs::create_dir_all(path.parent().ok_or(BAD)?).map_err(|_| WRITE)?;
        let mut output = File::create_new(path).map_err(|_| BAD)?;
        let executable = relative == EXE;
        if io::copy(&mut entry.by_ref().take(size + 1), &mut output).map_err(|_| BAD)? != size {
            return Err(BAD.into());
        }
        output
            .set_permissions(Permissions::from_mode(if executable {
                0o755
            } else {
                0o644
            }))
            .and_then(|()| output.sync_all())
            .map_err(|_| WRITE)?;
    }
    for file in [
        EXE,
        "Contents/Info.plist",
        "Contents/_CodeSignature/CodeResources",
        "Contents/Resources/cats/01-Black.json",
    ] {
        if !bundle.join(file).is_file() {
            return Err(BAD.into());
        }
    }
    Ok(())
}

fn bundle_for(exe: &Path) -> Result<&Path, String> {
    let root = exe.ancestors().nth(3).ok_or(WRITE)?;
    if root.extension().is_none_or(|s| s != "app")
        || root.join(EXE) != exe
        || root
            .components()
            .any(|c| c.as_os_str() == "AppTranslocation")
        || root.is_symlink()
        || root.join("Contents/MacOS/settings.json").exists()
    {
        return Err("请先把喵步移至可写的应用程序目录，并将个人设置保存在应用包外。".into());
    }
    Ok(root)
}

fn check_bundle(bundle: &Path, expected: &str) -> Result<Option<String>, String> {
    let plist = bundle.join("Contents/Info.plist");
    for (key, value) in [
        ("CFBundleIdentifier", ID),
        ("CFBundleExecutable", "MiaoStep"),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", expected),
        ("CFBundleVersion", expected),
    ] {
        let output = Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(&plist)
            .output()
            .map_err(|_| BAD)?;
        if !output.status.success() || String::from_utf8_lossy(&output.stdout).trim() != value {
            return Err("应用标识或版本与发布信息不符，已取消更新。".into());
        }
    }
    let status = Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", "--all-architectures"])
        .arg(format!("-R=identifier \"{ID}\""))
        .arg(bundle)
        .output()
        .map_err(|_| SIGNATURE)?;
    if !status.status.success() {
        return Err(SIGNATURE.into());
    }
    // An ad-hoc build relies on the authenticated GitHub release digest.
    // A Developer ID build must also keep the existing signing team.
    let output = Command::new("/usr/bin/codesign")
        .args(["--display", "--verbose=3"])
        .arg(bundle)
        .output()
        .map_err(|_| SIGNATURE)?;
    let details = String::from_utf8_lossy(&output.stderr);
    let team = details
        .lines()
        .find_map(|line| line.strip_prefix("TeamIdentifier="))
        .ok_or(SIGNATURE)?;
    if !output.status.success() {
        return Err(SIGNATURE.into());
    }
    Ok((team != "not set").then(|| team.to_owned()))
}

fn preflight(staged: &Path, work: &Path) -> Result<(), String> {
    let failed = "新版启动自检失败，已保留当前版本。";
    let home = work.join("check");
    fs::create_dir(&home).map_err(|_| WRITE)?;
    let mut child = Command::new(staged.join(EXE))
        .arg("--panel-check")
        .current_dir(&home)
        .env("HOME", &home)
        .env("TMPDIR", &home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| failed)?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        if let Ok(Some(status)) = child.try_wait() {
            return status.success().then_some(()).ok_or_else(|| failed.into());
        }
        thread::sleep(Duration::from_millis(80));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(failed.into())
}

// Atomically exchange two directories on one volume. Neither path ever
// disappears. After the swap the staged name is the rollback copy.
fn exchange(live: &Path, staged: &Path) -> Result<(), String> {
    let a = CString::new(live.as_os_str().as_bytes()).map_err(|_| WRITE)?;
    let b = CString::new(staged.as_os_str().as_bytes()).map_err(|_| WRITE)?;
    // SAFETY: both NUL-terminated absolute paths live through this call.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } == 0 {
        Ok(())
    } else {
        Err(WRITE.into())
    }
}

struct Prepared {
    work: TempDir,
    staged: PathBuf,
}

fn prepare(live: &Path, pkg: &Package, path: &Path) -> Result<Prepared, String> {
    let bytes = verified(pkg, path)?;
    let team = check_bundle(live, VERSION)?;
    let work = Builder::new()
        .prefix(".MiaoStep-update-")
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(live.parent().ok_or(WRITE)?)
        .map_err(|_| WRITE)?;
    let staged = work.path().join("MiaoStep.app");
    extract(&bytes, &staged)?;
    let new_team = check_bundle(&staged, pkg.tag.trim_start_matches('v'))?;
    if team.is_some() && new_team != team {
        return Err(SIGNATURE.into());
    }
    preflight(&staged, work.path())?;
    Ok(Prepared { work, staged })
}

impl Prepared {
    fn commit(self, live: &Path, start: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        exchange(live, &self.staged)?;
        if let Err(err) = start() {
            if exchange(live, &self.staged).is_err() {
                let backup = self.work.keep().join("MiaoStep.app");
                return Err(format!("自动恢复失败，原版本位于 {}", backup.display()));
            }
            return Err(err);
        }
        Ok(())
    }
}
