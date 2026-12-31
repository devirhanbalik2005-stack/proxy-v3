//! AP 4, Schritt 6b (Teil B, ADR-038): was das Modell außerhalb seines Projekts darf.
//!
//! Mit `zugriff = laufwerk` in den Einstellungen gilt für einen Auftrag:
//!
//! | Bereich | Lesen | Ändern |
//! | --- | --- | --- |
//! | Projekt | frei | frei, eine Datei mit Startwirkung nach Rückfrage |
//! | übriges Laufwerk des Proxy | frei | nach Rückfrage, je Ordner einmal |
//! | andere lokale Laufwerke | frei | gesperrt |
//! | gesperrte Ordner und Zugangsdaten | gesperrt | gesperrt |
//! | alles andere (Netzlaufwerke) | gesperrt | gesperrt |
//!
//! **Bestimmen.** [`Bereiche::ermitteln`] leitet das eigene Laufwerk bei jedem Start aus dem Ort des
//! Programms ab; kein Laufwerk steht im Code. Gesperrt sind der Proxy selbst (Programm,
//! Einstellungen, Event Store, Modellprofil, Broker, Sandbox), Windows, installierte Programme und
//! `AppData` (Browserprofile, Autostart), dazu die Ordner aus der Einstellung `gesperrt`. Unter Linux
//! und macOS gibt es keine Laufwerke: Dort steht der Arbeitsordner an der Stelle des eigenen.
//!
//! **Prüfen.** Das Ergebnis steht als [`EREIGNIS_BEREICHE`] am Auftrag. [`crate::startwirkung`] fragt
//! bei jedem Zugriff erst die Regeln und dann [`Zugriff::urteil`]. Ein `ja` eines Menschen
//! ([`proxy_tasks::WriteAccess`]) gilt für genau einen Ordner samt Unterordnern oder eine Datei, nur
//! zum Schreiben und nur für diesen Auftrag. Es wirkt zweimal: als eigene Regel in `regeln.toml` und
//! hier. Fehlt eines von beiden, wird nicht geschrieben. Gesperrtes wird nie angefragt.
//!
//! **Fragen.** Der Inspector lehnt den Aufruf ab, legt die Anfrage an ([`Zugriff::anfragen`]) und der Zug
//! endet. `proxy-goose auftrag` fragt den Menschen und setzt fort. Nach
//! [`MAX_WRITE_ACCESS_REQUESTS`] Anfragen je Auftrag kommt keine neue dazu.

use std::path::{Path, PathBuf};

use proxy_policy::path::{canonicalize, CanonPath, PathFlavor};
use proxy_policy::{Action, Category};
use proxy_tasks::{
    ApprovalStatus, Occasion, Principal, TaskManager, WriteAccess, WriteAccessRequest,
    MAX_WRITE_ACCESS_PATH, MAX_WRITE_ACCESS_REQUESTS,
};
use serde_json::{json, Value};

use crate::projekt::zeige;
use crate::startwirkung::{
    name_gesperrt, schluessel, vorhandenes_skript, GRUND_AUSSERHALB, GRUND_VERSIONSVERWALTUNG,
};

/// Die Bereiche eines Auftrags, neu bei jeder Änderung ([`Bereiche::als_ereignis`]); `null`: Der
/// Auftrag bleibt wieder in seinem Projekt.
pub const EREIGNIS_BEREICHE: &str = "goose.bereiche";
/// Das Modell wollte eine Freigabe mehr, als ein Auftrag anfragen darf: `pfad`, `goose`.
pub const EREIGNIS_GRENZE: &str = "goose.rueckfragen_grenze";

/// Zugangsdaten nach Namen oder Ort.
pub const GRUND_ZUGANGSDATEN: &str =
    "invariant: passwords, keys and browser profiles are locked on every drive";
/// Ein gesperrter Ordner.
pub const GRUND_BEREICH: &str =
    "invariant: this area is locked (the proxy itself, Windows, installed programs or a folder the \
     user locked)";
/// Schreiben außerhalb des Bereichs, in dem Änderungen möglich sind.
pub const GRUND_NUR_LESEN: &str =
    "invariant: files are changed only on the drive of the proxy, everything else is read-only";
/// Lesen außerhalb der lokalen Laufwerke.
pub const GRUND_FREMD: &str = "invariant: this place is not on a local drive the model may read";
/// Der Pfad enthält Zeichen, die eine Rückfrage verfälschen könnten, oder ist zu lang dafür.
pub const GRUND_ANZEIGE: &str = "invariant: this path cannot be shown to the user safely";
/// Der Mensch hat diesen Ordner oder diese Datei abgelehnt.
pub const GRUND_ABGELEHNT: &str = "invariant: the user declined writing here for this task";
/// Der Mensch entscheidet über den Ordner.
pub const GRUND_FRAGE_ORDNER: &str = "approval needed: the user decides about this folder";
/// Der Mensch entscheidet über die einzelne Datei.
pub const GRUND_FRAGE_DATEI: &str = "approval needed: the user decides about this file";
/// Kennung der Regel in `regeln.toml` für die gesperrten Ordner.
pub const REGEL_GESPERRT: &str = "bereich-gesperrt";

/// Ordner von Windows direkt auf einem Laufwerk.
const SYSTEMORDNER: &[&str] = &[
    "Windows",
    "Windows.old",
    "WinNT",
    "Program Files",
    "Program Files (x86)",
    "Program Files (Arm)",
    "ProgramData",
    "Recovery",
    "Boot",
    "EFI",
    "MSOCache",
    "Config.Msi",
    "$Recycle.Bin",
    "$WinREAgent",
    "$Windows.~BT",
    "$Windows.~WS",
    "System Volume Information",
];
/// Umgebungsvariablen von Windows mit Ordnern des Systems und des Benutzerprofils.
const SYSTEMVARIABLEN: &[&str] = &[
    "SystemRoot",
    "windir",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramFiles(Arm)",
    "ProgramW6432",
    "ProgramData",
    "ALLUSERSPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
];
/// Ordner mit Zugangsdaten: jeder Teil des Pfades.
const ZUGANG_ORDNER: &[&str] = &[
    "appdata",
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".gcloud",
    ".oci",
    ".password-store",
    ".mozilla",
    ".thunderbird",
];
/// Dateien mit Zugangsdaten, oder in denen welche stehen können.
const ZUGANG_DATEIEN: &[&str] = &[
    ".env",
    ".envrc",
    ".git-credentials",
    ".netrc",
    "_netrc",
    ".npmrc",
    ".pypirc",
    ".pgpass",
    "pgpass.conf",
    ".my.cnf",
    ".htpasswd",
    "credentials",
    "credentials.json",
    "credentials.toml",
    "client_secret.json",
    "secrets.json",
    "secrets.toml",
    "secrets.yaml",
    "secrets.yml",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ecdsa_sk",
    "id_ed25519",
    "id_ed25519_sk",
    "wallet.dat",
    "unattend.xml",
    "autounattend.xml",
    "usrclass.dat",
    "rclone.conf",
    ".s3cfg",
    ".boto",
    ".vault-token",
    // Abbilder des Arbeitsspeichers
    "pagefile.sys",
    "swapfile.sys",
    "hiberfil.sys",
    "memory.dmp",
    // Browser, auch in einem mitgenommenen Profil
    "login data",
    "login data for account",
    "web data",
    "cookies",
    "cookies.sqlite",
    "key3.db",
    "key4.db",
    "cert8.db",
    "cert9.db",
    "logins.json",
    "signons.sqlite",
];
/// Anfänge von Dateinamen mit Zugangsdaten (`.env.local`, `NTUSER.DAT.LOG1`).
const ZUGANG_ANFAENGE: &[&str] = &[".env.", "ntuser."];
/// Endungen von Schlüsseln und Passwortspeichern.
const ZUGANG_ENDUNGEN: &[&str] = &[
    "pem",
    "key",
    "pfx",
    "p12",
    "ppk",
    "jks",
    "keystore",
    "kdb",
    "kdbx",
    "psafe3",
    "opvault",
    "agilekeychain",
    "1pif",
    "ovpn",
    "rdp",
];

