//! AP 4.E-b: Ablage des Prüflings (Spezifikation 4.E-b, F-B1 A, freigegeben am 11.12.2026).
//!
//! Das Programm, das ein Rezept mit Testschritt in einer Ziehung gelinkt hat, läuft über den festen
//! Allowlist-Eintrag [`crate::pruefplan::PRUEFLING`] des Brokers. Der Harness legt es dafür unter
//! dem Pfad dieses Eintrags ab und bindet es über den SHA-256 an die Ziehung: abgelegt, zurückgelesen
//! und unmittelbar vor dem Start noch einmal gehasht (WT-5). Ob der Container den Ordner beschreiben
//! kann, ein Link im Weg liegt oder der Pfad im Profil liegt, prüft der Broker vor jedem Start
//! (PE-6, ADR-011); [`DateiAblage`] lehnt Links schon vorher ab.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::garantien::Garantie;
use crate::protokoll::Sha256Hex;

/// WT-7: Garantien für einen Testlauf: die Mindestgarantien und zusätzlich getrennte Läufe (G-19)
/// und kein Lesen des Benutzerprofils (G-08).
pub const PRUEFLING_GARANTIEN: &[Garantie] = &[
    Garantie::NetzIpv4Extern,
    Garantie::NetzLoopback,
    Garantie::NetzUdp,
    Garantie::NetzDns,
    Garantie::SchreibenAusserhalb,
    Garantie::LinkAusbruch,
    Garantie::SpeicherProzess,
    Garantie::SpeicherJob,
    Garantie::CpuZeit,
    Garantie::Wandzeit,
    Garantie::Prozessanzahl,
    Garantie::Kindprozesse,
    Garantie::Ausgabelimit,
    Garantie::Plattengrenze,
    Garantie::ProgrammAllowlist,
    Garantie::AbbruchBeiVerbindungsverlust,
    Garantie::LaeufeGetrennt,
    Garantie::LesenProfilStandardAcl,
];

/// Ablageort des Prüflings: der Pfad des Allowlist-Eintrags `pruefling` in der Konfiguration des
/// Brokers.
pub trait PrueflingAblage: Send {
    /// Legt das Programm ab und gibt den SHA-256 der abgelegten, zurückgelesenen Datei zurück.
    fn ablegen(&mut self, daten: &[u8]) -> Result<Sha256Hex, String>;
    /// SHA-256 der Datei, wie sie jetzt liegt.
    fn hash(&self) -> Result<Sha256Hex, String>;
}

/// Ablage als Datei. Schreibt zuerst eine neue Datei im selben Ordner und benennt sie dann um: ein
/// harter Link am Zielpfad wird so ersetzt, nicht beschrieben. Ordner und Ziel dürfen keine Links
/// sein.
#[derive(Debug, Clone)]
pub struct DateiAblage {
    pfad: PathBuf,
}

