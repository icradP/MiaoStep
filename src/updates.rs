// SPDX-License-Identifier: AGPL-3.0-only
//! The desktop and the panel share one fixed-source GitHub Releases client.
//! Neither RPC arguments nor settings can supply a URL, command or file path.
use crate::settings;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, MutexGuard, OnceLock},
    thread,
    time::Duration,
};
use ureq::{
    config::Config,
    tls::{RootCerts, TlsConfig, TlsProvider},
};

#[cfg(windows)]
pub(crate) mod install;
#[cfg(all(target_os = "macos", feature = "macos-app"))]
#[path = "updates/macos_install.rs"]
pub(crate) mod install;

const CAN_INSTALL: bool = cfg!(any(windows, all(target_os = "macos", feature = "macos-app")));

const API: &str = "https://api.github.com/repos/icradP/MiaoStep/releases/latest";
pub(crate) const RELEASES: &str = "https://github.com/icradP/MiaoStep/releases";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_PACKAGE: u64 = 256 * 1024 * 1024;
const MAX_RESPONSE: u64 = 1024 * 1024;
const PLATFORM: &str = if cfg!(windows) {
    "Windows-x64-Portable"
} else {
    "macOS-Universal"
};

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
    browser_download_url: String,
}

#[derive(Clone, Debug, PartialEq)]
struct Package {
    tag: String,
    name: String,
    size: u64,
    digest: Option<String>,
}

impl Package {
    fn url(&self, name: &str) -> String {
        format!("{RELEASES}/download/{}/{name}", self.tag)
    }
}

// Releases use stable MAJOR.MINOR.PATCH tags. Requiring a canonical numeric
// spelling also makes these components safe for a path and a URL.
fn version(tag: &str) -> Option<[u32; 3]> {
    let v = tag.strip_prefix('v').unwrap_or(tag);
    let mut numbers = v.split('.');
    let mut result = [0; 3];
    for component in &mut result {
        let text = numbers.next()?;
        *component = text.parse().ok()?;
        if component.to_string() != text {
            return None;
        }
    }
    numbers.next().is_none().then_some(result)
}

fn checksum(text: &str) -> Option<String> {
    (text.len() == 64 && text.bytes().all(|c| c.is_ascii_hexdigit()))
        .then(|| text.to_ascii_lowercase())
}

fn select(release: Release, installed: &str, platform: &str) -> Result<Option<Package>, String> {
    if release.draft || release.prerelease {
        return Err("未找到正式发布版本。".into());
    }
    let tag = release.tag_name;
    let next = version(&tag).ok_or("发布版本号格式不正确。")?;
    if next <= version(installed).ok_or("无法识别当前版本。")? {
        return Ok(None);
    }
    let number = tag.strip_prefix('v').unwrap_or(&tag);
    let name = format!("MiaoStep-{number}-{platform}.zip");
    let mut package = Package {
        tag,
        name,
        size: 0,
        digest: None,
    };
    // Never follow an arbitrary URL from the JSON. A missing platform file
    // can occur while a release is still being uploaded.
    let valid = |a: &Asset, filename: &str| {
        a.name == filename
            && a.state == "uploaded"
            && a.browser_download_url == package.url(filename)
            && a.size > 0
    };
    let asset = release
        .assets
        .iter()
        .find(|a| valid(a, &package.name))
        .ok_or("找到了新版本，但当前系统的安装包尚未就绪。请稍后重试或查看发布页。")?;
    if asset.size > MAX_PACKAGE {
        return Err("更新包超出大小限制，请前往发布页查看。".into());
    }
    package.digest = if let Some(value) = asset.digest.as_deref() {
        Some(
            value
                .strip_prefix("sha256:")
                .and_then(checksum)
                .ok_or("更新包校验信息无效。")?,
        )
    } else if release
        .assets
        .iter()
        .any(|a| valid(a, "SHA256SUMS.txt") && a.size <= 65536)
    {
        None
    } else {
        return Err("新版本缺少 SHA-256 校验信息，已暂停下载。".into());
    };
    package.size = asset.size;
    Ok(Some(package))
}

fn response(url: &str, seconds: u64) -> Result<impl Read, String> {
    let agent = Config::builder()
        .https_only(true)
        .max_redirects(5)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .user_agent(concat!("MiaoStep/", env!("CARGO_PKG_VERSION")))
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .new_agent();
    let reply = agent.get(url).call().map_err(|e| match e {
        ureq::Error::StatusCode(403 | 429) => "GitHub 暂时限制了请求，请稍后重试。",
        ureq::Error::StatusCode(404) => "GitHub 暂未提供此版本或文件。",
        _ => "无法连接 GitHub，请检查网络后重试。",
    })?;
    if reply.status().as_u16() != 200 {
        return Err("GitHub 返回了不完整的响应。".into());
    }
    Ok(reply.into_body().into_reader())
}

