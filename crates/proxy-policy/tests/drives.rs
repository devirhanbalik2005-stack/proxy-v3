//! Local drives of the computer (AP 4, step 6b, ADR-038).

use proxy_policy::fs::local_drives;

#[cfg(not(windows))]
#[test]
fn other_systems_have_no_drives() {
    assert!(local_drives().is_empty());
}

/// The drive of this program counts. A letter that stands for a folder does not: it would be
/// another way into that folder.
#[cfg(windows)]
#[test]
fn a_letter_for_a_folder_is_no_drive() {
    let drives = local_drives();
    let exe = std::env::current_exe().expect("exe");
    let own = exe.to_str().expect("Unicode")[..1].to_uppercase();
    assert!(drives.contains(&format!("{own}:\\")), "{drives:?}");

    let dir = tempfile::tempdir().expect("tempdir");
    let free = ('F'..='Z')
        .rev()
        .map(|l| format!("{l}:"))
        .find(|l| !std::path::Path::new(&format!("{l}\\")).exists())
        .expect("free letter");
    let subst = |args: &[&std::ffi::OsStr]| {
        let ok = std::process::Command::new("subst")
            .args(args)
            .status()
            .expect("subst")
            .success();
        assert!(ok, "subst {args:?}");
    };
    subst(&[free.as_ref(), dir.path().as_os_str()]);
    let with = local_drives();
    subst(&[free.as_ref(), "/D".as_ref()]);
    assert_eq!(with, drives);
}
