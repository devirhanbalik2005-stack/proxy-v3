//! The link and hard-link checks against the real file system of the host.
//! On Windows the link case uses a directory junction (`mklink /J`), which
//! needs no special privilege; on Unix a symbolic link.

use std::path::{Path, PathBuf};

use proxy_policy::fs::RealFs;
use proxy_policy::path::PathFlavor;
use proxy_policy::{Action, Category, Effect, Engine, Policy};
use proxy_tasks::Principal;

/// Canonical, long-name form of the temp dir (resolves `RUNNER~1`, `/var` ->
/// `/private/var` and similar), without the `\\?\` prefix on Windows.
fn real(p: &Path) -> PathBuf {
    let c = std::fs::canonicalize(p).expect("canonicalize");
    let s = c.to_string_lossy();
    PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s).to_owned())
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn engine(root: &Path) -> Engine<RealFs> {
    let rules = format!(
        "version = 1\n[[rule]]\nid = \"root\"\neffect = \"allow\"\ncategories = [\"read\", \"write\"]\npaths = ['{}']\n",
        s(root)
    );
    Engine::new(
        Policy::from_toml(&rules, PathFlavor::native()).expect("rules"),
        RealFs,
    )
}

fn read(path: &Path) -> Action {
    let mut a = Action::new(Principal::Agent("coder".into()), Category::Read);
    a.path = Some(s(path));
    a
}

#[cfg(unix)]
fn make_dir_link(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).expect("symlink");
}

#[cfg(windows)]
fn make_dir_link(target: &Path, link: &Path) {
    let st = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .status()
        .expect("run mklink");
    assert!(st.success(), "mklink /J failed");
}

#[test]
fn real_files_links_and_hard_links() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = real(tmp.path());
    let root = base.join("root");
    let outside = base.join("outside");
    std::fs::create_dir_all(root.join("src")).expect("mkdir");
    std::fs::create_dir_all(&outside).expect("mkdir");
    std::fs::write(root.join("src").join("a.txt"), "a").expect("write");
    std::fs::write(outside.join("secret.txt"), "s").expect("write");
    let e = engine(&root);

    // Regular file and a not yet existing file are allowed.
    assert_eq!(
        e.evaluate(&read(&root.join("src").join("a.txt"))).effect,
        Effect::Allow
    );
    assert_eq!(
        e.evaluate(&read(&root.join("new").join("b.txt"))).effect,
        Effect::Allow
    );

    // A link inside the allowed root that points outside is denied.
    make_dir_link(&outside, &root.join("link"));
    let d = e.evaluate(&read(&root.join("link").join("secret.txt")));
    assert_eq!(d.effect, Effect::Deny, "{}", d.reason);
    assert!(d.reason.contains("link"), "{}", d.reason);

    // A file with a second hard link is denied.
    std::fs::hard_link(outside.join("secret.txt"), root.join("src").join("hl.txt"))
        .expect("hard link");
    let d = e.evaluate(&read(&root.join("src").join("hl.txt")));
    assert_eq!(d.effect, Effect::Deny, "{}", d.reason);
    assert!(d.reason.contains("hard link"), "{}", d.reason);
}