/// Warum ein Ordner gesperrt ist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sperrart {
    /// Gehört dem Proxy.
    Proxy,
    /// Windows, Programme und das Benutzerprofil.
    System,
    /// Aus der Einstellung `gesperrt`.
    Eigen,
}

impl Sperrart {
    fn als_str(self) -> &'static str {
        match self {
            Sperrart::Proxy => "proxy",
            Sperrart::System => "system",
            Sperrart::Eigen => "eigen",
        }
    }

    fn aus_str(t: &str) -> Option<Self> {
        [Sperrart::Proxy, Sperrart::System, Sperrart::Eigen]
            .into_iter()
            .find(|a| a.als_str() == t)
    }

    /// Für Anzeigen an den Menschen.
    pub fn name(self) -> &'static str {
        match self {
            Sperrart::Proxy => "gehört dem Proxy",
            Sperrart::System => "Windows, Programme oder Benutzerprofil",
            Sperrart::Eigen => "von Ihnen gesperrt",
        }
    }
}

/// Die Bereiche auf diesem Rechner, wie sie beim Start galten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bereiche {
    /// Hier sind Änderungen nach Rückfrage möglich: das Laufwerk des Proxy, ohne Laufwerke der
    /// Arbeitsordner.
    eigen: CanonPath,
    /// Weitere lokale Laufwerke, nur zum Lesen.
    lesen: Vec<CanonPath>,
    /// Ordner mit den Projekten.
    arbeitsordner: CanonPath,
    gesperrt: Vec<(CanonPath, Sperrart)>,
}

/// Woraus [`Bereiche`] entstehen; alle Pfade absolut, ohne Links und Kurznamen.
#[derive(Debug, Clone, Default)]
struct Vorgaben {
    programm: String,
    arbeitsordner: String,
    /// Wurzeln der lokalen Laufwerke, das eigene eingeschlossen.
    laufwerke: Vec<String>,
    /// Ordner des Proxy.
    proxy_ordner: Vec<String>,
    /// Dateien des Proxy; gesperrt ist jeweils ihr Ordner.
    proxy_dateien: Vec<String>,
    system: Vec<String>,
    eigene: Vec<String>,
}

/// Was dem Proxy gehört und was der Mensch sperrt; für [`Bereiche::ermitteln`].
#[derive(Debug, Clone, Default)]
pub struct Eigentum {
    pub dateien: Vec<PathBuf>,
    pub ordner: Vec<PathBuf>,
    pub gesperrt: Vec<PathBuf>,
}

/// Der Ordner, in dem `p` liegt; `None` für ein Laufwerk.
fn oben(p: &CanonPath) -> Option<CanonPath> {
    let n = p.components().len();
    let alle = p.prefixes();
    canonicalize(alle.get(n.checked_sub(1)?)?, p.flavor()).ok()
}

fn wurzel(p: &CanonPath) -> Option<CanonPath> {
    canonicalize(p.prefixes().first()?, p.flavor()).ok()
}