fn small_file(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut raw = Vec::new();
    response(url, 20)?
        .take(limit + 1)
        .read_to_end(&mut raw)
        .map_err(|_| "无法读取 GitHub 发布信息。")?;
    if raw.len() as u64 > limit {
        return Err("发布信息超出大小限制。".into());
    }
    Ok(raw)
}

fn latest(installed: &str, platform: &str) -> Result<Option<Package>, String> {
    let bytes = small_file(API, MAX_RESPONSE)?;
    let data = serde_json::from_slice(&bytes).map_err(|_| "无法解析 GitHub 发布信息。")?;
    select(data, installed, platform)
}

fn listed_hash(bytes: &[u8], name: &str) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    text.lines().find_map(|row| {
        let (hex, path) = row.split_once(' ')?;
        (path.trim().trim_start_matches('*') == name)
            .then(|| checksum(hex))
            .flatten()
    })
}

// A partial download never becomes the visible package. Keep any previous
// verified file intact until the new one passes size and SHA-256 checks.
fn store(
    mut source: impl Read,
    dir: &Path,
    package: &Package,
    expected: &str,
    mut progress: impl FnMut(u64),
) -> Result<PathBuf, String> {
    let error = "无法保存更新包，请检查磁盘空间和写入权限。";
    fs::create_dir_all(dir).map_err(|_| error)?;
    let path = dir.join(&package.name);
    let temp = path.with_extension(format!("{}.part", std::process::id()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temp)
        .map_err(|_| error)?;
    let result = (|| -> Result<(), String> {
        let mut buffer = [0; 32768];
        let mut written = 0u64;
        let mut hash = Sha256::new();
        loop {
            let n = source.read(&mut buffer).map_err(|_| "下载中断，请重试。")?;
            if n == 0 {
                break;
            }
            written += n as u64;
            if written > package.size {
                return Err("下载文件大小异常。".into());
            }
            hash.update(&buffer[..n]);
            file.write_all(&buffer[..n]).map_err(|_| error)?;
            progress(written);
        }
        let actual: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if written != package.size || actual != expected {
            return Err("文件不完整或 SHA-256 校验失败，已丢弃本次下载。".into());
        }
        file.sync_all().map_err(|_| error)?;
        drop(file);
        fs::rename(&temp, &path).map_err(|_| error)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.map(|_| path)
}

fn expected_hash(package: &Package) -> Result<String, String> {
    Ok(match &package.digest {
        Some(hex) => hex.clone(),
        None => listed_hash(
            &small_file(&package.url("SHA256SUMS.txt"), 65536)?,
            &package.name,
        )
        .ok_or("发布页的校验列表中没有此安装包。")?,
    })
}

fn pull(package: &Package, dir: &Path, progress: impl FnMut(u64)) -> Result<PathBuf, String> {
    let expected = expected_hash(package)?;
    let url = package.url(&package.name);
    let stream = response(&url, 180)?;
    store(stream, dir, package, &expected, progress)
}

#[derive(Default)]
struct State {
    checking: bool,
    downloading: bool,
    installing: bool,
    checked: bool,
    received: u64,
    latest: Option<Package>,
    saved: Option<PathBuf>,
    error: Option<String>,
    announced: Option<String>,
    open_page: bool,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));
static ANNOUNCE: OnceLock<fn(&str)> = OnceLock::new();

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|p| p.into_inner())
}

impl State {
    fn busy(&self) -> bool {
        self.downloading || self.checking || self.installing
    }

    fn phase(&self) -> &'static str {
        if self.installing {
            "installing"
        } else if self.downloading {
            "downloading"
        } else if self.checking {
            "checking"
        } else if self.error.is_some() {
            "error"
        } else if self.saved.is_some() {
            "ready"
        } else if self.latest.is_some() {
            "available"
        } else if self.checked {
            "current"
        } else {
            "idle"
        }
    }

    fn checked(&mut self, result: Result<Option<Package>, String>) -> Option<String> {
        self.checking = false;
        let next = match result {
            Ok(next) => next,
            Err(e) => {
                // Never offer obsolete metadata after a failed refresh.
                self.latest = None;
                self.saved = None;
                self.received = 0;
                self.error = Some(e);
                return None;
            }
        };
        self.checked = true;
        self.error = None;
        if self.latest != next {
            self.received = 0;
            self.saved = None;
            self.latest = next;
        }
        let tag = &self.latest.as_ref()?.tag;
        if self.announced.as_ref() == Some(tag) {
            return None;
        }
        self.announced = Some(tag.clone());
        Some(tag.clone())
    }
}

