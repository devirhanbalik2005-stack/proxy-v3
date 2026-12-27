//! File system checks that a lexical path check cannot do: symbolic links,
//! junctions and other reparse points on any component, hard links, and the
//! spelling of every existing component as it is stored on disk.
//!
//! Spelling: NTFS and APFS (the macOS default) find a file under another
//! upper/lower case, APFS also under another Unicode normalization, while the
//! rules compare Posix paths exactly. Without this check `.GIT/config` would
//! miss a deny rule for `.git` on macOS. Every component that exists must
//! therefore be listed in its parent directory with exactly the spelling of
//! the request (decision of 14.12.2026, all platforms).
//!
//! The check is a point-in-time inspection (time of check). The enforcing
//! layer (sandbox / broker) must open files without following links; see
//! docs/POLICY.md, "Grenzen".

use std::io;

/// Result of inspecting one path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FsInfo {
    /// First component (as a path string) that is a symlink, junction or other
    /// reparse point, if any.
    pub link_component: Option<String>,
    /// Hard-link count of the final file, if it exists and is a regular file.
    pub hard_links: Option<u64>,
    /// First component (as a path string) that exists but is stored on disk
    /// with another spelling (upper/lower case, Unicode normalization).
    pub misspelled_component: Option<String>,
}

/// Inspects the real or a simulated file system.
pub trait FsCheck {
    /// `prefixes` are all prefixes of the canonical path, root first.
    fn inspect(&self, prefixes: &[String]) -> io::Result<FsInfo>;
}

/// Inspection of the real file system of this machine.
#[derive(Debug, Default, Clone, Copy)]
pub struct RealFs;

impl FsCheck for RealFs {
    fn inspect(&self, prefixes: &[String]) -> io::Result<FsInfo> {
        let mut info = FsInfo::default();
        for (i, p) in prefixes.iter().enumerate() {
            let md = match std::fs::symlink_metadata(p) {
                Ok(md) => md,
                // The rest of the path does not exist yet (new file).
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(info),
                Err(e) => return Err(e),
            };
            if is_link(&md) {
                info.link_component = Some(p.clone());
                return Ok(info);
            }
            if i > 0 && !spelled_as_on_disk(&prefixes[i - 1], p)? {
                info.misspelled_component = Some(p.clone());
                return Ok(info);
            }
            if i + 1 == prefixes.len() && md.is_file() {
                info.hard_links = Some(hard_links(p, &md)?);
            }
        }
        Ok(info)
    }
}

/// True if `parent` lists the last component of `path` with exactly this
/// spelling (byte-for-byte as the OS returns names, no case folding). The
/// caller has checked that `path` exists and that `parent` is no link.
fn spelled_as_on_disk(parent: &str, path: &str) -> io::Result<bool> {
    let Some(name) = std::path::Path::new(path).file_name() else {
        return Ok(true);
    };
    for entry in std::fs::read_dir(parent)? {
        if entry?.file_name() == name {
            return Ok(true);
        }
    }
    Ok(false)
}