/// AP 4.F: the enforcing open of the read-only tools. Regular file with one link: opened;
/// directory, link (Unix: symbolic link to a file; Windows: junction), second hard link: refused.
#[test]
fn open_regular_file_only_for_regular_files_with_one_link() {
    use proxy_policy::fs::open_regular_file;
    use std::io::Read;

    let tmp = tempfile::tempdir().expect("tempdir");
    let base = real(tmp.path());
    std::fs::create_dir_all(base.join("dir")).expect("mkdir");
    std::fs::write(base.join("a.txt"), "inhalt").expect("write");
    std::fs::write(base.join("b.txt"), "b").expect("write");

    let mut text = String::new();
    open_regular_file(&s(&base.join("a.txt")))
        .expect("regular file")
        .read_to_string(&mut text)
        .expect("read");
    assert_eq!(text, "inhalt");

    let e = open_regular_file(&s(&base.join("dir"))).expect_err("directory");
    assert!(e.to_string().contains("regular"), "{e}");

    assert!(open_regular_file(&s(&base.join("fehlt.txt"))).is_err());

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(base.join("a.txt"), base.join("link.txt")).expect("symlink");
        let e = open_regular_file(&s(&base.join("link.txt"))).expect_err("link");
        assert!(e.to_string().contains("link"), "{e}");
    }
    make_dir_link(&base.join("dir"), &base.join("junction"));
    assert!(open_regular_file(&s(&base.join("junction"))).is_err());

    std::fs::hard_link(base.join("b.txt"), base.join("b2.txt")).expect("hard link");
    let e = open_regular_file(&s(&base.join("b.txt"))).expect_err("hard link");
    assert!(e.to_string().contains("hard link"), "{e}");
}

/// Spelling as on disk (decision of 14.12.2026): on NTFS and APFS (the macOS default)
/// `GEHEIM` opens `geheim`, but the rules compare Posix paths exactly. Every existing
/// component must be spelled exactly as listed in its parent directory.
#[test]
fn spelling_as_on_disk() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = real(tmp.path());
    let root = base.join("root");
    std::fs::create_dir_all(root.join("geheim")).expect("mkdir");
    std::fs::create_dir_all(root.join("src")).expect("mkdir");
    std::fs::write(root.join("geheim").join("x.txt"), "x").expect("write");
    std::fs::write(root.join("src").join("a.txt"), "a").expect("write");
    let rules = format!(
        "version = 1\n[[rule]]\nid = \"root\"\neffect = \"allow\"\ncategories = [\"read\", \"write\"]\npaths = ['{}']\n[[rule]]\nid = \"geheim\"\neffect = \"deny\"\ncategories = [\"read\", \"write\"]\npaths = ['{}']\n",
        s(&root),
        s(&root.join("geheim"))
    );
    let e = Engine::new(
        Policy::from_toml(&rules, PathFlavor::native()).expect("rules"),
        RealFs,
    );
    // Does this file system find names in another case?
    let case_blind = root.join("GEHEIM").exists();
    println!("file system ignores case: {case_blind}");
    // The default file systems of Windows (NTFS) and macOS (APFS) ignore case: there the
    // spelling check must have run (ADR-020), not only the branch for exact file systems.
    if cfg!(any(windows, target_os = "macos")) {
        assert!(case_blind, "expected a file system that ignores case");
    }

    // Exact spelling: rules decide.
    assert_eq!(
        e.evaluate(&read(&root.join("src").join("a.txt"))).effect,
        Effect::Allow
    );
    assert_eq!(
        e.evaluate(&read(&root.join("geheim").join("x.txt"))).effect,
        Effect::Deny
    );
    // Another case never reaches the denied file.
    for p in [
        root.join("GEHEIM").join("x.txt"),
        root.join("Geheim").join("X.TXT"),
        root.join("geheim").join("X.txt"),
    ] {
        let d = e.evaluate(&read(&p));
        if case_blind {
            assert_eq!(d.effect, Effect::Deny, "{p:?}: {}", d.reason);
        } else {
            // a different, non-existing path: nothing to open
            assert!(!p.exists(), "{p:?}");
        }
    }
    // Where names are found in another case, a misspelled allowed path is denied as well.
    let d = e.evaluate(&read(&root.join("SRC").join("a.txt")));
    if case_blind {
        assert_eq!(d.effect, Effect::Deny, "{}", d.reason);
        assert!(
            d.reason.contains("spelled differently on disk"),
            "{}",
            d.reason
        );
    } else {
        assert_eq!(d.effect, Effect::Allow, "{}", d.reason);
    }
    // A new file below an exactly spelled folder is allowed.
    assert_eq!(
        e.evaluate(&read(&root.join("src").join("neu.txt"))).effect,
        Effect::Allow
    );
}
