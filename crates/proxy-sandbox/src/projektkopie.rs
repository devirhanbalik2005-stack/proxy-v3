//! Arbeitskopie eines Projekts fuer die Shell (ADR-049): Aufbau, Skript, Entfernen.
//!
//! `<kopie_basis>\kopie_<UUID>` hat zwei Ordner. [`QUELLE`] enthaelt nur Projektdateien, [`BAU`] alles, was beim
//! Bauen entsteht. Der Aufrufer liest und prueft die Projektdateien; hier entstehen sie neu, damit sie die Rechte
//! der Arbeitskopie erben ([`crate::arbeitskopie`]).

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::protokoll::{JobId, MAX_SKRIPT};

/// Ordner der Projektdateien und Startordner jedes Kommandos.
pub const QUELLE: &str = "quelle";
/// Ordner fuer Bauausgaben; daraus kommt nie etwas ins Projekt.
pub const BAU: &str = "bau";
/// Anfang des Ordnernamens einer Arbeitskopie.
const PRAEFIX: &str = "kopie_";

/// Was vor jedem Kommando laeuft. Der Broker startet in der Arbeitskopie.
const VORSPANN: &[&str] = &[
    "@echo off",
    "chcp 65001 >nul 2>nul",
    "set \"USERPROFILE=%CD%\\bau\\heim\"",
    "set \"CARGO_HOME=%CD%\\bau\\cargo\"",
    "set \"CARGO_TARGET_DIR=%CD%\\bau\\target\"",
    "set \"CARGO_NET_OFFLINE=true\"",
    "set \"CARGO_TERM_COLOR=never\"",
    "set \"CMAKE_GENERATOR=MinGW Makefiles\"",
    "set \"CTEST_OUTPUT_ON_FAILURE=1\"",
    "cd quelle || exit /b 1",
];

/// Eine Arbeitskopie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Projektkopie {
    pub id: JobId,
    pub ordner: PathBuf,
}

impl Projektkopie {
    /// Die Kopie mit dieser Kennung unter `kopie_basis`, ob es sie gibt oder nicht.
    pub fn unter(kopie_basis: &Path, id: JobId) -> Self {
        let ordner = kopie_basis.join(format!("{PRAEFIX}{}", id.as_str()));
        Self { id, ordner }
    }

    /// Legt eine leere Kopie mit beiden Ordnern an.
    pub fn anlegen(kopie_basis: &Path) -> Result<Self, String> {
        let id = JobId::zufaellig().map_err(|e| e.to_string())?;
        let k = Self::unter(kopie_basis, id);
        let fehler = |e: std::io::Error| format!("Arbeitskopie {:?}: {e}", k.ordner);
        #[cfg(windows)]
        crate::arbeitskopie::anlegen(kopie_basis, &k.id).map_err(fehler)?;
        #[cfg(not(windows))]
        neuer_ordner(&k.ordner).map_err(fehler)?;
        for o in [k.quelle(), k.bau()] {
            if let Err(e) = std::fs::create_dir(&o) {
                let _ = k.entfernen();
                return Err(fehler(e));
            }
        }
        Ok(k)
    }

    /// [`Self::anlegen`] mit diesen Projektdateien (Name relativ mit `/`). Bei einem Fehler bleibt nichts zurueck.
    pub fn mit(kopie_basis: &Path, dateien: &[(String, Vec<u8>)]) -> Result<Self, String> {
        let k = Self::anlegen(kopie_basis)?;
        for (name, inhalt) in dateien {
            if let Err(g) = k.schreiben(name, inhalt) {
                let _ = k.entfernen();
                return Err(g);
            }
        }
        Ok(k)
    }

    pub fn quelle(&self) -> PathBuf {
        self.ordner.join(QUELLE)
    }

    pub fn bau(&self) -> PathBuf {
        self.ordner.join(BAU)
    }