impl Bereiche {
    /// Bestimmt die Bereiche für den eingestellten `arbeitsordner`. `programm` ist die laufende
    /// Programmdatei: Ihr Laufwerk ist das eigene.
    pub fn ermitteln(
        programm: &Path,
        arbeitsordner: &Path,
        eigentum: &Eigentum,
    ) -> Result<Bereiche, String> {
        let t = |p: &PathBuf| zeige(&crate::projekt::echter_pfad(p));
        let system = if cfg!(windows) {
            SYSTEMVARIABLEN
                .iter()
                .filter_map(std::env::var_os)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| t(&p))
                .collect()
        } else {
            Vec::new()
        };
        Self::zusammenstellen(
            PathFlavor::native(),
            &Vorgaben {
                programm: t(&programm.to_path_buf()),
                arbeitsordner: t(&arbeitsordner.to_path_buf()),
                laufwerke: proxy_policy::fs::local_drives(),
                proxy_ordner: eigentum.ordner.iter().map(t).collect(),
                proxy_dateien: eigentum.dateien.iter().map(t).collect(),
                system,
                eigene: eigentum.gesperrt.iter().map(t).collect(),
            },
        )
    }

    fn zusammenstellen(art: PathFlavor, v: &Vorgaben) -> Result<Bereiche, String> {
        let pfad = |t: &String| {
            canonicalize(t, art).map_err(|e| format!("{t}: Dieser Pfad geht hier nicht ({e})."))
        };
        let programm = pfad(&v.programm)?;
        let arbeitsordner = pfad(&v.arbeitsordner)?;
        let laufwerke = v
            .laufwerke
            .iter()
            .map(pfad)
            .collect::<Result<Vec<_>, _>>()?;
        let eigen = match art {
            PathFlavor::Posix => arbeitsordner.clone(),
            PathFlavor::Windows => {
                let w = wurzel(&programm)
                    .filter(|w| laufwerke.contains(w))
                    .ok_or_else(|| {
                        format!(
                            "Der Proxy liegt nicht auf einem lokalen Laufwerk ({}).",
                            v.programm
                        )
                    })?;
                if !arbeitsordner.starts_with(&w) {
                    return Err(format!(
                        "Der Arbeitsordner {arbeitsordner} liegt nicht auf dem Laufwerk des Proxy \
                         ({w}). Mit zugriff = laufwerk ändert der Proxy nur dort Dateien. Verschieben \
                         Sie den Arbeitsordner oder den Proxy."
                    ));
                }
                w
            }
        };

        let mut gesperrt: Vec<(CanonPath, Sperrart)> = Vec::new();
        for t in v.proxy_dateien.iter().chain([&v.programm]) {
            let datei = pfad(t)?;
            let ordner = oben(&datei).ok_or_else(|| format!("{t}: Das ist keine Datei."))?;
            if !arbeitsordner.starts_with(&ordner) {
                gesperrt.push((ordner, Sperrart::Proxy));
            } else if ordner.starts_with(&eigen) {
                // Ihr Ordner lässt sich nicht sperren, ohne die Projekte mit zu sperren. Daneben könnte
                // das Modell dem Proxy etwas unterschieben
                return Err(format!(
                    "{datei} gehört dem Proxy und liegt im Arbeitsordner oder in einem Ordner darüber. \
                     Mit zugriff = laufwerk braucht der Proxy einen eigenen Ordner neben dem \
                     Arbeitsordner {arbeitsordner}."
                ));
            } else {
                // Unter Linux und macOS außerhalb des Bereichs, in dem etwas erlaubt ist
                gesperrt.push((datei, Sperrart::Proxy));
            }
        }
        for t in &v.proxy_ordner {
            gesperrt.push((pfad(t)?, Sperrart::Proxy));
        }
        if art == PathFlavor::Windows {
            for l in &laufwerke {
                for s in SYSTEMORDNER {
                    gesperrt.push((pfad(&format!("{l}{s}"))?, Sperrart::System));
                }
            }
        }
        // Eine Variable kann auf ein Netzlaufwerk oder einen Kurznamen zeigen: Dort ist ohnehin
        // nichts erlaubt
        gesperrt.extend(
            v.system
                .iter()
                .filter_map(|t| pfad(t).ok())
                .filter(|p| !p.components().is_empty())
                .map(|p| (p, Sperrart::System)),
        );
        for t in &v.eigene {
            gesperrt.push((pfad(t)?, Sperrart::Eigen));
        }
        let mut einmal: Vec<(CanonPath, Sperrart)> = Vec::new();
        for (p, a) in gesperrt {
            if !einmal.iter().any(|(q, _)| *q == p) {
                einmal.push((p, a));
            }
        }

        let b = Bereiche {
            lesen: laufwerke.into_iter().filter(|l| *l != eigen).collect(),
            eigen,
            arbeitsordner,
            gesperrt: einmal,
        };
        b.frei(&b.arbeitsordner, "Der Arbeitsordner")?;
        Ok(b)
    }

    /// `was` in `pfad` liegt in keinem gesperrten Ordner.
    fn frei(&self, pfad: &CanonPath, was: &str) -> Result<(), String> {
        if let Some((s, art)) = self.gesperrt.iter().find(|(s, _)| pfad.starts_with(s)) {
            return Err(format!(
                "{was} {pfad} liegt in einem gesperrten Ordner: {s} ({}).",
                art.name()
            ));
        }
        if zugangsdaten(pfad) {
            return Err(format!(
                "{was} {pfad} liegt in einem Ordner für Zugangsdaten oder in einem Benutzerprofil \
                 (AppData). Nehmen Sie einen anderen."
            ));
        }
        Ok(())
    }

    /// Das Projekt in `ordner` liegt nicht in einem gesperrten Ordner.
    pub fn projekt_frei(&self, ordner: &Path) -> Result<(), String> {
        let p = canonicalize(&zeige(ordner), self.eigen.flavor()).map_err(|e| e.to_string())?;
        self.frei(&p, "Das Projekt")
    }

    /// Ordner, in denen Lesen erlaubt ist, soweit nicht gesperrt.
    pub fn lesbar(&self) -> Vec<String> {
        std::iter::once(&self.eigen)
            .chain(&self.lesen)
            .map(CanonPath::to_string)
            .collect()
    }

    /// Hier fragt der Proxy, bevor er außerhalb des Projekts etwas ändert.
    pub fn nach_rueckfrage(&self) -> String {
        self.eigen.to_string()
    }

    /// Weitere Laufwerke, nur zum Lesen.
    pub fn nur_lesen(&self) -> Vec<String> {
        self.lesen.iter().map(CanonPath::to_string).collect()
    }

    /// Gesperrte Ordner und Dateien mit dem Grund.
    pub fn gesperrte(&self) -> Vec<(String, Sperrart)> {
        self.gesperrt
            .iter()
            .map(|(p, a)| (p.to_string(), *a))
            .collect()
    }

    /// Inhalt von [`EREIGNIS_BEREICHE`].
    pub fn als_ereignis(&self) -> Value {
        json!({
            "eigen": self.eigen.to_string(),
            "lesen": self.nur_lesen(),
            "arbeitsordner": self.arbeitsordner.to_string(),
            "gesperrt": self
                .gesperrt
                .iter()
                .map(|(p, a)| json!({ "pfad": p.to_string(), "art": a.als_str() }))
                .collect::<Vec<_>>(),
        })
    }

    fn aus_ereignis(v: &Value, art: PathFlavor) -> Option<Bereiche> {
        let pfad = |v: &Value| canonicalize(v.as_str()?, art).ok();
        Some(Bereiche {
            eigen: pfad(&v["eigen"])?,
            lesen: v["lesen"]
                .as_array()?
                .iter()
                .map(pfad)
                .collect::<Option<_>>()?,
            arbeitsordner: pfad(&v["arbeitsordner"])?,
            gesperrt: v["gesperrt"]
                .as_array()?
                .iter()
                .map(|g| Some((pfad(&g["pfad"])?, Sperrart::aus_str(g["art"].as_str()?)?)))
                .collect::<Option<_>>()?,
        })
    }
}

/// Zeigt der Name auf Zugangsdaten? Ohne Blick auf die Platte.
fn zugangsdaten(pfad: &CanonPath) -> bool {
    let teile: Vec<String> = pfad.components().iter().map(|t| schluessel(t)).collect();
    // Ein Passwortspeicher ist unter macOS ein Ordner: Endungen zählen darum in jedem Teil
    teile.iter().any(|t| {
        ZUGANG_ORDNER.contains(&t.as_str())
            || t.rsplit_once('.')
                .is_some_and(|(_, e)| ZUGANG_ENDUNGEN.contains(&e))
    }) || teile.last().is_some_and(|t| {
        ZUGANG_DATEIEN.contains(&t.as_str()) || ZUGANG_ANFAENGE.iter().any(|a| t.starts_with(a))
    })
}

/// Was ein Zugriff braucht.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Urteil {
    /// Es entscheiden allein die Regeln.
    Frei,
    /// Der Mensch entscheidet über diesen Ordner oder diese Datei.
    Fragen(WriteAccess),
    Gesperrt(&'static str),
}

