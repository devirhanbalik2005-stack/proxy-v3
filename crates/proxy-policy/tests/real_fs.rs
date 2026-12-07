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