fn kein_link(p: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.file_type().is_symlink() => Err(format!("{} ist ein Link", p.display())),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

impl DateiAblage {
    /// `pfad`: absoluter Pfad einer `.exe` in einem vorhandenen Ordner (wie in der Konfiguration
    /// des Brokers).
    pub fn neu(pfad: impl Into<PathBuf>) -> Result<Self, String> {
        let pfad = pfad.into();
        if !pfad.is_absolute() {
            return Err(format!("{} ist kein absoluter Pfad", pfad.display()));
        }
        let endung = pfad
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        if endung.as_deref() != Some("exe") {
            return Err(format!("{} endet nicht auf .exe", pfad.display()));
        }
        let ordner = pfad
            .parent()
            .ok_or_else(|| format!("{} hat keinen Ordner", pfad.display()))?;
        if !std::fs::symlink_metadata(ordner).is_ok_and(|m| m.is_dir()) {
            return Err(format!(
                "Ordner {} fehlt oder ist ein Link",
                ordner.display()
            ));
        }
        Ok(Self { pfad })
    }

    pub fn pfad(&self) -> &Path {
        &self.pfad
    }

    fn neu_pfad(&self) -> PathBuf {
        let mut name = self.pfad.file_name().unwrap_or_default().to_os_string();
        name.push(".neu");
        self.pfad.with_file_name(name)
    }
}

impl PrueflingAblage for DateiAblage {
    fn ablegen(&mut self, daten: &[u8]) -> Result<Sha256Hex, String> {
        let ordner = self.pfad.parent().unwrap_or(Path::new("."));
        if !std::fs::symlink_metadata(ordner).is_ok_and(|m| m.is_dir()) {
            return Err(format!(
                "Ordner {} fehlt oder ist ein Link",
                ordner.display()
            ));
        }
        kein_link(&self.pfad)?;
        let neu = self.neu_pfad();
        kein_link(&neu)?;
        let mut f = std::fs::File::create(&neu)
            .map_err(|e| format!("{} nicht angelegt: {e}", neu.display()))?;
        f.write_all(daten)
            .and_then(|()| f.sync_all())
            .map_err(|e| format!("{} nicht geschrieben: {e}", neu.display()))?;
        drop(f);
        std::fs::rename(&neu, &self.pfad).map_err(|e| {
            format!(
                "{} nicht nach {} umbenannt: {e}",
                neu.display(),
                self.pfad.display()
            )
        })?;
        self.hash()
    }

    fn hash(&self) -> Result<Sha256Hex, String> {
        kein_link(&self.pfad)?;
        let daten = std::fs::read(&self.pfad)
            .map_err(|e| format!("{} nicht lesbar: {e}", self.pfad.display()))?;
        Ok(Sha256Hex::von_bytes(&daten))
    }
}

/// Ablage im Speicher für Modelltests: der Testbroker kann den Inhalt über [`SpeicherAblage::inhalt`]
/// lesen und das Verhalten des „Programms“ daraus ableiten.
#[cfg(any(test, feature = "testbroker"))]
#[derive(Debug, Clone, Default)]
pub struct SpeicherAblage {
    inhalt: std::sync::Arc<std::sync::Mutex<Option<Vec<u8>>>>,
    /// Wird beim Ablegen verfälscht (Test der Hash-Bindung).
    pub verfaelschen: bool,
    /// Wird nach dem Ablegen ausgetauscht, bevor der Test startet (Test von WT-5).
    pub danach_austauschen: bool,
}

#[cfg(any(test, feature = "testbroker"))]
impl SpeicherAblage {
    /// Gemeinsamer Inhalt (auch nach dem Verschieben der Ablage in einen Prüfdienst).
    pub fn inhalt(&self) -> std::sync::Arc<std::sync::Mutex<Option<Vec<u8>>>> {
        self.inhalt.clone()
    }
}

#[cfg(any(test, feature = "testbroker"))]
impl PrueflingAblage for SpeicherAblage {
    fn ablegen(&mut self, daten: &[u8]) -> Result<Sha256Hex, String> {
        let mut d = daten.to_vec();
        if self.verfaelschen {
            d.push(0);
        }
        let mut inhalt = self
            .inhalt
            .lock()
            .map_err(|_| "Ablage gesperrt".to_owned())?;
        let hash = Sha256Hex::von_bytes(&d);
        if self.danach_austauschen {
            d.extend_from_slice(b"ausgetauscht");
        }
        *inhalt = Some(d);
        Ok(hash)
    }

    fn hash(&self) -> Result<Sha256Hex, String> {
        self.inhalt
            .lock()
            .map_err(|_| "Ablage gesperrt".to_owned())?
            .as_deref()
            .map(Sha256Hex::von_bytes)
            .ok_or_else(|| "kein Pruefling abgelegt".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datei_ablage_legt_ab_und_hasht() {
        let d = tempfile::tempdir().expect("tempdir");
        let ziel = d.path().join("pruefling.exe");
        let mut a = DateiAblage::neu(&ziel).expect("ablage");
        let h = a.ablegen(b"MZ eins").expect("ablegen");
        assert_eq!(h, Sha256Hex::von_bytes(b"MZ eins"));
        assert_eq!(std::fs::read(&ziel).expect("lesen"), b"MZ eins");
        assert!(!a.neu_pfad().exists(), "Zwischendatei bleibt nicht liegen");
        // zweites Ablegen ersetzt
        a.ablegen(b"MZ zwei").expect("ablegen");
        assert_eq!(a.hash().expect("hash"), Sha256Hex::von_bytes(b"MZ zwei"));
        // geändert von außen: der Hash zeigt es
        std::fs::write(&ziel, b"anders").expect("schreiben");
        assert_ne!(a.hash().expect("hash"), Sha256Hex::von_bytes(b"MZ zwei"));
    }

    #[test]
    fn datei_ablage_lehnt_ungueltige_pfade_ab() {
        let d = tempfile::tempdir().expect("tempdir");
        assert!(DateiAblage::neu("relativ/pruefling.exe").is_err());
        assert!(DateiAblage::neu(d.path().join("pruefling.dll")).is_err());
        assert!(DateiAblage::neu(d.path().join("fehlt").join("pruefling.exe")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn datei_ablage_folgt_keinem_link() {
        let d = tempfile::tempdir().expect("tempdir");
        let fremd = d.path().join("fremd.exe");
        std::fs::write(&fremd, b"fremd").expect("schreiben");
        // Ziel ist ein Link
        let ziel = d.path().join("pruefling.exe");
        std::os::unix::fs::symlink(&fremd, &ziel).expect("link");
        let mut a = DateiAblage::neu(&ziel).expect("ablage");
        let r = a.ablegen(b"MZ");
        assert!(r.as_ref().is_err_and(|e| e.contains("Link")), "{r:?}");
        assert_eq!(
            std::fs::read(&fremd).expect("lesen"),
            b"fremd",
            "Linkziel unveraendert"
        );
        assert!(a.hash().is_err());
        // Ordner ist ein Link
        let echt = d.path().join("echt");
        std::fs::create_dir(&echt).expect("mkdir");
        let ordner = d.path().join("ordner");
        std::os::unix::fs::symlink(&echt, &ordner).expect("link");
        assert!(DateiAblage::neu(ordner.join("pruefling.exe")).is_err());
    }

    #[test]
    fn harter_link_am_ziel_wird_ersetzt_nicht_beschrieben() {
        let d = tempfile::tempdir().expect("tempdir");
        let fremd = d.path().join("fremd.exe");
        std::fs::write(&fremd, b"fremd").expect("schreiben");
        let ziel = d.path().join("pruefling.exe");
        std::fs::hard_link(&fremd, &ziel).expect("hard link");
        let mut a = DateiAblage::neu(&ziel).expect("ablage");
        a.ablegen(b"MZ neu").expect("ablegen");
        assert_eq!(
            std::fs::read(&fremd).expect("lesen"),
            b"fremd",
            "andere Datei unveraendert"
        );
        assert_eq!(std::fs::read(&ziel).expect("lesen"), b"MZ neu");
    }

    #[test]
    fn speicher_ablage_verfaelscht_auf_wunsch() {
        let mut a = SpeicherAblage::default();
        assert!(a.hash().is_err());
        assert_eq!(
            a.ablegen(b"x").expect("ablegen"),
            Sha256Hex::von_bytes(b"x")
        );
        a.verfaelschen = true;
        assert_ne!(
            a.ablegen(b"x").expect("ablegen"),
            Sha256Hex::von_bytes(b"x")
        );
    }
}