/// True if the metadata (from `symlink_metadata`, not following links) describes a symbolic
/// link, a junction or any other reparse point. The same test [`RealFs`] applies to every path
/// component.
#[cfg(windows)]
pub fn is_link(md: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    md.file_type().is_symlink() || md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// True if the metadata (from `symlink_metadata`, not following links) describes a symbolic
/// link. The same test [`RealFs`] applies to every path component.
#[cfg(not(windows))]
pub fn is_link(md: &std::fs::Metadata) -> bool {
    md.file_type().is_symlink()
}

/// Roots of the local drives of this computer (`C:\`, `E:\`), in the order of their letters.
///
/// A drive counts if Windows calls it fixed, removable, optical or a RAM disk **and** its root
/// leads to itself: a letter that stands for a folder (`subst`) or a network share does not. A
/// drive without a medium is left out. Other systems have no drives: the list is empty.
pub fn local_drives() -> Vec<String> {
    #[cfg(windows)]
    {
        win::drive_letters()
            .map(|l| format!("{l}:\\"))
            .filter(|root| win::local(root) && leads_to_itself(root))
            .collect()
    }
    #[cfg(not(windows))]
    Vec::new()
}

/// The root of a drive is no other name of a folder or share.
#[cfg(windows)]
fn leads_to_itself(root: &str) -> bool {
    std::fs::canonicalize(root)
        .ok()
        .and_then(|p| p.to_str().map(|p| p == format!(r"\\?\{root}")))
        .unwrap_or(false)
}

/// Opens an existing regular file for reading, without following a link at the last
/// component, and only if the file has exactly one hard link (AP 4.F, read-only tools).
///
/// The caller checks the path and its components first (policy, [`RealFs`]); this is the
/// enforcing open for the last component: the checks apply to the opened handle, so a file
/// replaced between check and open is detected (Unix: device and inode of the handle equal
/// those of the checked path; Windows: opened with `FILE_FLAG_OPEN_REPARSE_POINT`, attributes
/// and link count taken from the handle). Earlier components are not re-checked here
/// (docs/POLICY.md, "Grenzen").
pub fn open_regular_file(path: &str) -> io::Result<std::fs::File> {
    open_regular(path)
}

fn not_regular(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, what.to_owned())
}

#[cfg(unix)]
fn open_regular(path: &str) -> io::Result<std::fs::File> {
    use std::os::unix::fs::MetadataExt;
    let vorher = std::fs::symlink_metadata(path)?;
    if is_link(&vorher) {
        return Err(not_regular("path is a link"));
    }
    if !vorher.is_file() {
        return Err(not_regular("not a regular file"));
    }
    let file = std::fs::File::open(path)?;
    let md = file.metadata()?;
    if md.dev() != vorher.dev() || md.ino() != vorher.ino() {
        return Err(not_regular("file was replaced while it was opened"));
    }
    if !md.is_file() {
        return Err(not_regular("not a regular file"));
    }
    if md.nlink() > 1 {
        return Err(not_regular("file has more than one hard link"));
    }
    Ok(file)
}

#[cfg(windows)]
fn open_regular(path: &str) -> io::Result<std::fs::File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    // Vorprüfung am Pfad für eine klare Meldung (ein Ordner ließe sich ohne
    // FILE_FLAG_BACKUP_SEMANTICS gar nicht öffnen: "Zugriff verweigert"); maßgeblich bleibt
    // die Prüfung am Handle unten.
    let vorher = std::fs::symlink_metadata(path)?;
    if is_link(&vorher) {
        return Err(not_regular("path is a link or reparse point"));
    }
    if !vorher.is_file() {
        return Err(not_regular("not a regular file"));
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let md = file.metadata()?;
    if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || md.file_type().is_symlink() {
        return Err(not_regular("path is a link or reparse point"));
    }
    if !md.is_file() {
        return Err(not_regular("not a regular file"));
    }
    if win::hard_links_of(&file)? > 1 {
        return Err(not_regular("file has more than one hard link"));
    }
    Ok(file)
}

#[cfg(not(any(unix, windows)))]
fn open_regular(_path: &str) -> io::Result<std::fs::File> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "opening without following links is not supported",
    ))
}

#[cfg(unix)]
fn hard_links(_path: &str, md: &std::fs::Metadata) -> io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(md.nlink())
}

#[cfg(windows)]
fn hard_links(path: &str, _md: &std::fs::Metadata) -> io::Result<u64> {
    win::hard_links(path)
}

#[cfg(not(any(unix, windows)))]
fn hard_links(_path: &str, _md: &std::fs::Metadata) -> io::Result<u64> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "hard-link count not supported",
    ))
}

