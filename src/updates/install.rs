// SPDX-License-Identifier: AGPL-3.0-only
//! Prepare a verified portable bundle beside the installation. The helper
//! owns the transaction so the tray can exit through its normal cleanup path.
mod host;
use super::{Digest, MAX_PACKAGE, Package, Sha256};
pub(super) use host::launch;
pub(crate) use host::{closing, helper};
use std::{
    fs::{self, File},
    io::{self, Read, Seek},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::Command,
    ptr::null_mut,
    thread,
    time::{Duration, Instant},
};
use windows_sys::{Win32::Storage::FileSystem::*, w};

const PROGRAM: &str = "MiaoStep.exe";
const BAD: &str = "更新包结构不正确，已取消安装。";
const WRITE: &str = "无法写入程序目录，请检查权限和磁盘空间，或打开下载目录手动安装。";
const HASH: &str = "更新包大小或 SHA-256 不匹配，请重新下载。";

fn verified(package: &Package, path: &Path) -> Result<File, String> {
    // Keep the same read handle through extraction. Deny writers and
    // deletion while hashing so an archive cannot change under the reader.
    let mut file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .map_err(|_| HASH)?;
    if file.metadata().map_err(|_| HASH)?.len() != package.size || package.size > MAX_PACKAGE {
        return Err(HASH.into());
    }
    let mut sha = Sha256::new();
    let mut buf = [0u8; 32768];
    loop {
        let n = file.read(&mut buf).map_err(|_| HASH)?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
    }
    let hex: String = sha.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if package.digest.as_ref() != Some(&hex) {
        return Err(HASH.into());
    }
    file.rewind().map_err(|_| HASH)?;
    Ok(file)
}

pub(super) fn cached(package: &Package, dir: &Path) -> Option<PathBuf> {
    let path = dir.join(&package.name);
    package.digest.as_ref()?;
    verified(package, &path).ok().map(|_| path)
}

fn binary_version(path: &Path) -> Option<[u32; 3]> {
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let size = GetFileVersionInfoSizeW(wide.as_ptr(), null_mut());
        if size == 0 || size > 1024 * 1024 {
            return None;
        }
        let mut bytes = vec![0u8; size as usize];
        let mut value = null_mut();
        let mut len = 0;
        if GetFileVersionInfoW(wide.as_ptr(), 0, size, bytes.as_mut_ptr().cast()) == 0
            || VerQueryValueW(bytes.as_ptr().cast(), w!("\\"), &mut value, &mut len) == 0
            || value.is_null()
            || (len as usize) < size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let info = value.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        (info.dwSignature == 0xfeef04bd).then_some([
            info.dwFileVersionMS >> 16,
            info.dwFileVersionMS & 65535,
            info.dwFileVersionLS >> 16,
        ])
    }
}

fn relative(name: &str) -> Result<PathBuf, String> {
    let clean = name.replace('\\', "/");
    let rel = clean.strip_prefix("MiaoStep/").ok_or(BAD)?;
    if rel.split('/').any(|part| {
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        part.is_empty()
            || part.ends_with(['.', ' '])
            || part
                .chars()
                .any(|c| c.is_control() || r#":<>"|?*"#.contains(c))
            || matches!(stem.as_str(), "CON" | "NUL" | "PRN" | "AUX")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit())
    }) {
        return Err(BAD.into());
    }
    Ok(PathBuf::from(rel))
}

// Never merge a whole ZIP into the live directory. The settings and any
// user-created files are outside the distribution's managed file list.
fn managed(rel: &Path) -> bool {
    if rel.components().count() == 1 {
        return matches!(
            rel.to_str(),
            Some(
                PROGRAM
                    | "cat.ico"
                    | "defaults.json"
                    | "Preview.cmd"
                    | "Panel.cmd"
                    | "README.md"
                    | "LICENSE"
            )
        );
    }
    ["docs", "examples", "notices"]
        .iter()
        .any(|dir| rel.starts_with(dir))
        || (rel.parent() == Some(Path::new("cats"))
            && rel.extension().is_some_and(|ext| ext == "json"))
}

