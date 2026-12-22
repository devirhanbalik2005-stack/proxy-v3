//! Event Store fuer das Harness oeffnen (R-2; Spezifikation `ap4/R2_SPEZIFIKATION.md`).
//!
//! Ein Prozess, der Laeufe steuert, oeffnet den Event Store nur ueber [`oeffnen`]. Jeder Schritt
//! ist fail closed:
//!
//! 1. Ordner: vorhanden, kein Symlink oder Reparse Point, Rechte nach Abschnitt 4 der
//!    Spezifikation (nur der eigene Benutzer, SYSTEM und Administratoren duerfen schreiben).
//! 2. Sperre `harness.lock` im Ordner: je Event Store genau ein Harness-Prozess.
//! 3. Datei des Event Store (falls vorhanden): kein Symlink oder Reparse Point, Rechte.
//! 4. `Store::open`, `TaskManager::new`.
//! 5. Datei, `-wal` und `-shm` erneut pruefen (neue Dateien erben die Rechte des Ordners).
//!
//! Lesende Werkzeuge (`proxy status`) brauchen weder Sperre noch Pruefung. Schreiben ist auch
//! zwischen Prozessen sicher, weil jede Schreibtransaktion des Event Store `BEGIN IMMEDIATE` ist
//! und den Vorgaenger der Hash-Kette in der Transaktion liest (R-2 c).

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use proxy_store::Store;
use proxy_tasks::{TaskError, TaskManager};

/// Name der Sperrdatei im Ordner des Event Store.
pub const SPERRE_NAME: &str = "harness.lock";