/// One of the two places with `unsafe` code in the workspace (ADR-006; the other is
/// `proxy-sandbox/src/win.rs`): `GetFileInformationByHandle` on a handle owned by
/// `std::fs::File`, and which drives there are.
#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Storage::FileSystem::{
        GetDriveTypeW, GetFileInformationByHandle, GetLogicalDrives, BY_HANDLE_FILE_INFORMATION,
        FILE_FLAG_OPEN_REPARSE_POINT,
    };

    /// Letters of all drives, local or not.
    pub fn drive_letters() -> impl Iterator<Item = char> {
        // SAFETY: no arguments; 0 (no drives) also stands for an error
        let mask = unsafe { GetLogicalDrives() };
        ('A'..='Z')
            .enumerate()
            .filter(move |(i, _)| mask & (1 << i) != 0)
            .map(|(_, l)| l)
    }

    /// The drive with this root (`E:\`) belongs to this computer. Asks Windows only, so a share that
    /// does not answer costs no time.
    pub fn local(root: &str) -> bool {
        const REMOVABLE: u32 = 2;
        const FIXED: u32 = 3;
        const CDROM: u32 = 5;
        const RAMDISK: u32 = 6;
        let wide: Vec<u16> = root.encode_utf16().chain([0]).collect();
        // SAFETY: `wide` is a zero-terminated UTF-16 string that outlives the call
        let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
        matches!(kind, REMOVABLE | FIXED | CDROM | RAMDISK)
    }

    pub fn hard_links(path: &str) -> io::Result<u64> {
        // Access 0: query metadata only, no read or write access needed.
        let file = std::fs::OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        hard_links_of(&file)
    }

    /// Link count of an open file (the handle, not a path: no race with a replaced path).
    pub fn hard_links_of(file: &std::fs::File) -> io::Result<u64> {
        // SAFETY: BY_HANDLE_FILE_INFORMATION is a plain C struct of integers and FILETIMEs;
        // all-zero bytes are a valid value.
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: the handle is valid for the lifetime of `file`, and `info` is a
        // properly sized, writable BY_HANDLE_FILE_INFORMATION.
        let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(u64::from(info.nNumberOfLinks))
    }
}

/// A simulated file system for tests.
#[derive(Debug, Default, Clone)]
pub struct FakeFs {
    /// Paths (exact strings as produced by `CanonPath::prefixes`) that are links.
    pub links: Vec<String>,
    /// Hard-link counts of files.
    pub hard_links: Vec<(String, u64)>,
    /// Paths whose inspection fails.
    pub errors: Vec<String>,
    /// Paths that exist on disk with another spelling.
    pub misspelled: Vec<String>,
}

impl FsCheck for FakeFs {
    fn inspect(&self, prefixes: &[String]) -> io::Result<FsInfo> {
        let mut info = FsInfo::default();
        for p in prefixes {
            if self.errors.contains(p) {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "simulated"));
            }
            if self.links.contains(p) {
                info.link_component = Some(p.clone());
                return Ok(info);
            }
            if self.misspelled.contains(p) {
                info.misspelled_component = Some(p.clone());
                return Ok(info);
            }
        }
        if let Some(last) = prefixes.last() {
            info.hard_links = self
                .hard_links
                .iter()
                .find(|(p, _)| p == last)
                .map(|(_, n)| *n);
        }
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spelling_against_the_listing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(tmp.path().join("geheim")).expect("mkdir");
        let dir = tmp.path().to_string_lossy().into_owned();
        let unter = |n: &str| tmp.path().join(n).to_string_lossy().into_owned();
        assert!(spelled_as_on_disk(&dir, &unter("geheim")).expect("listing"));
        for anders in ["GEHEIM", "Geheim", "geheim2", "gehei"] {
            assert!(
                !spelled_as_on_disk(&dir, &unter(anders)).expect("listing"),
                "{anders}"
            );
        }
        // a root has no name: nothing to compare
        let wurzel = if cfg!(windows) { r"C:\" } else { "/" };
        assert!(spelled_as_on_disk(wurzel, wurzel).expect("root"));
    }
}
