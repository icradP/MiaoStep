// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use std::{io::Write, os::unix::fs::symlink};
use zip::{ZipWriter, write::SimpleFileOptions};

fn zip(extra: Option<(&str, bool)>) -> Vec<u8> {
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default();
    out.add_directory("MiaoStep/", opts).unwrap();
    for file in [
        EXE,
        "Contents/Info.plist",
        "Contents/_CodeSignature/CodeResources",
        "Contents/Resources/cats/01-Black.json",
    ] {
        out.start_file(format!("MiaoStep/MiaoStep.app/{file}"), opts)
            .unwrap();
        out.write_all(b"example").unwrap();
    }
    out.start_file("MiaoStep/docs/example.md", opts).unwrap();
    out.write_all(b"documentation").unwrap();
    if let Some((file, link)) = extra {
        if link {
            out.add_symlink(file, "../../outside", opts).unwrap();
        } else {
            out.start_file(file, opts).unwrap();
            out.write_all(b"x").unwrap();
        }
    }
    out.finish().unwrap().into_inner()
}

fn package(bytes: &[u8]) -> Package {
    let sha: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    identity("v99.0.0".to_owned(), bytes.len() as u64, &sha).unwrap()
}

#[test]
fn install_requires_an_upgrade_and_a_canonical_digest() {
    let digest = "0".repeat(64);
    for tag in [VERSION, "0.0.0", "v9/../../v9.2.0", "99.0.0-beta"] {
        assert!(identity(tag.into(), 1, &digest).is_err());
    }
    assert!(identity("v99.0.0".into(), 1, "wrong").is_err());
    assert!(identity("v99.0.0".into(), MAX_PACKAGE + 1, &digest).is_err());
    assert!(super::super::CAN_INSTALL);
}

#[test]
fn installation_rechecks_saved_bytes_and_rejects_links() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = package(b"abc");
    let path = dir.path().join(&pkg.name);
    fs::write(&path, b"abc").unwrap();
    assert_eq!(cached(&pkg, dir.path()).as_ref(), Some(&path));
    fs::write(&path, b"xyz").unwrap();
    assert!(cached(&pkg, dir.path()).is_none());
    assert!(verified(&pkg, &path).is_err());
    let alt = dir.path().join("other");
    fs::write(&alt, b"abc").unwrap();
    fs::remove_file(&path).unwrap();
    symlink(&alt, &path).unwrap();
    assert!(verified(&pkg, &path).is_err());
}

#[test]
fn extract_only_bundle_contents_and_require_the_correct_executable() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("喵步 1.app");
    extract(&zip(None), &app).unwrap();
    assert_eq!(bundle_for(&app.join(EXE)).unwrap(), app);
    assert_eq!(
        fs::metadata(app.join(EXE)).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert!(!app.join("docs").exists());
    assert!(check_bundle(&app, VERSION).is_err());
    fs::write(app.join("Contents/MacOS/settings.json"), "{}").unwrap();
    assert!(bundle_for(&app.join(EXE)).is_err());
    assert!(bundle_for(&dir.path().join(EXE)).is_err());
}

#[test]
fn refuse_traversal_extra_binaries_and_symbolic_links() {
    let prefix = "MiaoStep/MiaoStep.app/Contents";
    for (rel, link) in [
        ("Resources/../../../outside", false),
        ("MacOS/Other", false),
        ("Resources/link", true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            extract(
                &zip(Some((&format!("{prefix}/{rel}"), link))),
                &dir.path().join("Staged.app")
            )
            .is_err()
        );
        assert!(!dir.path().join("outside").exists());
    }
}

#[test]
fn commit_keeps_previous_until_startup_then_reverts_on_failure() {
    for fail in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let live = root.path().join("喵步 MiaoStep.app");
        let work = tempfile::tempdir_in(root.path()).unwrap();
        let staged = work.path().join("MiaoStep.app");
        fs::create_dir(&live).unwrap();
        fs::create_dir(&staged).unwrap();
        fs::write(live.join("version"), "old").unwrap();
        fs::write(staged.join("version"), "new").unwrap();
        let settings = root.path().join("settings.json");
        fs::write(&settings, "mine").unwrap();
        let backup = staged.clone();
        let outcome = Prepared { work, staged }.commit(&live, || {
            assert_eq!(fs::read_to_string(live.join("version")).unwrap(), "new");
            assert_eq!(fs::read_to_string(backup.join("version")).unwrap(), "old");
            if fail {
                Err("failed to start".to_owned())
            } else {
                Ok(())
            }
        });
        assert_eq!(outcome.is_err(), fail);
        assert_eq!(
            fs::read_to_string(live.join("version")).unwrap(),
            if fail { "old" } else { "new" }
        );
        assert_eq!(fs::read_to_string(&settings).unwrap(), "mine");
        assert!(!backup.exists());
    }
}