    /// Legt eine neue Projektdatei an.
    fn schreiben(&self, name: &str, inhalt: &[u8]) -> Result<(), String> {
        let fehler = |e: std::io::Error| format!("Arbeitskopie, {name}: {e}");
        if name
            .split('/')
            .any(|t| t.is_empty() || t == "." || t == ".." || t.contains(['\\', ':']))
        {
            return Err(format!("Arbeitskopie: Name {name:?} ungueltig"));
        }
        let ziel = name.split('/').fold(self.quelle(), |p, t| p.join(t));
        if let Some(o) = ziel.parent() {
            std::fs::create_dir_all(o).map_err(fehler)?;
        }
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&ziel)
            .and_then(|mut f| f.write_all(inhalt))
            .map_err(fehler)
    }

    /// Entfernt die Kopie, ohne Links zu folgen. Fehlt sie, ist nichts zu tun.
    pub fn entfernen(&self) -> Result<(), String> {
        let md = match std::fs::symlink_metadata(&self.ordner) {
            Ok(md) => md,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("{:?}: {e}", self.ordner)),
        };
        if !md.is_dir() || md.file_type().is_symlink() {
            return Err(format!("{:?} ist kein Ordner", self.ordner));
        }
        std::fs::remove_dir_all(&self.ordner)
            .map_err(|e| format!("{:?} nicht entfernt: {e}", self.ordner))
    }
}

#[cfg(not(windows))]
fn neuer_ordner(o: &Path) -> std::io::Result<()> {
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700).create(o)
}

/// Skript zu einem Kommando: Vorspann, dann das Kommando mit Zeilenenden, wie `cmd.exe` sie braucht.
pub fn skript(kommando: &str) -> Result<Vec<u8>, String> {
    if kommando.trim().is_empty() || kommando.contains('\0') {
        return Err("Das Kommando ist leer oder enthaelt ein Nullbyte.".into());
    }
    let mut s = VORSPANN.join("\r\n");
    for z in kommando.lines() {
        s.push_str("\r\n");
        s.push_str(z.trim_end_matches('\r'));
    }
    s.push_str("\r\n");
    if s.len() > MAX_SKRIPT {
        return Err(format!(
            "Das Kommando ist zu lang, hoechstens {} Bytes.",
            MAX_SKRIPT - VORSPANN.join("\r\n").len() - 4
        ));
    }
    Ok(s.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anlegen_fuellen_entfernen() {
        let d = tempfile::tempdir().expect("tempdir");
        let dateien = [
            ("src/a.c".to_owned(), b"int a;\n".to_vec()),
            ("CMakeLists.txt".to_owned(), b"x".to_vec()),
        ];
        let k = Projektkopie::mit(d.path(), &dateien).expect("kopie");
        assert_eq!(
            std::fs::read(k.quelle().join("src").join("a.c")).expect("a.c"),
            b"int a;\n"
        );
        assert!(k.bau().is_dir());
        k.entfernen().expect("entfernen");
        k.entfernen().expect("schon weg");
        for schlecht in ["../x", "a//b", "a:b", "a\\b", ""] {
            let g = Projektkopie::mit(d.path(), &[(schlecht.to_owned(), Vec::new())]);
            assert!(g.is_err(), "{schlecht}");
        }
        assert_eq!(std::fs::read_dir(d.path()).expect("basis").count(), 0);
    }

    /// Ein Link in der Kopie wird entfernt, sein Ziel bleibt.
    #[cfg(unix)]
    #[test]
    fn entfernen_folgt_keinem_link() {
        let d = tempfile::tempdir().expect("tempdir");
        let fremd = d.path().join("fremd");
        std::fs::create_dir(&fremd).expect("fremd");
        std::fs::write(fremd.join("wichtig"), "x").expect("wichtig");
        let k = Projektkopie::anlegen(d.path()).expect("kopie");
        std::os::unix::fs::symlink(&fremd, k.quelle().join("link")).expect("link");
        k.entfernen().expect("entfernen");
        assert!(fremd.join("wichtig").is_file() && !k.ordner.exists());
    }

    #[test]
    fn skript_mit_vorspann_und_zeilenenden() {
        let s = String::from_utf8(skript("cmake -S .\r\ncmake --build x\n").expect("skript"))
            .expect("utf8");
        assert!(s.starts_with("@echo off\r\n") && s.contains("cd quelle || exit /b 1\r\n"));
        assert!(
            s.ends_with("\r\ncmake -S .\r\ncmake --build x\r\n"),
            "{s:?}"
        );
        assert!(!s.replace("\r\n", "").contains(['\r', '\n']));
        assert!(skript(" \n").is_err() && skript("a\0b").is_err());
        assert!(skript(&"x".repeat(MAX_SKRIPT)).is_err());
    }
}