fn extract(file: File, staging: &Path) -> Result<Vec<PathBuf>, String> {
    let mut zip = zip::ZipArchive::new(file).map_err(|_| BAD)?;
    if zip.len() > 4096 {
        return Err(BAD.into());
    }
    let mut remaining = 512u64 * 1024 * 1024;
    let mut entries = Vec::new();
    for idx in 0..zip.len() {
        let mut entry = zip.by_index(idx).map_err(|_| BAD)?;
        if entry.is_symlink() {
            return Err(BAD.into());
        }
        if entry.is_dir() {
            continue;
        }
        if !entry.is_file() || entry.enclosed_name().is_none() {
            return Err(BAD.into());
        }
        let rel = relative(&entry.name().map_err(|_| BAD)?)?;
        if !managed(&rel) {
            continue;
        }
        let size = entry.size();
        remaining = remaining.checked_sub(size).ok_or(BAD)?;
        let dst = staging.join(&rel);
        fs::create_dir_all(dst.parent().unwrap()).map_err(|_| WRITE)?;
        let mut out = File::create_new(&dst).map_err(|_| WRITE)?;
        if io::copy(&mut entry.by_ref().take(size + 1), &mut out).map_err(|_| BAD)? != size {
            return Err(BAD.into());
        }
        out.sync_all().map_err(|_| WRITE)?;
        entries.push(rel);
    }
    if !staging.join(PROGRAM).is_file()
        || !staging.join("defaults.json").is_file()
        || !staging.join("cats/01-Black.json").is_file()
    {
        return Err(BAD.into());
    }
    // The guard can still be using the old image. Swap the program first
    // so no other file is touched until it releases the executable.
    entries.sort_by_key(|p| p != Path::new(PROGRAM));
    Ok(entries)
}

fn preflight(staging: &Path, target: [u32; 3]) -> Result<(), String> {
    let exe = staging.join(PROGRAM);
    if binary_version(&exe) != Some(target) {
        return Err("程序版本与发布版本不符，已保留当前版本。".into());
    }
    let failed = "新版启动自检失败，已保留当前版本。";
    let mut child = Command::new(&exe)
        .current_dir(staging)
        .arg("--panel-check")
        .spawn()
        .map_err(|_| failed)?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        if let Some(status) = child.try_wait().map_err(|_| failed)? {
            return if status.success() {
                Ok(())
            } else {
                Err(failed.into())
            };
        }
        thread::sleep(Duration::from_millis(60));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(failed.into())
}

// Reject junctions and links in the live tree. Never follow a directory
// alias while creating or backing up a managed file.
fn ordinary(path: &Path, dir: bool) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 && m.is_dir() == dir => {
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        _ => Err(format!(
            "更新目标被占用或是链接，已停止安装。{}",
            path.display()
        )),
    }
}
fn destination(root: &Path, rel: &Path) -> Result<PathBuf, String> {
    let mut at = root.to_owned();
    for part in rel.parent().unwrap().iter() {
        at.push(part);
        if !ordinary(&at, true)? {
            fs::create_dir(&at).map_err(|_| WRITE)?;
        }
    }
    at.push(rel.file_name().unwrap());
    ordinary(&at, false)?;
    Ok(at)
}

// Factory cats can also be edited in the workshop. Only upgrade a
// pre-existing cat if its bytes still match this build's original.
fn edited(root: &Path, rel: &Path) -> bool {
    if !rel.starts_with("cats") || !root.join(rel).exists() {
        return false;
    }
    let original: &[u8] = match rel.file_name().and_then(|s| s.to_str()) {
        Some("01-Black.json") => include_bytes!("../../cats/01-Black.json"),
        Some("02-Columbia.json") => include_bytes!("../../cats/02-Columbia.json"),
        Some("03-Sesame.json") => include_bytes!("../../cats/03-Sesame.json"),
        _ => return true,
    };
    fs::read(root.join(rel)).as_deref().ok() != Some(original)
}

fn replace(src: &Path, dst: &Path) -> io::Result<()> {
    let start = Instant::now();
    loop {
        match fs::rename(src, dst) {
            Err(e)
                if matches!(e.raw_os_error(), Some(5 | 32 | 33))
                    && start.elapsed() < Duration::from_secs(8) =>
            {
                thread::sleep(Duration::from_millis(100))
            }
            result => return result,
        }
    }
}

