//! File system checks that a lexical path check cannot do: symbolic links,
//! junctions and other reparse points on any component, and hard links.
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
            if i + 1 == prefixes.len() && md.is_file() {
                info.hard_links = Some(hard_links(p, &md)?);
            }
        }
        Ok(info)
    }
}

#[cfg(windows)]
fn is_link(md: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    md.file_type().is_symlink() || md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_link(md: &std::fs::Metadata) -> bool {
    md.file_type().is_symlink()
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
/// `proxy-sandbox/src/win.rs`): one call of `GetFileInformationByHandle` on a handle owned by
/// `std::fs::File`.
#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_REPARSE_POINT,
    };

    pub fn hard_links(path: &str) -> io::Result<u64> {
        // Access 0: query metadata only, no read or write access needed.
        let file = std::fs::OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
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
