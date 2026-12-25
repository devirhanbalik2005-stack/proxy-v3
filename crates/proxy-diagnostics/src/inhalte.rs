//! Inhalte, getrennt von der technischen Spur und nur auf Wunsch: je Text eine Datei, benannt nach
//! seinem Hash, im Unterordner [`ORDNER`]. Enthält ein Text Zugangsdaten, wird er nicht abgelegt.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use crate::eintrag::sha256_hex;

/// Unterordner der Inhalte im Ordner der Spur.
pub const ORDNER: &str = "inhalte";

/// Kürzere Zugangsdaten werden nicht gesucht (sie träfen beliebigen Text).
pub const GEHEIMNIS_MIN: usize = 8;

/// Bekannte Zugangsdaten, die nie in eine Datei der Spur gelangen.
#[derive(Clone, Default)]
pub struct Geheimnisse(Vec<String>);

impl std::fmt::Debug for Geheimnisse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Geheimnisse({})", self.0.len())
    }
}

impl Geheimnisse {
    pub fn neu(werte: impl IntoIterator<Item = String>) -> Self {
        Geheimnisse(
            werte
                .into_iter()
                .filter(|w| w.len() >= GEHEIMNIS_MIN)
                .collect(),
        )
    }

    /// Ob `text` eines davon enthält.
    pub fn enthalten(&self, text: &str) -> bool {
        self.0.iter().any(|g| text.contains(g.as_str()))
    }

    /// `text` ohne die Zugangsdaten.
    pub(crate) fn entfernen(&self, text: String) -> String {
        self.0.iter().fold(text, |t, g| {
            if t.contains(g.as_str()) {
                t.replace(g.as_str(), "[entfernt]")
            } else {
                t
            }
        })
    }
}

/// Ablage der Inhalte eines Ordners.
#[derive(Debug)]
pub(crate) struct Ablage {
    ordner: PathBuf,
}

impl Ablage {
    pub(crate) fn anlegen(spur: &Path) -> std::io::Result<Self> {
        let ordner = spur.join(ORDNER);
        ordner_anlegen(&ordner)?;
        Ok(Ablage { ordner })
    }

    /// Legt `text` unter `sha256` ab; ein vorhandener bleibt.
    pub(crate) fn ablegen(&self, sha256: &str, text: &str) -> std::io::Result<()> {
        let datei = self.ordner.join(format!("{sha256}.txt"));
        match OpenOptions::new().write(true).create_new(true).open(datei) {
            Ok(mut d) => d.write_all(text.as_bytes()),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(e),
        }
    }
}

/// Liest einen abgelegten Inhalt; `None`, wenn er fehlt oder nicht zu seinem Hash passt.
pub fn lesen(spur: &Path, sha256: &str) -> Option<String> {
    if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let text = std::fs::read_to_string(spur.join(ORDNER).join(format!("{sha256}.txt"))).ok()?;
    (sha256_hex(text.as_bytes()) == sha256).then_some(text)
}

/// Legt einen Ordner an, wenn er fehlt (unter Unix nur für den eigenen Benutzer lesbar).
pub(crate) fn ordner_anlegen(ordner: &Path) -> std::io::Result<()> {
    if ordner.is_dir() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(ordner)
    }
    #[cfg(not(unix))]
    std::fs::create_dir(ordner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ablegen_und_lesen() {
        let d = tempfile::tempdir().expect("tempdir");
        let a = Ablage::anlegen(d.path()).expect("ablage");
        let h = sha256_hex("Grüße".as_bytes());
        a.ablegen(&h, "Grüße").expect("ablegen");
        a.ablegen(&h, "Grüße").expect("zweites Mal");
        assert_eq!(lesen(d.path(), &h).as_deref(), Some("Grüße"));
        // verfälscht oder kein Hash: nichts
        std::fs::write(d.path().join(ORDNER).join(format!("{h}.txt")), "x").expect("write");
        assert_eq!(lesen(d.path(), &h), None);
        assert_eq!(lesen(d.path(), "../../etc/passwd"), None);
    }

    #[test]
    fn geheimnisse() {
        let g = Geheimnisse::neu(["kurz".to_owned(), "schluessel-123".to_owned()]);
        assert!(!g.enthalten("kurz"));
        assert!(g.enthalten("x schluessel-123 y"));
        assert_eq!(g.entfernen("a schluessel-123 b".into()), "a [entfernt] b");
        assert_eq!(format!("{g:?}"), "Geheimnisse(1)");
    }
}