pub(crate) fn status() -> Value {
    let mut s = state();
    let open = std::mem::take(&mut s.open_page);
    let pkg = s.latest.as_ref();
    json!({"phase":s.phase(),"can_install":CAN_INSTALL,"version":VERSION,"latest":pkg.map(|p|&p.tag),
        "file":pkg.map(|p|&p.name),"total":pkg.map_or(0,|p|p.size),
        "received":s.received,"error":s.error,"saved":s.saved.is_some(),"open":open})
}

pub(crate) fn request_panel() {
    let mut s = state();
    s.open_page = true;
    let needs_check = s.latest.is_none();
    drop(s);
    if needs_check {
        check(false);
    }
}

pub(crate) fn check(automatic: bool) {
    let mut s = state();
    if s.busy() {
        return;
    }
    s.checking = true;
    s.error = None;
    drop(s);
    let worker = thread::Builder::new()
        .name("miaostep-release".into())
        .spawn(move || {
            let result = latest(VERSION, PLATFORM);
            #[cfg(any(windows, all(target_os = "macos", feature = "macos-app")))]
            let cached = result
                .as_ref()
                .ok()
                .and_then(Option::as_ref)
                .and_then(|p| install::cached(p, &settings::data_dir().join("updates")));
            let notice = {
                let mut s = state();
                let notice = s.checked(result);
                #[cfg(any(windows, all(target_os = "macos", feature = "macos-app")))]
                if let Some(pkg) = &s.latest
                    && pkg.digest.is_some()
                {
                    s.received = if cached.is_some() { pkg.size } else { 0 };
                    s.saved = cached;
                }
                notice
            };
            if automatic
                && let Some(tag) = notice
                && let Some(show) = ANNOUNCE.get()
            {
                show(&tag);
            }
        });
    if worker.is_err() {
        state().checked(Err("无法启动更新检查，请重试。".into()));
    }
}

pub(crate) fn download(install: bool) -> Result<(), String> {
    let mut s = state();
    if s.busy() {
        return Err("正在处理更新，请稍候。".into());
    }
    let package = s.latest.clone().ok_or("请先检查更新。")?;
    s.installing = install && s.saved.is_some();
    s.downloading = !s.installing;
    s.received = if s.installing { package.size } else { 0 };
    s.error = None;
    drop(s);
    let worker = thread::Builder::new()
        .name("miaostep-download".into())
        .spawn(move || {
            if let Err(e) = acquire(package, install) {
                let mut s = state();
                s.downloading = false;
                s.installing = false;
                s.error = Some(e);
            }
        });
    if worker.is_err() {
        let mut s = state();
        s.downloading = false;
        s.installing = false;
        return Err("无法启动下载，请重试。".into());
    }
    Ok(())
}

fn acquire(mut package: Package, install: bool) -> Result<(), String> {
    let dir = settings::data_dir().join("updates");
    package.digest = Some(expected_hash(&package)?);
    #[cfg(any(windows, all(target_os = "macos", feature = "macos-app")))]
    let cached = install::cached(&package, &dir);
    #[cfg(not(any(windows, all(target_os = "macos", feature = "macos-app"))))]
    let cached: Option<PathBuf> = None;
    let path = if let Some(path) = cached {
        path
    } else {
        {
            let mut s = state();
            s.installing = false;
            s.downloading = true;
            s.saved = None;
            s.received = 0;
        }
        pull(&package, &dir, |n| state().received = n)?
    };
    {
        let mut s = state();
        s.saved = Some(path.clone());
        s.received = package.size;
        s.downloading = false;
        s.installing = install && CAN_INSTALL;
    }
    #[cfg(any(windows, all(target_os = "macos", feature = "macos-app")))]
    if install {
        install::launch(&package, &path)?;
    }
    Ok(())
}

pub(crate) fn folder() -> Result<PathBuf, String> {
    let mut s = state();
    if let Some(path) = &s.saved
        && path.is_file()
        && let Some(dir) = path.parent()
    {
        return Ok(dir.to_path_buf());
    }
    s.saved = None;
    Err("更新包已移动或删除，请重新下载。".into())
}

// Only desktop entry points start this timer. Offline exports, the panel
// self-check and automated tests never make a background network request.
pub(crate) fn start(announce: fn(&str)) {
    if ANNOUNCE.set(announce).is_err() {
        return;
    }
    let _ = thread::Builder::new()
        .name("miaostep-update-timer".into())
        .spawn(|| {
            thread::sleep(Duration::from_secs(3));
            loop {
                if settings::Settings::load_or_desktop().auto_check_updates {
                    check(true);
                }
                thread::sleep(Duration::from_secs(24 * 60 * 60));
            }
        });
}
#[cfg(test)]
mod tests {
    use super::*;

