//! Lexical path canonicalization for Windows and Posix.
//!
//! The check is purely lexical and identical on every host OS, so the Windows
//! rules are also tested on Linux and macOS. Anything ambiguous is rejected
//! instead of being interpreted: device paths, UNC, drive-relative paths,
//! alternate data streams, reserved device names, trailing dots and spaces,
//! 8.3 short names and every `..` segment. Symbolic links, junctions and hard
//! links are checked separately against the real file system ([`crate::fs`]).

use std::fmt;

/// Which path syntax to apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathFlavor {
    Windows,
    Posix,
}

impl PathFlavor {
    /// The flavor of the OS this binary was compiled for.
    pub fn native() -> Self {
        if cfg!(windows) {
            PathFlavor::Windows
        } else {
            PathFlavor::Posix
        }
    }
}

/// Why a path was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("empty path")]
    Empty,
    #[error("path contains a NUL or control character")]
    ControlChar,
    #[error("path is not absolute")]
    NotAbsolute,
    #[error("device or namespace path (\\\\?\\, \\\\.\\, \\??\\) is not allowed")]
    DevicePath,
    #[error("UNC or network path is not allowed")]
    Unc,
    #[error("drive-relative path (for example C:foo) is not allowed")]
    DriveRelative,
    #[error("'..' segments are not allowed")]
    ParentSegment,
    #[error("alternate data stream or ':' in component {0:?}")]
    Stream(String),
    #[error("reserved device name {0:?}")]
    ReservedName(String),
    #[error("component {0:?} ends with a dot or space")]
    TrailingDotOrSpace(String),
    #[error("8.3 short name {0:?} is ambiguous")]
    ShortName(String),
    #[error("invalid character in component {0:?}")]
    InvalidChar(String),
}

/// A canonical absolute path: a root (`C:` or `/`) and normalized components.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonPath {
    flavor: PathFlavor,
    /// Upper-case drive letter for Windows, empty for Posix.
    drive: String,
    components: Vec<String>,
}

impl CanonPath {
    pub fn flavor(&self) -> PathFlavor {
        self.flavor
    }

    pub fn components(&self) -> &[String] {
        &self.components
    }

    fn key(&self, s: &str) -> String {
        match self.flavor {
            // NTFS compares case-insensitively; full Unicode lower-casing is
            // stricter than the NTFS upcase table, which only widens matches
            // of deny rules and of path roots. See docs/POLICY.md.
            PathFlavor::Windows => s.to_lowercase(),
            PathFlavor::Posix => s.to_owned(),
        }
    }

    /// True if `self` equals `root` or lies below it (component-wise, never a
    /// string prefix, so `C:\proj` does not contain `C:\project-evil`).
    pub fn starts_with(&self, root: &CanonPath) -> bool {
        self.flavor == root.flavor
            && self.drive == root.drive
            && root.components.len() <= self.components.len()
            && root
                .components
                .iter()
                .zip(&self.components)
                .all(|(a, b)| self.key(a) == self.key(b))
    }

    /// Every prefix of the path from the root to the full path, as strings in
    /// the path's own syntax (used for the per-component link check).
    pub fn prefixes(&self) -> Vec<String> {
        (0..=self.components.len())
            .map(|n| render(self.flavor, &self.drive, &self.components[..n]))
            .collect()
    }
}

fn render(flavor: PathFlavor, drive: &str, comps: &[String]) -> String {
    match flavor {
        PathFlavor::Windows => format!("{drive}\\{}", comps.join("\\")),
        PathFlavor::Posix => format!("/{}", comps.join("/")),
    }
}

impl fmt::Display for CanonPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&render(self.flavor, &self.drive, &self.components))
    }
}

/// Canonicalizes `raw` lexically or rejects it.
pub fn canonicalize(raw: &str, flavor: PathFlavor) -> Result<CanonPath, PathError> {
    if raw.is_empty() {
        return Err(PathError::Empty);
    }
    if raw.chars().any(char::is_control) {
        return Err(PathError::ControlChar);
    }
    match flavor {
        PathFlavor::Windows => canon_windows(raw),
        PathFlavor::Posix => canon_posix(raw),
    }
}

fn canon_posix(raw: &str) -> Result<CanonPath, PathError> {
    let rest = raw.strip_prefix('/').ok_or(PathError::NotAbsolute)?;
    let mut components = Vec::new();
    for c in rest.split('/') {
        match c {
            "" | "." => {}
            ".." => return Err(PathError::ParentSegment),
            c => components.push(c.to_owned()),
        }
    }
    Ok(CanonPath {
        flavor: PathFlavor::Posix,
        drive: String::new(),
        components,
    })
}