#[derive(Debug, thiserror::Error)]
pub enum AblageFehler {
    /// Ordner oder Datei sind fuer andere beschreibbar, gehoeren einem anderen Konto, sind ein
    /// Link oder die Rechte sind nicht lesbar.
    #[error("Rechte: {0}")]
    Rechte(String),
    /// Ein anderer Prozess haelt `harness.lock`.
    #[error("Event Store wird bereits von einem Harness-Prozess verwendet ({0})")]
    Gesperrt(String),
    /// AP 4.K-a (F-K4): [`anlegen`] ersetzt nichts.
    #[error("{0} gibt es schon; ein neuer Event Store braucht einen neuen Namen")]
    Vorhanden(String),
    #[error("{was}: {fehler}")]
    Io {
        was: String,
        #[source]
        fehler: io::Error,
    },
    #[error(transparent)]
    Store(#[from] proxy_store::StoreError),
    #[error(transparent)]
    Task(#[from] TaskError),
}

fn io_fehler(was: impl Into<String>) -> impl FnOnce(io::Error) -> AblageFehler {
    let was = was.into();
    move |fehler| AblageFehler::Io { was, fehler }
}

/// Geoeffneter Event Store mit Sperre. Die Sperre gilt, solange der Wert lebt.
pub struct Ablage {
    tm: TaskManager,
    ordner: PathBuf,
    _sperre: Sperre,
}

impl Ablage {
    pub fn tm(&mut self) -> &mut TaskManager {
        &mut self.tm
    }

    pub fn ordner(&self) -> &Path {
        &self.ordner
    }
}

/// Oeffnet den Event Store `datei` fuer ein Harness, das Laeufe steuert (R-2 a und b).
pub fn oeffnen(datei: &Path) -> Result<Ablage, AblageFehler> {
    oeffnen_als(datei, false)
}

/// Legt den Event Store `datei` neu an (AP 4.K-a, F-K4) und oeffnet ihn wie [`oeffnen`]: dieselbe
/// Sperre, dieselben Pruefungen von Ordner und Datei. Gibt es die Datei oder eine ihrer
/// Begleitdateien schon (auch als Link, auch als toter Link), wird nichts angelegt oder veraendert.
pub fn anlegen(datei: &Path) -> Result<Ablage, AblageFehler> {
    oeffnen_als(datei, true)
}

fn oeffnen_als(datei: &Path, nur_neu: bool) -> Result<Ablage, AblageFehler> {
    let name = datei
        .file_name()
        .ok_or_else(|| AblageFehler::Rechte(format!("{}: kein Dateiname", datei.display())))?;
    let ordner = match datei.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let datei = ordner.join(name);
    let besitzer = plattform::ordner_pruefen(&ordner)?;
    if nur_neu {
        // auch vor der Sperre: sonst laege danach eine Sperrdatei neben einer fremden Datei
        noch_nicht_da(&datei)?;
    }
    let sperre = Sperre::nehmen(&ordner, &besitzer)?;
    if nur_neu {
        noch_nicht_da(&datei)?;
    }
    if datei.symlink_metadata().is_ok() {
        plattform::datei_pruefen(&datei, &besitzer)?;
    } else {
        plattform::datei_anlegen(&datei)?;
    }
    let tm = TaskManager::new(Store::open(&datei)?)?;
    for d in begleitdateien(&datei) {
        if d.symlink_metadata().is_ok() {
            plattform::datei_pruefen(&d, &besitzer)?;
        }
    }
    Ok(Ablage {
        tm,
        ordner,
        _sperre: sperre,
    })
}

/// Liest eine Konfigurationsdatei des Harness (z. B. die Profile des Resource Manager, AP 4.G)
/// mit denselben Pruefungen wie den Event Store (R-2 a): Ordner und Datei sind kein Link oder
/// Reparse Point, schreiben duerfen nur der eigene Benutzer, SYSTEM und Administratoren. Liest
/// hoechstens `max_bytes` Bytes; groessere Dateien und ungueltiges UTF-8 werden abgelehnt.
/// Nimmt keine Sperre und legt nichts an.
pub fn geschuetzt_lesen(datei: &Path, max_bytes: u64) -> Result<String, AblageFehler> {
    use std::io::Read;
    let ordner = match datei.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let besitzer = plattform::ordner_pruefen(&ordner)?;
    plattform::datei_pruefen(datei, &besitzer)?;
    let f = File::open(datei).map_err(io_fehler(format!("Datei {}", datei.display())))?;
    let m = f
        .metadata()
        .map_err(io_fehler(format!("Datei {}", datei.display())))?;
    if !m.is_file() {
        return Err(AblageFehler::Rechte(format!(
            "{}: keine Datei",
            datei.display()
        )));
    }
    // Hoechstens ein Byte mehr lesen als erlaubt: auch eine Datei, die waehrend des Lesens
    // waechst, bleibt in der Grenze.
    let mut bytes = Vec::new();
    f.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io_fehler(format!("Datei {}", datei.display())))?;
    if bytes.len() as u64 > max_bytes {
        return Err(AblageFehler::Rechte(format!(
            "{}: groesser als {max_bytes} Bytes",
            datei.display()
        )));
    }
    String::from_utf8(bytes).map_err(|_| {
        io_fehler(format!("Datei {}", datei.display()))(io::Error::new(
            io::ErrorKind::InvalidData,
            "kein gueltiges UTF-8",
        ))
    })
}

/// Weder die Datei noch eine Begleitdatei existiert, auch nicht als toter Link.
fn noch_nicht_da(datei: &Path) -> Result<(), AblageFehler> {
    match begleitdateien(datei)
        .into_iter()
        .find(|d| d.symlink_metadata().is_ok())
    {
        Some(d) => Err(AblageFehler::Vorhanden(d.display().to_string())),
        None => Ok(()),
    }
}

/// Datei und die Begleitdateien von SQLite im WAL-Modus.
fn begleitdateien(datei: &Path) -> [PathBuf; 3] {
    let mit = |endung: &str| {
        let mut s = datei.as_os_str().to_owned();
        s.push(endung);
        PathBuf::from(s)
    };
    [datei.to_path_buf(), mit("-wal"), mit("-shm")]
}

/// `harness.lock` im Ordner des Event Store (R-2 b).
pub(crate) struct Sperre {
    _datei: File,
}

impl Sperre {
    pub(crate) fn nehmen(
        ordner: &Path,
        besitzer: &plattform::Besitzer,
    ) -> Result<Self, AblageFehler> {
        let pfad = ordner.join(SPERRE_NAME);
        plattform::sperre_nehmen(&pfad, besitzer).map(|d| Sperre { _datei: d })
    }
}

/// Windows-Werte der Zugriffsmaske (winnt.h), hier als Konstanten, damit die Regel auf allen
/// Plattformen gleich geprueft werden kann.
#[cfg_attr(not(windows), allow(dead_code))] // ausserhalb von Windows nur in Tests benutzt
pub(crate) mod maske {
    pub const FILE_WRITE_DATA: u32 = 0x0002;
    pub const FILE_APPEND_DATA: u32 = 0x0004;
    pub const FILE_WRITE_EA: u32 = 0x0010;
    pub const FILE_DELETE_CHILD: u32 = 0x0040;
    pub const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
    pub const DELETE: u32 = 0x0001_0000;
    pub const WRITE_DAC: u32 = 0x0004_0000;
    pub const WRITE_OWNER: u32 = 0x0008_0000;
    pub const GENERIC_ALL: u32 = 0x1000_0000;
    pub const GENERIC_WRITE: u32 = 0x4000_0000;
    /// Jedes dieser Rechte gilt als Schreibrecht (Spezifikation R-2, Abschnitt 4).
    pub const SCHREIBRECHTE: u32 = FILE_WRITE_DATA
        | FILE_APPEND_DATA
        | FILE_WRITE_EA
        | FILE_DELETE_CHILD
        | FILE_WRITE_ATTRIBUTES
        | DELETE
        | WRITE_DAC
        | WRITE_OWNER
        | GENERIC_ALL
        | GENERIC_WRITE;
}

/// Regel fuer Besitzer und DACL (Windows), unabhaengig vom Betriebssystem formuliert.
#[cfg_attr(not(windows), allow(dead_code))] // ausserhalb von Windows nur in Tests benutzt
pub(crate) mod regel {
    use super::maske::SCHREIBRECHTE;