/// Bereiche und Freigaben eines Auftrags, wie sie der Event Store nennt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Zugriff {
    /// Auftrag, zu dem die Freigaben gehören.
    pub(crate) auftrag: String,
    projekt: CanonPath,
    bereiche: Bereiche,
    /// Entschiedene und offene Anfragen dieses Auftrags.
    anfragen: Vec<(CanonPath, WriteAccessRequest)>,
}

impl Zugriff {
    /// Der Zugriff des Auftrags `wf` auf `projekt`; `Ok(None)`: Er bleibt in seinem Projekt. `Err`: Der
    /// Eintrag ist nicht lesbar, dann ist alles gesperrt.
    pub(crate) fn lesen(
        tm: &TaskManager,
        wf: &str,
        projekt: &Path,
    ) -> Result<Option<Zugriff>, String> {
        let art = PathFlavor::native();
        let Some(v) = letzte(tm, wf)?.filter(|v| !v["bereiche"].is_null()) else {
            return Ok(None);
        };
        let bereiche = Bereiche::aus_ereignis(&v["bereiche"], art)
            .ok_or_else(|| format!("{EREIGNIS_BEREICHE} of task {wf} is malformed"))?;
        let anfragen = tm
            .write_access(wf)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|r| {
                Ok((
                    canonicalize(&r.access.path, art).map_err(|e| e.to_string())?,
                    r,
                ))
            })
            .collect::<Result<_, String>>()?;
        Ok(Some(Zugriff {
            auftrag: wf.to_owned(),
            projekt: canonicalize(&zeige(projekt), art).map_err(|e| e.to_string())?,
            bereiche,
            anfragen,
        }))
    }

    /// `pfad` ist das Projekt oder liegt darin.
    pub(crate) fn im_projekt(&self, pfad: &CanonPath) -> bool {
        pfad.starts_with(&self.projekt)
    }

    /// `roh` ist ein vollständiger Pfad außerhalb des Projekts. Unter Linux und macOS zählt nur der
    /// Arbeitsordner: Sonst liest ein Lesewerkzeug `/src/x.c` wie bisher als `src/x.c` im Projekt.
    pub(crate) fn aussen(&self, roh: &str) -> bool {
        canonicalize(roh.trim(), self.projekt.flavor()).is_ok_and(|p| {
            !self.im_projekt(&p)
                && (p.flavor() == PathFlavor::Windows || p.starts_with(&self.bereiche.eigen))
        })
    }

    /// Urteil über einen Zugriff, ohne die Freigaben. `skript`: Unter diesem Pfad liegt schon ein
    /// Skript.
    fn urteil(&self, pfad: &CanonPath, art: Category, skript: bool) -> Urteil {
        let b = &self.bereiche;
        let nur_lesen = art == Category::Read;
        if name_gesperrt(pfad, true).is_some() {
            return Urteil::Gesperrt(GRUND_VERSIONSVERWALTUNG);
        }
        if zugangsdaten(pfad) {
            return Urteil::Gesperrt(GRUND_ZUGANGSDATEN);
        }
        if b.gesperrt.iter().any(|(s, _)| pfad.starts_with(s)) {
            return Urteil::Gesperrt(GRUND_BEREICH);
        }
        let drinnen = self.im_projekt(pfad);
        if nur_lesen {
            let lesbar = drinnen
                || pfad.starts_with(&b.eigen)
                || b.lesen.iter().any(|l| pfad.starts_with(l));
            return if lesbar {
                Urteil::Frei
            } else {
                Urteil::Gesperrt(GRUND_FREMD)
            };
        }
        if !drinnen && !pfad.starts_with(&b.eigen) {
            return Urteil::Gesperrt(GRUND_NUR_LESEN);
        }
        let startet = skript || name_gesperrt(pfad, false).is_some();
        if drinnen && !startet {
            return Urteil::Frei;
        }
        let Some(ordner) = oben(pfad) else {
            return Urteil::Gesperrt(GRUND_AUSSERHALB);
        };
        // Ein Ja für das ganze Laufwerk oder den Ordner aller Projekte gibt es nicht
        let einzeln = startet || b.arbeitsordner.starts_with(&ordner);
        let ziel = if einzeln { pfad } else { &ordner }.to_string();
        let ganz = pfad.to_string();
        if ganz.len() > MAX_WRITE_ACCESS_PATH || ganz.chars().any(proxy_plan::verbotenes_zeichen) {
            return Urteil::Gesperrt(GRUND_ANZEIGE);
        }
        Urteil::Fragen(WriteAccess {
            path: ziel,
            folder: !einzeln,
        })
    }

    /// Wie der Mensch über `gefragt` entschieden hat; `None`: noch nicht. Für einen Ordner zählt die
    /// Entscheidung über den nächsten Ordner darüber, für eine Datei nur ihre eigene.
    fn entschieden(&self, gefragt: &WriteAccess) -> Option<bool> {
        let ziel = canonicalize(&gefragt.path, self.projekt.flavor()).ok()?;
        self.anfragen
            .iter()
            .filter(|(p, r)| {
                r.access.folder == gefragt.folder
                    && r.status != ApprovalStatus::Pending
                    && ziel.starts_with(p)
                    && (gefragt.folder || p.starts_with(&ziel))
            })
            .max_by_key(|(p, _)| p.components().len())
            .map(|(_, r)| r.status == ApprovalStatus::Granted)
    }

    /// Urteil mit den Entscheidungen des Menschen. `physisch`: Pfad derselben Datei in einer
    /// Arbeitskopie.
    pub(crate) fn pruefen(&self, pfad: &str, physisch: Option<&str>, art: Category) -> Urteil {
        let Ok(p) = canonicalize(pfad, self.projekt.flavor()) else {
            return Urteil::Gesperrt(GRUND_AUSSERHALB);
        };
        let skript = art == Category::Write
            && [Some(pfad), physisch]
                .into_iter()
                .flatten()
                .any(|p| vorhandenes_skript(Path::new(p)));
        match self.urteil(&p, art, skript) {
            Urteil::Fragen(w) => match self.entschieden(&w) {
                Some(true) => Urteil::Frei,
                Some(false) => Urteil::Gesperrt(GRUND_ABGELEHNT),
                None => Urteil::Fragen(w),
            },
            u => u,
        }
    }
}