const RESERVED: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];

fn is_reserved(component: &str) -> bool {
    // Windows ignores everything after the first dot and trailing spaces
    // before it: `nul.txt` and `NUL .log` are the device as well.
    let stem = component
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ');
    let up = stem.to_uppercase();
    if RESERVED.contains(&up.as_str()) {
        return true;
    }
    let mut chars = up.chars();
    let prefix: String = chars.by_ref().take(3).collect();
    let tail: String = chars.collect();
    (prefix == "COM" || prefix == "LPT")
        && matches!(
            tail.as_str(),
            "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
        )
}

fn is_short_name(component: &str) -> bool {
    // `PROGRA~1`, `LONGFI~12.TXT`: a tilde followed by one or more digits up to
    // the end of the name or the extension dot.
    let stem = component.rsplit_once('.').map_or(component, |(s, _)| s);
    match stem.rfind('~') {
        Some(i) => {
            let digits = &stem[i + 1..];
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
        }
        None => false,
    }
}

fn canon_windows(raw: &str) -> Result<CanonPath, PathError> {
    let s = raw.replace('/', "\\");
    if s.starts_with("\\\\?\\") || s.starts_with("\\\\.\\") || s.starts_with("\\??\\") {
        return Err(PathError::DevicePath);
    }
    if s.starts_with("\\\\") {
        return Err(PathError::Unc);
    }
    if s.starts_with('\\') {
        // Root of the current drive: depends on process state.
        return Err(PathError::NotAbsolute);
    }
    let bytes = s.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return Err(PathError::NotAbsolute);
    }
    if bytes.len() == 2 || bytes[2] != b'\\' {
        return Err(PathError::DriveRelative);
    }
    let drive = format!("{}:", char::from(bytes[0].to_ascii_uppercase()));
    let mut components = Vec::new();
    for c in s[3..].split('\\') {
        match c {
            "" | "." => continue,
            ".." => return Err(PathError::ParentSegment),
            _ => {}
        }
        if c.contains(':') {
            return Err(PathError::Stream(c.to_owned()));
        }
        if c.chars()
            .any(|ch| matches!(ch, '<' | '>' | '"' | '|' | '?' | '*'))
        {
            return Err(PathError::InvalidChar(c.to_owned()));
        }
        if c.ends_with('.') || c.ends_with(' ') {
            return Err(PathError::TrailingDotOrSpace(c.to_owned()));
        }
        if is_reserved(c) {
            return Err(PathError::ReservedName(c.to_owned()));
        }
        if is_short_name(c) {
            return Err(PathError::ShortName(c.to_owned()));
        }
        components.push(c.to_owned());
    }
    Ok(CanonPath {
        flavor: PathFlavor::Windows,
        drive,
        components,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Result<String, PathError> {
        canonicalize(s, PathFlavor::Windows).map(|p| p.to_string())
    }

    #[test]
    fn windows_normalization() {
        assert_eq!(
            w("c:/proj//src/./main.rs").as_deref(),
            Ok("C:\\proj\\src\\main.rs")
        );
        assert_eq!(w("C:\\").as_deref(), Ok("C:\\"));
        assert!(matches!(w("C:"), Err(PathError::DriveRelative)));
        assert!(matches!(w("file~name"), Err(PathError::NotAbsolute)));
        assert_eq!(
            w("C:\\a\\file~name.txt").as_deref(),
            Ok("C:\\a\\file~name.txt")
        );
        assert_eq!(w("C:\\a\\console").as_deref(), Ok("C:\\a\\console"));
        assert_eq!(w("C:\\a\\COM10").as_deref(), Ok("C:\\a\\COM10"));
    }

    #[test]
    fn posix_normalization() {
        let p = canonicalize("/srv//proj/./a", PathFlavor::Posix).map(|p| p.to_string());
        assert_eq!(p.as_deref(), Ok("/srv/proj/a"));
        assert_eq!(
            canonicalize("relative", PathFlavor::Posix),
            Err(PathError::NotAbsolute)
        );
    }

    #[test]
    fn prefixes_cover_every_component() {
        let p = canonicalize("C:\\a\\b", PathFlavor::Windows).expect("canon");
        assert_eq!(p.prefixes(), vec!["C:\\", "C:\\a", "C:\\a\\b"]);
        let p = canonicalize("/a/b", PathFlavor::Posix).expect("canon");
        assert_eq!(p.prefixes(), vec!["/", "/a", "/a/b"]);
    }
}