    fn release() -> Release {
        let tag = "v0.10.0";
        let assets = ["macOS-Universal", "Windows-x64-Portable"]
            .into_iter()
            .map(|platform| {
                let name = format!("MiaoStep-0.10.0-{platform}.zip");
                Asset {
                    browser_download_url: format!("{RELEASES}/download/{tag}/{name}"),
                    name,
                    size: 3,
                    digest: Some(
                        "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
                            .into(),
                    ),
                    state: "uploaded".into(),
                }
            })
            .collect();
        Release {
            tag_name: tag.into(),
            assets,
            draft: false,
            prerelease: false,
        }
    }

    #[test]
    fn stable_versions_are_numeric_and_only_offer_upgrades() {
        for bad in [
            "v0.10.0-rc1",
            "v0.1",
            "0.1.00",
            "v+1.2.3",
            "1.2.3/../../x",
            "1.2.3.4",
            "v1.2.3?",
        ] {
            assert!(version(bad).is_none());
        }
        assert_eq!(version("v0.5.1"), version("0.5.1"));
        assert!(select(release(), "0.10.0", PLATFORM).unwrap().is_none());
        assert!(select(release(), "1.0.0", PLATFORM).unwrap().is_none());
        let mut beta = release();
        beta.prerelease = true;
        assert!(select(beta, "0.9.9", PLATFORM).is_err());
        let mut draft = release();
        draft.draft = true;
        assert!(select(draft, "0.9.9", PLATFORM).is_err());
        for platform in ["macOS-Universal", "Windows-x64-Portable"] {
            let pkg = select(release(), "0.9.9", platform).unwrap().unwrap();
            assert_eq!(pkg.name, format!("MiaoStep-0.10.0-{platform}.zip"));
        }
    }

    #[test]
    fn never_accept_foreign_urls_oversized_or_unverified_assets() {
        for test in 0..6 {
            let mut data = release();
            let a = &mut data.assets[0];
            match test {
                0 => a.browser_download_url = "https://example.org/a.zip".into(),
                1 => a.size = MAX_PACKAGE + 1,
                2 => a.name = "../file.zip".into(),
                3 => a.digest = None,
                4 => a.digest = Some("sha256:bad".into()),
                _ => a.state = "starter".into(),
            }
            assert!(select(data, "0.1.0", "macOS-Universal").is_err());
        }
        let checksum = "e".repeat(64);
        let text = format!("{}  other.zip\r\n{checksum} *mac.zip\r\n", "f".repeat(64));
        assert_eq!(listed_hash(text.as_bytes(), "mac.zip"), Some(checksum));
        assert_eq!(listed_hash(text.as_bytes(), "zip"), None);
    }

    #[test]
    fn verify_before_publish_and_keep_a_previous_download_on_failure() {
        let pkg = select(release(), "0.1.0", PLATFORM).unwrap().unwrap();
        let dir = std::env::temp_dir().join(format!("miaostep-integrity-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let digest = pkg.digest.as_ref().unwrap();
        let mut total = 0;
        let path = store(&b"abc"[..], &dir, &pkg, digest, |n| total = n).unwrap();
        assert_eq!(total, 3);
        for bytes in [&b"ab"[..], b"abb", b"abcd"] {
            assert!(store(bytes, &dir, &pkg, digest, |_| {}).is_err());
            assert_eq!(fs::read(&path).unwrap(), b"abc");
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn notify_once_and_recover_from_failure() {
        let mut s = State::default();
        let pkg = select(release(), "0.9.0", PLATFORM).unwrap();
        assert_eq!(s.phase(), "idle");
        assert!(s.checked(Err("offline".into())).is_none());
        assert_eq!(s.phase(), "error");
        assert_eq!(s.checked(Ok(pkg.clone())).as_deref(), Some("v0.10.0"));
        assert_eq!(s.phase(), "available");
        assert!(s.checked(Ok(pkg)).is_none());
        assert!(s.checked(Ok(None)).is_none());
        assert_eq!(s.phase(), "current");
    }

    #[test]
    #[ignore = "uses the public GitHub API and downloads both release ZIP files"]
    fn live_github_packages() {
        let dir = std::env::temp_dir().join(format!("miaostep-github-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        for platform in ["macOS-Universal", "Windows-x64-Portable"] {
            let pkg = latest("0.0.0", platform).unwrap().unwrap();
            let path = pull(&pkg, &dir, |_| {}).unwrap();
            println!(
                "verified {} ({} bytes)",
                pkg.name,
                fs::metadata(path).unwrap().len()
            );
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