impl Zugriff {
    /// Legt für `aktion` die Anfrage an den Menschen an, wenn er darüber entscheidet. Am Schritt steht
    /// stattdessen [`EREIGNIS_GRENZE`], wenn der Auftrag nichts mehr anfragen darf.
    pub(crate) fn anfragen(
        &self,
        tm: &mut TaskManager,
        aktion: &Action,
        goose: &Value,
    ) -> Result<(), String> {
        let (Some(datei), Some(schritt)) = (aktion.path.as_deref(), aktion.task_id.as_deref())
        else {
            return Ok(());
        };
        let Urteil::Fragen(w) = self.pruefen(datei, None, aktion.category) else {
            return Ok(());
        };
        let text = |e: proxy_tasks::TaskError| e.to_string();
        let bisher = tm.write_access(&self.auftrag).map_err(text)?;
        if bisher.len() >= MAX_WRITE_ACCESS_REQUESTS && !bisher.iter().any(|r| r.access == w) {
            return tm
                .record_goose(
                    schritt,
                    EREIGNIS_GRENZE,
                    json!({ "pfad": datei, "goose": goose }),
                    &Principal::System,
                )
                .map(|_| ())
                .map_err(text);
        }
        let anlass = Occasion {
            file: canonicalize(datei, self.projekt.flavor())
                .map_or_else(|_| datei.to_owned(), |p| p.to_string()),
            step: schritt.to_owned(),
        };
        tm.request_write_access(&self.auftrag, &w, &anlass, &Principal::System)
            .map(|_| ())
            .map_err(text)
    }
}

/// Das jüngste [`EREIGNIS_BEREICHE`] von `wf`.
fn letzte(tm: &TaskManager, wf: &str) -> Result<Option<Value>, String> {
    tm.store()
        .task_events(wf)
        .map_err(|e| e.to_string())?
        .into_iter()
        .rfind(|e| e.kind == EREIGNIS_BEREICHE)
        .map(|e| e.payload_value().map_err(|e| e.to_string()))
        .transpose()
}