fn commit(
    root: &Path,
    work: &Path,
    files: &[PathBuf],
    restart: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let mut changes = Vec::new();
    let result = (|| {
        for rel in files {
            let dst = destination(root, rel)?;
            if edited(root, rel) {
                continue;
            }
            let backup = work.join("old").join(rel);
            let existed = dst.exists();
            if existed {
                fs::create_dir_all(backup.parent().unwrap()).map_err(|_| WRITE)?;
                fs::copy(&dst, &backup).map_err(|_| WRITE)?;
            }
            replace(&work.join("new").join(rel), &dst)
                .map_err(|e| format!("无法替换 {}。{e}", rel.display()))?;
            changes.push((dst, backup, existed));
        }
        restart()
    })();
    if let Err(e) = result {
        let mut complete = true;
        for (dst, backup, existed) in changes.into_iter().rev() {
            let restored = if existed {
                replace(&backup, &dst)
            } else {
                fs::remove_file(&dst)
            };
            complete &= restored.is_ok();
        }
        if !complete {
            return Err(format!(
                "{e} 请从 {} 恢复备份。",
                work.join("old").display()
            ));
        }
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> PathBuf {
        let p =
            std::env::temp_dir().join(format!("miaostep-install-{label}-{}", std::process::id()));
        fs::create_dir(&p).unwrap();
        p
    }

    #[test]
    fn installer_only_manages_portable_assets() {
        for path in [
            "MiaoStep/../x",
            "MiaoStep//x",
            r"MiaoStep\..\outside",
            "MiaoStep/docs/a:stream",
            "MiaoStep/com1.txt",
            "MiaoStep/cats/. /x",
            "D:/file",
            "other/MiaoStep.exe",
        ] {
            assert!(relative(path).is_err(), "{path}");
        }
        assert!(managed(&relative(r"MiaoStep\cats\01-Black.json").unwrap()));
        for path in [
            "settings.json",
            "updates/MiaoStep-Installer.exe",
            "cats/workshop/user.json",
            "unknown.dll",
        ] {
            assert!(!managed(Path::new(path)));
        }
    }

    #[test]
    fn failed_restart_rolls_back_files_and_keeps_user_cats() {
        let root = scratch("rollback");
        let work = root.join("stage");
        let staging = work.join("new");
        fs::create_dir_all(staging.join("cats")).unwrap();
        fs::create_dir_all(root.join("cats")).unwrap();
        let files = [
            PROGRAM,
            "defaults.json",
            "cats/01-Black.json",
            "cats/50-cat.json",
            "cat.ico",
        ]
        .map(PathBuf::from);
        for rel in &files {
            fs::write(staging.join(rel), b"next").unwrap();
            if rel != Path::new("cat.ico") {
                fs::write(root.join(rel), b"old").unwrap();
            }
        }
        fs::write(root.join("settings.json"), b"profile").unwrap();
        let result = commit(&root, &work, &files, || {
            assert_eq!(fs::read(root.join(PROGRAM)).unwrap(), b"next");
            assert_eq!(fs::read(root.join("cats/01-Black.json")).unwrap(), b"old");
            assert_eq!(fs::read(root.join("cats/50-cat.json")).unwrap(), b"old");
            Err("restart failed".into())
        });
        assert_eq!(result.unwrap_err(), "restart failed");
        for rel in &files[..4] {
            assert_eq!(fs::read(root.join(rel)).unwrap(), b"old");
        }
        assert!(!root.join("cat.ico").exists());
        assert_eq!(fs::read(root.join("settings.json")).unwrap(), b"profile");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cached_zip_is_checked_again_before_installation() {
        let dir = scratch("cache");
        let pkg = Package {
            tag: "v1.0.0".into(),
            name: "cached.zip".into(),
            size: 3,
            digest: Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into()),
        };
        let path = dir.join(&pkg.name);
        fs::write(&path, b"abc").unwrap();
        assert_eq!(cached(&pkg, &dir), Some(path.clone()));
        fs::write(&path, b"aba").unwrap();
        assert!(cached(&pkg, &dir).is_none());
        assert!(verified(&pkg, &path).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