    /// Eine SID, eingeordnet gegen den aktuellen Benutzer und die zwei erlaubten Konten.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Sid {
        Benutzer,
        System,
        Administratoren,
        /// Jede andere SID (Text fuer die Meldung, z. B. `S-1-5-11`).
        Andere(String),
    }

    impl Sid {
        fn erlaubt(&self) -> bool {
            !matches!(self, Sid::Andere(_))
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum AceArt {
        /// `ACCESS_ALLOWED_ACE_TYPE` oder `ACCESS_ALLOWED_CALLBACK_ACE_TYPE`.
        Erlauben,
        /// `ACCESS_DENIED_ACE_TYPE` oder `ACCESS_DENIED_CALLBACK_ACE_TYPE`.
        Verweigern,
        /// Jede andere Art (bei Dateien nicht erwartet).
        Unbekannt(u8),
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Ace {
        pub art: AceArt,
        /// `INHERIT_ONLY_ACE`: gilt nicht fuer das Objekt selbst.
        pub nur_vererbt: bool,
        pub maske: u32,
        pub sid: Sid,
    }

    /// Besitzer und DACL eines Objekts; `dacl: None` = NULL-DACL (jeder hat Vollzugriff).
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Sicherheit {
        pub besitzer: Sid,
        pub dacl: Option<Vec<Ace>>,
    }

    /// Besitzer erlaubt, DACL vorhanden, Schreibrechte nur fuer erlaubte SIDs, keine
    /// unbekannte ACE-Art.
    pub fn pruefen(s: &Sicherheit, was: &str) -> Result<(), String> {
        if !s.besitzer.erlaubt() {
            return Err(format!("{was}: Besitzer {:?} ist weder der eigene Benutzer noch SYSTEM oder Administratoren", s.besitzer));
        }
        let Some(dacl) = &s.dacl else {
            return Err(format!("{was}: keine DACL (jeder hat Vollzugriff)"));
        };
        for (i, a) in dacl.iter().enumerate() {
            match a.art {
                AceArt::Unbekannt(t) => {
                    return Err(format!("{was}: ACE {i} unbekannter Art {t}"));
                }
                AceArt::Verweigern => continue,
                AceArt::Erlauben if a.nur_vererbt => continue,
                AceArt::Erlauben => {
                    if a.maske & SCHREIBRECHTE != 0 && !a.sid.erlaubt() {
                        return Err(format!(
                            "{was}: {:?} hat Schreibrechte (Maske 0x{:08X})",
                            a.sid, a.maske
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
mod plattform {
    use std::fs::{File, Metadata, OpenOptions, TryLockError};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::Path;

    use super::{io_fehler, AblageFehler};

    /// Besitzer (UID) des Ordners; alle Dateien muessen ihm gehoeren.
    pub(crate) struct Besitzer(u32);

    fn modus_pruefen(
        m: &Metadata,
        pfad: &Path,
        was: &str,
        besitzer: Option<u32>,
    ) -> Result<(), AblageFehler> {
        if m.file_type().is_symlink() {
            return Err(AblageFehler::Rechte(format!(
                "{was} {}: Symlink",
                pfad.display()
            )));
        }
        if m.mode() & 0o022 != 0 {
            return Err(AblageFehler::Rechte(format!(
                "{was} {}: Gruppe oder Andere duerfen schreiben (Modus {:o})",
                pfad.display(),
                m.mode() & 0o7777
            )));
        }
        if let Some(b) = besitzer {
            if m.uid() != b {
                return Err(AblageFehler::Rechte(format!(
                    "{was} {}: Besitzer {} statt {b} (Besitzer des Ordners)",
                    pfad.display(),
                    m.uid()
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn ordner_pruefen(ordner: &Path) -> Result<Besitzer, AblageFehler> {
        let m = ordner
            .symlink_metadata()
            .map_err(io_fehler(format!("Ordner {}", ordner.display())))?;
        modus_pruefen(&m, ordner, "Ordner", None)?;
        if !m.is_dir() {
            return Err(AblageFehler::Rechte(format!(
                "{}: kein Ordner",
                ordner.display()
            )));
        }
        Ok(Besitzer(m.uid()))
    }

    pub(crate) fn datei_pruefen(datei: &Path, b: &Besitzer) -> Result<(), AblageFehler> {
        let m = datei
            .symlink_metadata()
            .map_err(io_fehler(format!("Datei {}", datei.display())))?;
        modus_pruefen(&m, datei, "Datei", Some(b.0))?;
        if !m.is_file() {
            return Err(AblageFehler::Rechte(format!(
                "{}: keine Datei",
                datei.display()
            )));
        }
        Ok(())
    }

    /// Neue Datei nur fuer den Besitzer (0600); SQLite legt `-wal` und `-shm` mit denselben
    /// Rechten an.
    pub(crate) fn datei_anlegen(datei: &Path) -> Result<(), AblageFehler> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(datei)
            .map(drop)
            .map_err(io_fehler(format!("Datei {} anlegen", datei.display())))
    }

    pub(crate) fn sperre_nehmen(pfad: &Path, b: &Besitzer) -> Result<File, AblageFehler> {
        if let Ok(m) = pfad.symlink_metadata() {
            modus_pruefen(&m, pfad, "Sperre", Some(b.0))?;
        }
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(pfad)
            .map_err(io_fehler(format!("Sperre {}", pfad.display())))?;
        // Geoeffnet wurde genau die Datei unter dem Pfad (kein Link dazwischen getauscht)
        let offen = f
            .metadata()
            .map_err(io_fehler(format!("Sperre {}", pfad.display())))?;
        let jetzt = pfad
            .symlink_metadata()
            .map_err(io_fehler(format!("Sperre {}", pfad.display())))?;
        if (offen.dev(), offen.ino()) != (jetzt.dev(), jetzt.ino()) {
            return Err(AblageFehler::Rechte(format!(
                "Sperre {}: Link",
                pfad.display()
            )));
        }
        modus_pruefen(&jetzt, pfad, "Sperre", Some(b.0))?;
        match f.try_lock() {
            Ok(()) => Ok(f),
            Err(TryLockError::WouldBlock) => {
                Err(AblageFehler::Gesperrt(pfad.display().to_string()))
            }
            Err(TryLockError::Error(e)) => Err(io_fehler(format!("Sperre {}", pfad.display()))(e)),
        }
    }
}

#[cfg(windows)]
mod plattform {
    use std::fs::{File, Metadata, OpenOptions};
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::path::Path;

    use super::{io_fehler, AblageFehler};

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const READ_CONTROL: u32 = 0x0002_0000;
    const FILE_SHARE_ALLE: u32 = 0x1 | 0x2 | 0x4;
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const DELETE: u32 = 0x0001_0000;
    const ERROR_SHARING_VIOLATION: i32 = 32;

    /// Unter Windows prueft die DACL jedes Objekt einzeln.
    pub(crate) struct Besitzer;

    fn kein_link(m: &Metadata, pfad: &Path, was: &str) -> Result<(), AblageFehler> {
        if m.file_type().is_symlink() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(AblageFehler::Rechte(format!(
                "{was} {}: Symlink oder Reparse Point",
                pfad.display()
            )));
        }
        Ok(())
    }

    /// DACL-Pruefung (R-2 a): Objekt ohne Folgen von Reparse Points mit `READ_CONTROL` oeffnen,
    /// Besitzer und DACL lesen (`win::sicherheit`), Regel anwenden.
    fn dacl_pruefen(pfad: &Path, was: &str) -> Result<(), AblageFehler> {
        let f = OpenOptions::new()
            .access_mode(READ_CONTROL | FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_ALLE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(pfad)
            .map_err(io_fehler(format!("{was} {}", pfad.display())))?;
        let m = f
            .metadata()
            .map_err(io_fehler(format!("{was} {}", pfad.display())))?;
        kein_link(&m, pfad, was)?;
        let s = crate::win::sicherheit(&f).map_err(|e| {
            AblageFehler::Rechte(format!(
                "{was} {}: Rechte nicht lesbar ({e})",
                pfad.display()
            ))
        })?;
        super::regel::pruefen(&s, &format!("{was} {}", pfad.display()))
            .map_err(AblageFehler::Rechte)
    }

    pub(crate) fn ordner_pruefen(ordner: &Path) -> Result<Besitzer, AblageFehler> {
        let m = ordner
            .symlink_metadata()
            .map_err(io_fehler(format!("Ordner {}", ordner.display())))?;
        kein_link(&m, ordner, "Ordner")?;
        if !m.is_dir() {
            return Err(AblageFehler::Rechte(format!(
                "{}: kein Ordner",
                ordner.display()
            )));
        }
        dacl_pruefen(ordner, "Ordner")?;
        Ok(Besitzer)
    }

    pub(crate) fn datei_pruefen(datei: &Path, _: &Besitzer) -> Result<(), AblageFehler> {
        let m = datei
            .symlink_metadata()
            .map_err(io_fehler(format!("Datei {}", datei.display())))?;
        kein_link(&m, datei, "Datei")?;
        if !m.is_file() {
            return Err(AblageFehler::Rechte(format!(
                "{}: keine Datei",
                datei.display()
            )));
        }
        dacl_pruefen(datei, "Datei")
    }

    /// Neue Datei erbt die DACL des geprueften Ordners.
    pub(crate) fn datei_anlegen(datei: &Path) -> Result<(), AblageFehler> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(datei)
            .map(drop)
            .map_err(io_fehler(format!("Datei {} anlegen", datei.display())))
    }

    /// Wie `broker.lock` (W-05): ohne Freigabe fuer andere, geloescht beim Schliessen, keinem
    /// Reparse Point gefolgt. Ein zweiter Prozess scheitert mit `ERROR_SHARING_VIOLATION`.
    pub(crate) fn sperre_nehmen(pfad: &Path, _: &Besitzer) -> Result<File, AblageFehler> {
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(pfad);
        match f {
            Ok(f) => {
                let m = f
                    .metadata()
                    .map_err(io_fehler(format!("Sperre {}", pfad.display())))?;
                kein_link(&m, pfad, "Sperre")?;
                Ok(f)
            }
            Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => {
                Err(AblageFehler::Gesperrt(pfad.display().to_string()))
            }
            Err(e) => Err(io_fehler(format!("Sperre {}", pfad.display()))(e)),
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod plattform {
    compile_error!("R-2: Plattform ohne Pruefung des Event Store");
}

#[cfg(test)]
mod tests {
    use super::regel::{pruefen, Ace, AceArt, Sicherheit, Sid};
    use super::*;

    fn ace(art: AceArt, maske: u32, sid: Sid) -> Ace {
        Ace {
            art,
            nur_vererbt: false,
            maske,
            sid,
        }
    }

    fn standard() -> Vec<Ace> {
        vec![
            ace(AceArt::Erlauben, maske::GENERIC_ALL, Sid::System),
            ace(AceArt::Erlauben, 0x001F_01FF, Sid::Administratoren),
            ace(AceArt::Erlauben, 0x001F_01FF, Sid::Benutzer),
        ]
    }

    /// R2-1: Regel auf ACE-Listen.
    #[test]
    fn r2_1_regel_fuer_besitzer_und_dacl() {
        let ok = |besitzer, dacl| pruefen(&Sicherheit { besitzer, dacl }, "Ordner");
        // Profilordner: SYSTEM, Administratoren, Benutzer
        assert_eq!(ok(Sid::Benutzer, Some(standard())), Ok(()));
        assert_eq!(ok(Sid::Administratoren, Some(standard())), Ok(()));
        assert_eq!(ok(Sid::System, Some(standard())), Ok(()));
        // Lesen und Ausfuehren fuer andere schadet nicht (0x001200A9)
        let mut d = standard();
        d.push(ace(
            AceArt::Erlauben,
            0x0012_00A9,
            Sid::Andere("S-1-5-32-545".into()),
        ));
        assert_eq!(ok(Sid::Benutzer, Some(d)), Ok(()));
        // Jedes Schreibrecht fuer eine andere SID: abgelehnt
        for m in [
            maske::FILE_WRITE_DATA,
            maske::FILE_APPEND_DATA,
            maske::FILE_WRITE_EA,
            maske::FILE_DELETE_CHILD,
            maske::FILE_WRITE_ATTRIBUTES,
            maske::DELETE,
            maske::WRITE_DAC,
            maske::WRITE_OWNER,
            maske::GENERIC_ALL,
            maske::GENERIC_WRITE,
            0x0013_01BF, // Aendern (Authentifizierte Benutzer unter C:\)
        ] {
            for sid in ["S-1-5-11", "S-1-1-0", "S-1-15-2-1", "S-1-5-21-1-2-3-1001"] {
                let mut d = standard();
                d.push(ace(AceArt::Erlauben, m, Sid::Andere(sid.into())));
                let f = ok(Sid::Benutzer, Some(d)).expect_err("abgelehnt");
                assert!(f.contains(sid) && f.contains("Schreibrechte"), "{f}");
            }
        }
        // Nur vererbt: gilt nicht fuer das Objekt selbst
        let mut d = standard();
        d.push(Ace {
            nur_vererbt: true,
            ..ace(
                AceArt::Erlauben,
                maske::GENERIC_ALL,
                Sid::Andere("S-1-3-0".into()),
            )
        });
        assert_eq!(ok(Sid::Benutzer, Some(d)), Ok(()));
        // Verweigern schadet nicht
        let mut d = standard();
        d.push(ace(
            AceArt::Verweigern,
            maske::GENERIC_ALL,
            Sid::Andere("S-1-1-0".into()),
        ));
        assert_eq!(ok(Sid::Benutzer, Some(d)), Ok(()));
        // NULL-DACL, unbekannte Art, fremder Besitzer
        assert!(ok(Sid::Benutzer, None)
            .expect_err("NULL")
            .contains("keine DACL"));
        let mut d = standard();
        d.push(ace(AceArt::Unbekannt(5), 0, Sid::System));
        assert!(ok(Sid::Benutzer, Some(d))
            .expect_err("Art")
            .contains("unbekannter Art 5"));
        assert!(ok(Sid::Andere("S-1-5-21-9".into()), Some(standard()))
            .expect_err("Besitzer")
            .contains("Besitzer"));
    }

    /// R2-2: Die Sperre bekommt nur einer; nach dem Freigeben der naechste.
    #[test]
    fn r2_2_sperre_exklusiv() {
        let d = tempfile::tempdir().expect("tempdir");
        let b = besitzer(d.path());
        let a = Sperre::nehmen(d.path(), &b).expect("erste");
        assert!(matches!(
            Sperre::nehmen(d.path(), &b),
            Err(AblageFehler::Gesperrt(_))
        ));
        drop(a);
        let _c = Sperre::nehmen(d.path(), &b).expect("nach drop");
    }

    fn besitzer(ordner: &Path) -> plattform::Besitzer {
        #[cfg(unix)]
        return plattform::ordner_pruefen(ordner).expect("ordner");
        #[cfg(windows)]
        {
            let _ = ordner;
            plattform::Besitzer
        }
    }

    #[cfg(unix)]
    mod unix {
        use super::super::*;
        use std::os::unix::fs::{symlink, PermissionsExt};

        fn modus(p: &Path, m: u32) {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).expect("chmod");
        }

        /// Ordner 0700 (wie tempdir), neuer Event Store 0600, Sperre, Schreiben, zweites Oeffnen
        /// gesperrt (R2-2 ueber `oeffnen`).
        #[test]
        fn oeffnen_legt_an_und_sperrt() {
            let d = tempfile::tempdir().expect("tempdir");
            let db = d.path().join("ereignisse.db");
            let mut a = oeffnen(&db).expect("oeffnen");
            a.tm()
                .create("t", "x", None, &[], &proxy_tasks::Principal::System)
                .expect("create");
            use std::os::unix::fs::MetadataExt;
            for p in begleitdateien(&db) {
                if let Ok(m) = p.symlink_metadata() {
                    assert_eq!(m.mode() & 0o077, 0, "{}", p.display());
                }
            }
            assert!(matches!(oeffnen(&db), Err(AblageFehler::Gesperrt(_))));
            drop(a);
            let mut b = oeffnen(&db).expect("wieder");
            assert_eq!(b.tm().get("t").expect("t").title, "x");
        }

        /// AP 4.K-a (F-K4, AK-12): `anlegen` nur, wo nichts ist, mit derselben Sperre wie `oeffnen`.
        /// Eine vorhandene Datei bleibt gleich, und neben ihr entsteht keine Sperrdatei.
        #[test]
        fn anlegen_nur_neu_und_mit_sperre() {
            let d = tempfile::tempdir().expect("tempdir");
            let db = d.path().join("e.db");
            let a = anlegen(&db).expect("neu");
            assert!(matches!(
                anlegen(&d.path().join("zweite.db")),
                Err(AblageFehler::Gesperrt(_))
            ));
            drop(a);
            let _ = std::fs::remove_file(d.path().join(SPERRE_NAME));
            let vorher = std::fs::read(&db).expect("lesen");
            assert!(matches!(anlegen(&db), Err(AblageFehler::Vorhanden(_))));
            assert_eq!(std::fs::read(&db).expect("lesen"), vorher);
            assert!(!d.path().join(SPERRE_NAME).exists());
            oeffnen(&db).expect("oeffnen wie bisher");
        }

        /// R2-3: Schreibrecht fuer Gruppe oder Andere, Symlinks: abgelehnt.
        #[test]
        fn r2_3_modus_und_links() {
            let d = tempfile::tempdir().expect("tempdir");
            let db = d.path().join("e.db");
            for m in [0o770, 0o702, 0o777] {
                modus(d.path(), m);
                let f = oeffnen(&db).err().expect("abgelehnt");
                assert!(matches!(f, AblageFehler::Rechte(_)), "{m:o}: {f}");
            }
            modus(d.path(), 0o700);
            oeffnen(&db).expect("ok");
            for m in [0o620, 0o602, 0o666] {
                modus(&db, m);
                let f = oeffnen(&db).err().expect("abgelehnt");
                assert!(matches!(f, AblageFehler::Rechte(_)), "{m:o}: {f}");
            }
            modus(&db, 0o600);
            oeffnen(&db).expect("ok");
            // Event Store als Symlink
            let z = d.path().join("ziel.db");
            std::fs::rename(&db, &z).expect("mv");
            symlink(&z, &db).expect("ln");
            assert!(matches!(oeffnen(&db), Err(AblageFehler::Rechte(_))));
            // Ordner als Symlink
            let w = tempfile::tempdir().expect("tempdir");
            let l = w.path().join("link");
            symlink(d.path(), &l).expect("ln");
            assert!(matches!(
                oeffnen(&l.join("ziel.db")),
                Err(AblageFehler::Rechte(_))
            ));
            // Sperre als Symlink
            let s = tempfile::tempdir().expect("tempdir");
            symlink(z, s.path().join(SPERRE_NAME)).expect("ln");
            assert!(matches!(
                oeffnen(&s.path().join("e.db")),
                Err(AblageFehler::Rechte(_))
            ));
        }

        /// AP 4.G, RM-4: Konfigurationsdatei nur aus geschuetztem Ordner, ohne Links, mit Grenze.
        #[test]
        fn rm4_geschuetzt_lesen() {
            let d = tempfile::tempdir().expect("tempdir");
            let p = d.path().join("profile.toml");
            std::fs::write(&p, "format = 1\n").expect("schreiben");
            modus(&p, 0o600);
            assert_eq!(geschuetzt_lesen(&p, 64).expect("ok"), "format = 1\n");
            // Grenze: genau 11 Bytes erlaubt, 10 nicht
            assert!(geschuetzt_lesen(&p, 11).is_ok());
            assert!(matches!(
                geschuetzt_lesen(&p, 10),
                Err(AblageFehler::Rechte(t)) if t.contains("groesser als 10")
            ));
            for m in [0o620, 0o602, 0o666] {
                modus(&p, m);
                assert!(
                    matches!(geschuetzt_lesen(&p, 64), Err(AblageFehler::Rechte(_))),
                    "Datei {m:o}"
                );
            }
            modus(&p, 0o600);
            for m in [0o770, 0o702, 0o777] {
                modus(d.path(), m);
                assert!(
                    matches!(geschuetzt_lesen(&p, 64), Err(AblageFehler::Rechte(_))),
                    "Ordner {m:o}"
                );
            }
            modus(d.path(), 0o700);
            // Datei als Symlink, Ordner als Symlink
            let z = d.path().join("ziel.toml");
            std::fs::rename(&p, &z).expect("mv");
            symlink(&z, &p).expect("ln");
            assert!(matches!(
                geschuetzt_lesen(&p, 64),
                Err(AblageFehler::Rechte(_))
            ));
            let w = tempfile::tempdir().expect("tempdir");
            let l = w.path().join("link");
            symlink(d.path(), &l).expect("ln");
            assert!(matches!(
                geschuetzt_lesen(&l.join("ziel.toml"), 64),
                Err(AblageFehler::Rechte(_))
            ));
            // Ordner statt Datei, ungueltiges UTF-8
            assert!(geschuetzt_lesen(d.path(), 64).is_err());
            std::fs::write(&z, [0xff, 0xfe]).expect("schreiben");
            assert!(matches!(
                geschuetzt_lesen(&z, 64),
                Err(AblageFehler::Io { .. })
            ));
        }
    }

    /// Windows: Ein neuer Ordner im Temp-Ordner des Benutzers erfuellt die Regel; Anlegen,
    /// Schreiben, Sperre und erneutes Oeffnen gelingen (echte DACL).
    #[cfg(windows)]
    #[test]
    fn windows_temp_ordner_erfuellt_die_regel() {
        let d = tempfile::tempdir().expect("tempdir");
        let db = d.path().join("ereignisse.db");
        let mut a = oeffnen(&db).expect("oeffnen");
        a.tm()
            .create("t", "x", None, &[], &proxy_tasks::Principal::System)
            .expect("create");
        assert!(matches!(oeffnen(&db), Err(AblageFehler::Gesperrt(_))));
        drop(a);
        let mut b = oeffnen(&db).expect("wieder");
        assert_eq!(b.tm().get("t").expect("t").title, "x");
        // Die echte DACL des Ordners: Besitzer und alle Schreibrechte erlaubt
        use std::os::windows::fs::OpenOptionsExt;
        let f = std::fs::OpenOptions::new()
            .access_mode(0x0002_0000 | 0x80)
            .custom_flags(0x0200_0000 | 0x0020_0000)
            .open(d.path())
            .expect("ordner");
        let s = crate::win::sicherheit(&f).expect("sicherheit");
        assert!(s.dacl.as_ref().is_some_and(|d| !d.is_empty()), "{s:?}");
        assert_eq!(regel::pruefen(&s, "Ordner"), Ok(()), "{s:?}");
    }
}