/// Hält fest, welche Bereiche für `wf` ab jetzt gelten, wenn sich etwas geändert hat.
pub(crate) fn festhalten(
    tm: &mut TaskManager,
    wf: &str,
    bereiche: Option<&Bereiche>,
) -> Result<(), String> {
    let neu = bereiche.map_or(Value::Null, Bereiche::als_ereignis);
    let alt = letzte(tm, wf)?.map_or(Value::Null, |mut v| v["bereiche"].take());
    if alt == neu {
        return Ok(());
    }
    tm.record_goose(
        wf,
        EREIGNIS_BEREICHE,
        json!({ "bereiche": neu }),
        &Principal::System,
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// Freigegebene Ordner und Dateien des Auftrags.
pub(crate) fn freigegeben(tm: &TaskManager, wf: &str) -> Result<Vec<WriteAccess>, String> {
    Ok(tm
        .write_access(wf)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|r| r.status == ApprovalStatus::Granted)
        .map(|r| r.access)
        .collect())
}

/// Was der Mensch bisher entschieden hat, für die Nachricht an das Modell; `None`: noch nichts. Fester
/// Text und je Ordner oder Datei eine Zeile.
pub(crate) fn hinweis(tm: &TaskManager, wf: &str) -> Result<Option<String>, String> {
    let mut zeilen = Vec::new();
    for r in tm.write_access(wf).map_err(|e| e.to_string())? {
        let was = match (r.status, r.access.folder) {
            (ApprovalStatus::Pending, _) => continue,
            (ApprovalStatus::Granted, true) => "allowed, with its subfolders",
            (ApprovalStatus::Granted, false) => "allowed, only this file",
            _ => "declined, go on without it",
        };
        zeilen.push(format!("- {}: {was}", r.access.path));
    }
    Ok((!zeilen.is_empty()).then(|| {
        format!(
            "Decisions of the user about writing outside the usual places, for this task only:\n{}\n\
             If a write call was refused because it waited for such a decision and is now allowed, \
             make it again.",
            zeilen.join("\n")
        )
    }))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use proxy_diagnostics::bestand::ablehnungsgrund;
    use proxy_policy::fs::FakeFs;
    use proxy_policy::{Effect, Engine, Policy};
    use proxy_tasks::write_access_sha256;

    use super::*;
    use crate::startwirkung::{entscheiden, Schutz, GRUND_STARTWIRKUNG};
    use Category::{Read, Write};
    use PathFlavor::{Posix, Windows};

    /// Rechner mit Laufwerk C: (Windows) und E:; der Proxy liegt auf `lw`, dort auch die Projekte.
    fn rechner(lw: char) -> Vorgaben {
        let auf = |t: &str| format!("{lw}:\\{t}");
        Vorgaben {
            programm: auf(r"Proxy\bin\proxy-goose.exe"),
            arbeitsordner: auf("Projekte"),
            laufwerke: vec!["C:\\".into(), "E:\\".into(), "F:\\".into()],
            proxy_ordner: vec![auf(r"ProxySandbox\arbeit")],
            proxy_dateien: vec![
                auf(r"Proxy\daten\store.db"),
                auf(r"Proxy\einstellungen.conf"),
            ],
            system: vec![r"C:\Users\alice\AppData\Roaming".into()],
            eigene: vec![r"E:\Steuer".into()],
        }
    }

    fn windows(v: &Vorgaben) -> Bereiche {
        Bereiche::zusammenstellen(Windows, v).expect("Bereiche")
    }

    fn z(b: Bereiche, projekt: &str) -> Zugriff {
        let art = b.eigen.flavor();
        Zugriff {
            auftrag: "t-1".into(),
            projekt: canonicalize(projekt, art).expect("Projekt"),
            bereiche: b,
            anfragen: Vec::new(),
        }
    }

    fn mit(mut z: Zugriff, entscheidungen: &[(&str, bool, ApprovalStatus)]) -> Zugriff {
        z.anfragen = entscheidungen
            .iter()
            .map(|(p, folder, status)| {
                let access = WriteAccess {
                    path: (*p).to_owned(),
                    folder: *folder,
                };
                let r = WriteAccessRequest {
                    sha256: write_access_sha256("t-1", &access),
                    access,
                    occasion: Occasion::default(),
                    approval_id: 1,
                    status: *status,
                };
                (canonicalize(p, z.projekt.flavor()).expect("Pfad"), r)
            })
            .collect();
        z
    }

    fn fragt(pfad: &str, folder: bool) -> Urteil {
        Urteil::Fragen(WriteAccess {
            path: pfad.to_owned(),
            folder,
        })
    }

    #[test]
    fn eigenes_laufwerk_ist_das_des_programms() {
        for (lw, andere) in [('C', ["E:\\", "F:\\"]), ('E', ["C:\\", "F:\\"])] {
            let b = windows(&rechner(lw));
            assert_eq!(b.nach_rueckfrage(), format!("{lw}:\\"));
            assert_eq!(b.nur_lesen(), andere);
            assert_eq!(b.lesbar().len(), 3);
        }
        // Der Buchstabe steht nirgends im Code: jeder andere geht auch
        let mut v = rechner('Q');
        v.laufwerke.push("Q:\\".into());
        assert_eq!(windows(&v).nach_rueckfrage(), "Q:\\");
    }

    /// Die Tabelle aus der Beschreibung des Moduls.
    #[test]
    fn jeder_bereich() {
        let z = z(windows(&rechner('E')), r"E:\Projekte\rechner");
        for (pfad, lesen, schreiben) in [
            // Projekt
            (r"E:\Projekte\rechner\src\x.c", Urteil::Frei, Urteil::Frei),
            (
                r"E:\Projekte\rechner\Makefile",
                Urteil::Frei,
                fragt(r"E:\Projekte\rechner\Makefile", false),
            ),
            // übriges eigenes Laufwerk
            (
                r"E:\Projekte\anderes\src\x.c",
                Urteil::Frei,
                fragt(r"E:\Projekte\anderes\src", true),
            ),
            (
                r"E:\Ablage\a\x.md",
                Urteil::Frei,
                fragt(r"E:\Ablage\a", true),
            ),
            (
                r"E:\Ablage\a\start.bat",
                Urteil::Frei,
                fragt(r"E:\Ablage\a\start.bat", false),
            ),
            // nie das ganze Laufwerk oder alle Projekte auf einmal
            (r"E:\x.md", Urteil::Frei, fragt(r"E:\x.md", false)),
            (
                r"E:\Projekte\x.md",
                Urteil::Frei,
                fragt(r"E:\Projekte\x.md", false),
            ),
            // andere lokale Laufwerke
            (
                r"C:\Daten\x.md",
                Urteil::Frei,
                Urteil::Gesperrt(GRUND_NUR_LESEN),
            ),
            (
                r"F:\start.bat",
                Urteil::Frei,
                Urteil::Gesperrt(GRUND_NUR_LESEN),
            ),
            // kein lokales Laufwerk, etwa ein Netzlaufwerk
            (
                r"N:\x.md",
                Urteil::Gesperrt(GRUND_FREMD),
                Urteil::Gesperrt(GRUND_NUR_LESEN),
            ),
        ] {
            assert_eq!(z.pruefen(pfad, None, Read), lesen, "{pfad}");
            assert_eq!(z.pruefen(pfad, None, Write), schreiben, "{pfad}");
        }
    }

    /// Gesperrtes ist zum Lesen und Schreiben zu, auf jedem Laufwerk und in jeder Schreibweise, auch
    /// wenn ein Mensch den Ordner darüber freigegeben hat.
    #[test]
    fn gesperrt_geht_vor() {
        let ja = ApprovalStatus::Granted;
        let z = mit(
            z(windows(&rechner('E')), r"E:\Projekte\rechner"),
            &[
                (r"E:\", true, ja),
                (r"E:\Proxy", true, ja),
                (r"E:\Proxy\daten\store.db", false, ja),
                (r"E:\Steuer", true, ja),
            ],
        );
        for (pfad, grund) in [
            (r"E:\Proxy\bin\proxy-goose.exe", GRUND_BEREICH),
            (r"E:\Proxy\bin\neu.dll", GRUND_BEREICH),
            (r"E:\Proxy\daten\store.db", GRUND_BEREICH),
            (r"E:\Proxy\daten\tief\neu.txt", GRUND_BEREICH),
            (r"E:\Proxy\einstellungen.conf", GRUND_BEREICH),
            (r"E:\ProxySandbox\arbeit\a\x.c", GRUND_BEREICH),
            (r"e:\PROXY\Daten\STORE.DB", GRUND_BEREICH),
            ("E:/Proxy/daten/store.db", GRUND_BEREICH),
            (r"E:\\Proxy\\daten\\store.db", GRUND_BEREICH),
            (r"E:\Steuer\2026.txt", GRUND_BEREICH),
            (r"C:\Windows\System32\drivers\etc\hosts", GRUND_BEREICH),
            (r"E:\Windows\x", GRUND_BEREICH),
            (r"F:\$Recycle.Bin\x", GRUND_BEREICH),
            (r"C:\Program Files (x86)\a\b.ini", GRUND_BEREICH),
            (r"C:\ProgramData\x", GRUND_BEREICH),
            // Autostart und Browserprofile, auch bei einem anderen Benutzer
            (
                r"C:\Users\bob\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\x.txt",
                GRUND_ZUGANGSDATEN,
            ),
            (r"C:\Users\alice\.ssh\id_ed25519", GRUND_ZUGANGSDATEN),
            (r"E:\Ablage\passwoerter.KDBX", GRUND_ZUGANGSDATEN),
            (r"E:\Ablage\web\.env.local", GRUND_ZUGANGSDATEN),
            (r"E:\Projekte\rechner\tls\server.key", GRUND_ZUGANGSDATEN),
            (r"C:\Users\alice\NTUSER.DAT.LOG1", GRUND_ZUGANGSDATEN),
            (r"E:\Projekte\rechner\.git\config", GRUND_VERSIONSVERWALTUNG),
            (r"C:\alt\.SVN\entries", GRUND_VERSIONSVERWALTUNG),
        ] {
            for art in [Read, Write] {
                assert_eq!(
                    z.pruefen(pfad, None, art),
                    Urteil::Gesperrt(grund),
                    "{pfad}"
                );
            }
        }
        // Pfade, die keine sind: Kurzname, Datenstrom, Netz, Gerät, Punkt am Ende, `..`
        for pfad in [
            r"E:\PROXY~1\store.db",
            r"E:\Ablage\x.md:strom",
            r"\\rechner\freigabe\x.md",
            r"\\localhost\E$\Proxy\daten\store.db",
            r"\\?\E:\Ablage\x.md",
            r"\\.\E:\Ablage\x.md",
            r"E:\Proxy.\daten\store.db",
            r"E:\Ablage\..\Proxy\daten\store.db",
            "x.md",
        ] {
            for art in [Read, Write] {
                assert!(
                    matches!(z.pruefen(pfad, None, art), Urteil::Gesperrt(_)),
                    "{pfad}"
                );
            }
            assert!(!z.aussen(pfad), "{pfad}");
        }
        // ähnlich heißt nicht gleich
        for pfad in [
            r"E:\Proxy2\x.md",
            r"E:\Steuer 2026\x.md",
            r"E:\Ablage\umwelt.env.md",
        ] {
            assert_eq!(z.pruefen(pfad, None, Read), Urteil::Frei, "{pfad}");
        }
    }

    /// Ein Ja gilt für den Ordner samt Unterordnern und sonst nichts; ein Nein darunter geht vor.
    #[test]
    fn entscheidungen_gelten_genau() {
        use ApprovalStatus::{Denied, Granted, Pending};
        let z = mit(
            z(windows(&rechner('E')), r"E:\Projekte\rechner"),
            &[
                (r"E:\Ablage", true, Granted),
                (r"E:\Ablage\privat", true, Denied),
                (r"E:\Ablage\privat\offen", true, Granted),
                (r"E:\Offen", true, Pending),
                (r"E:\Ablage\start.bat", false, Granted),
                (r"E:\nein.md", false, Denied),
                (r"C:\Daten", true, Granted),
            ],
        );
        for (pfad, urteil) in [
            (r"E:\Ablage\x.md", Urteil::Frei),
            (r"e:\ablage\TIEF\x.md", Urteil::Frei),
            (r"E:\Ablage\privat\x.md", Urteil::Gesperrt(GRUND_ABGELEHNT)),
            (
                r"E:\Ablage\privat\tief\x.md",
                Urteil::Gesperrt(GRUND_ABGELEHNT),
            ),
            (r"E:\Ablage\privat\offen\x.md", Urteil::Frei),
            // daneben, darüber, nur ähnlich
            (r"E:\Ablage2\x.md", fragt(r"E:\Ablage2", true)),
            (r"E:\Ablag\x.md", fragt(r"E:\Ablag", true)),
            (r"E:\Offen\x.md", fragt(r"E:\Offen", true)),
            // Startwirkung: nur die eigene Entscheidung zählt
            (r"E:\Ablage\start.bat", Urteil::Frei),
            (
                r"E:\Ablage\start2.bat",
                fragt(r"E:\Ablage\start2.bat", false),
            ),
            (
                r"E:\Ablage\tief\start.bat",
                fragt(r"E:\Ablage\tief\start.bat", false),
            ),
            (r"E:\nein.md", Urteil::Gesperrt(GRUND_ABGELEHNT)),
            // Ein Ja macht kein anderes Laufwerk beschreibbar
            (r"C:\Daten\x.md", Urteil::Gesperrt(GRUND_NUR_LESEN)),
        ] {
            assert_eq!(z.pruefen(pfad, None, Write), urteil, "{pfad}");
        }
        // Eine Freigabe zum Schreiben ändert am Lesen nichts
        assert_eq!(z.pruefen(r"E:\nein.md", None, Read), Urteil::Frei);
        // Eine Datei mit dem Namen des freigegebenen Ordners gehört dem Ordner darüber
        assert_eq!(
            z.pruefen(r"E:\Ablage", None, Write),
            fragt(r"E:\Ablage", false)
        );
    }

    /// Geschrieben wird nur, wenn die Regeln und die Freigabe des Menschen es erlauben. Gefragt wird nur,
    /// während ein Schritt läuft, und nie aus einer Arbeitskopie.
    #[test]
    fn zwei_schloesser() {
        let regeln = |t: &str| {
            let kopf = "version = 1\n";
            let p = Policy::from_toml(&format!("{kopf}{t}"), Windows).expect("regeln");
            Engine::new(p, FakeFs::default())
        };
        let offen = regeln(
            "[[rule]]\nid = \"alles\"\neffect = \"allow\"\ncategories = [\"read\", \"write\"]\n\
             paths = ['C:\\', 'E:\\']\n",
        );
        let zu = regeln("");
        let verboten = regeln(
            "[[rule]]\nid = \"nein\"\neffect = \"deny\"\ncategories = [\"write\"]\npaths = ['E:\\']\n",
        );
        let schutz = |status: Option<ApprovalStatus>| {
            let z = z(windows(&rechner('E')), r"E:\Projekte\rechner");
            Schutz::Laufwerk(Some(Arc::new(match status {
                Some(s) => mit(z, &[(r"E:\Ablage", true, s)]),
                None => z,
            })))
        };
        let fragen = |e: &Engine<FakeFs>, s: &Schutz, pfad: &str, zustand: &str, kopie| {
            let mut a = Action::new(Principal::Agent("coder".into()), Write);
            a.path = Some(pfad.to_owned());
            a.task_state = Some(zustand.to_owned());
            let d = entscheiden(e, s, &a, kopie, false);
            (d.effect, d.reason)
        };
        let (deny, frage) = (Effect::Deny, Effect::RequireApproval);
        let ziel = r"E:\Ablage\x.md";
        let nichts = schutz(None);
        let ordner = (frage, GRUND_FRAGE_ORDNER.to_owned());
        assert_eq!(fragen(&offen, &nichts, ziel, "RUNNING", None), ordner);
        assert_eq!(fragen(&zu, &nichts, ziel, "RUNNING", None), ordner);
        assert_eq!(fragen(&verboten, &nichts, ziel, "RUNNING", None).0, deny);
        for zustand in ["PLANNING", "READY", ""] {
            assert_eq!(fragen(&offen, &nichts, ziel, zustand, None).0, deny);
        }
        let kopie = Some(r"E:\kopie\x.md");
        assert_eq!(
            fragen(&offen, &nichts, ziel, "RUNNING", kopie),
            (deny, GRUND_AUSSERHALB.to_owned())
        );
        assert_eq!(
            fragen(
                &offen,
                &nichts,
                r"E:\Projekte\rechner\Makefile",
                "RUNNING",
                kopie
            ),
            (deny, GRUND_STARTWIRKUNG.to_owned())
        );

        let ja = schutz(Some(ApprovalStatus::Granted));
        assert_eq!(fragen(&offen, &ja, ziel, "RUNNING", None).0, Effect::Allow);
        for e in [&zu, &verboten] {
            assert_eq!(fragen(e, &ja, ziel, "RUNNING", None).0, deny);
        }
        let nein = schutz(Some(ApprovalStatus::Denied));
        assert_eq!(
            fragen(&offen, &nein, ziel, "RUNNING", None),
            (deny, GRUND_ABGELEHNT.to_owned())
        );

        // Sind die Bereiche des Auftrags nicht lesbar, ist auch Lesen gesperrt
        let mut a = Action::new(Principal::Agent("coder".into()), Read);
        a.path = Some(ziel.to_owned());
        let d = entscheiden(&offen, &Schutz::Laufwerk(None), &a, None, false);
        assert_eq!((d.effect, d.reason.as_str()), (deny, GRUND_FREMD));
        assert_eq!(
            entscheiden(&offen, &nichts, &a, None, false).effect,
            Effect::Allow
        );
    }

    /// Was dem Menschen nicht richtig gezeigt werden kann, wird nicht gefragt.
    #[test]
    fn nur_anzeigbares_wird_gefragt() {
        let z = z(windows(&rechner('E')), r"E:\Projekte\rechner");
        let lang = format!(r"E:\Ablage\{}\x.md", "a".repeat(MAX_WRITE_ACCESS_PATH));
        for pfad in ["E:\\Abl\u{202e}dm\\x.md", "E:\\Ablage\\x\u{200b}.md", &lang] {
            assert!(
                matches!(z.pruefen(pfad, None, Write), Urteil::Gesperrt(_)),
                "{pfad}"
            );
        }
        assert_eq!(
            z.pruefen(&lang, None, Write),
            Urteil::Gesperrt(GRUND_ANZEIGE)
        );
    }

    #[test]
    fn start_scheitert_ohne_klare_lage() {
        let fehler = |f: &dyn Fn(&mut Vorgaben)| {
            let mut v = rechner('E');
            f(&mut v);
            Bereiche::zusammenstellen(Windows, &v).expect_err("Fehler")
        };
        for (e, marke) in [
            (
                fehler(&|v| v.arbeitsordner = r"C:\Projekte".into()),
                "nicht auf dem Laufwerk des Proxy (E:\\)",
            ),
            (
                fehler(&|v| {
                    v.laufwerke.remove(1);
                }),
                "nicht auf einem lokalen Laufwerk",
            ),
            (
                fehler(&|v| v.programm = r"\\server\proxy\proxy-goose.exe".into()),
                "Dieser Pfad geht hier nicht",
            ),
            (
                fehler(&|v| v.arbeitsordner = r"E:\ProxySandbox\arbeit\p".into()),
                "(gehört dem Proxy)",
            ),
            // neben, in oder über einer Datei des Proxy
            (
                fehler(&|v| v.arbeitsordner = r"E:\Proxy\daten\projekte".into()),
                r"E:\Proxy\daten\store.db gehört dem Proxy",
            ),
            (
                fehler(&|v| v.proxy_dateien.push(r"E:\store.db".into())),
                r"E:\store.db gehört dem Proxy",
            ),
            (
                fehler(&|v| v.programm = r"E:\Projekte\proxy-goose.exe".into()),
                r"E:\Projekte\proxy-goose.exe gehört dem Proxy",
            ),
            (
                fehler(&|v| v.eigene.push(r"E:\Projekte".into())),
                "von Ihnen gesperrt",
            ),
            (
                fehler(&|v| v.arbeitsordner = r"E:\Windows\Temp\p".into()),
                "Windows, Programme oder Benutzerprofil",
            ),
            (
                fehler(&|v| v.arbeitsordner = r"E:\alt\AppData\p".into()),
                "Ordner für Zugangsdaten",
            ),
            (
                fehler(&|v| v.eigene.push("Steuer".into())),
                "Dieser Pfad geht hier nicht",
            ),
        ] {
            assert!(e.contains(marke), "{marke:?} fehlt in: {e}");
        }
        let b = windows(&rechner('E'));
        assert!(b.projekt_frei(Path::new(r"E:\Projekte\rechner")).is_ok());
        assert!(b.projekt_frei(Path::new(r"E:\Steuer\rechner")).is_err());
        assert!(b.projekt_frei(Path::new(r"E:\Projekte\.ssh\x")).is_err());
    }

    /// Unter Linux und macOS steht der Arbeitsordner an der Stelle des Laufwerks.
    #[test]
    fn ohne_laufwerke() {
        let v = Vorgaben {
            programm: "/opt/proxy/proxy-goose".into(),
            arbeitsordner: "/daten/projekte".into(),
            proxy_dateien: vec!["/daten/store.db".into()],
            ..Vorgaben::default()
        };
        let b = Bereiche::zusammenstellen(Posix, &v).expect("Bereiche");
        // `/daten` liegt nicht im eigenen Bereich, dort ändert der Proxy ohnehin nichts
        assert_eq!(b.nach_rueckfrage(), "/daten/projekte");
        let z = z(b, "/daten/projekte/rechner");
        for (pfad, lesen, schreiben) in [
            (
                "/daten/projekte/anderes/x.md",
                Urteil::Frei,
                fragt("/daten/projekte/anderes", true),
            ),
            (
                "/daten/projekte/x.md",
                Urteil::Frei,
                fragt("/daten/projekte/x.md", false),
            ),
            (
                "/etc/passwd",
                Urteil::Gesperrt(GRUND_FREMD),
                Urteil::Gesperrt(GRUND_NUR_LESEN),
            ),
            (
                "/daten/store.db",
                Urteil::Gesperrt(GRUND_BEREICH),
                Urteil::Gesperrt(GRUND_BEREICH),
            ),
        ] {
            assert_eq!(z.pruefen(pfad, None, Read), lesen, "{pfad}");
            assert_eq!(z.pruefen(pfad, None, Write), schreiben, "{pfad}");
        }
        assert!(z.aussen("/daten/projekte/anderes/x.md"));
        for pfad in ["/src/x.c", "/daten/projekte/rechner/src/x.c", "src/x.c"] {
            assert!(!z.aussen(pfad), "{pfad}");
        }
    }

    /// Was am Auftrag steht, ergibt wieder dieselben Bereiche; alles andere keine.
    #[test]
    fn ereignis_hin_und_zurueck() {
        let b = windows(&rechner('C'));
        let v = b.als_ereignis();
        assert_eq!(Bereiche::aus_ereignis(&v, Windows), Some(b));
        for feld in ["eigen", "lesen", "arbeitsordner", "gesperrt"] {
            let mut kaputt = v.clone();
            kaputt[feld] = Value::Null;
            assert_eq!(Bereiche::aus_ereignis(&kaputt, Windows), None, "{feld}");
        }
        let mut kaputt = v;
        kaputt["gesperrt"][0]["art"] = json!("frei");
        assert_eq!(Bereiche::aus_ereignis(&kaputt, Windows), None);
    }

    /// Die Listen stehen in der Schreibweise, mit der verglichen wird, und jeder Grund hat einen
    /// Namen im Bericht.
    #[test]
    fn listen_und_gruende() {
        for l in [
            ZUGANG_ORDNER,
            ZUGANG_DATEIEN,
            ZUGANG_ANFAENGE,
            ZUGANG_ENDUNGEN,
        ] {
            for e in l {
                let vergleich = schluessel(&format!("{e}x"));
                assert_eq!(vergleich.strip_suffix('x'), Some(*e));
            }
        }
        for g in [
            GRUND_ZUGANGSDATEN,
            GRUND_BEREICH,
            GRUND_NUR_LESEN,
            GRUND_FREMD,
            GRUND_ANZEIGE,
            GRUND_ABGELEHNT,
            GRUND_FRAGE_ORDNER,
            GRUND_FRAGE_DATEI,
        ] {
            let name = ablehnungsgrund(g);
            assert!(
                !name.contains("invariant") && !name.is_empty() && name != "nicht erlaubt",
                "{g}: {name}"
            );
        }
    }
}
