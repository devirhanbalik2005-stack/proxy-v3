//! Aufnahme der Spur: je Prozess eine Datei `spur-p<N>.jsonl`, jede Zeile sofort an das
//! Betriebssystem. Kein Aufruf kann die Aufgabe scheitern lassen: Schreibfehler und verworfene
//! Zeilen werden gezählt und stehen als Lücke im Bericht.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::eintrag::{
    feld, kennung, sha256_hex, Art, Kopf, Schluss, Status, Verweis, Wert, VERSION,
};
use crate::inhalte::{ordner_anlegen, Ablage, Geheimnisse};
use crate::zeit::utc_us;

/// Obergrenze einer Datei; weitere Zeilen werden gezählt und verworfen (R-6).
pub const GRENZE_BYTES: u64 = 256 * 1024 * 1024;

/// Meiste Dateien je Ordner.
const PROZESSE_MAX: u32 = 100_000;

/// Angaben für eine neue Datei.
#[derive(Debug, Clone)]
pub struct Einrichtung {
    pub ordner: PathBuf,
    pub trace: String,
    /// Hauptaufgabe.
    pub task: String,
    pub programm: String,
    pub version: String,
    pub befehl: String,
    /// Inhalte getrennt ablegen.
    pub inhalte: bool,
    pub geheim: Geheimnisse,
    pub grenze_bytes: u64,
}

/// Griff auf die Aufnahme; billig zu kopieren. [`Spur::aus`] nimmt nichts auf.
#[derive(Clone, Default)]
pub struct Spur(Option<Arc<Innen>>);

impl std::fmt::Debug for Spur {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            None => f.write_str("Spur(aus)"),
            Some(i) => write!(f, "Spur({})", i.kopf.prozess),
        }
    }
}

struct Innen {
    kopf: Kopf,
    datei: PathBuf,
    start: Instant,
    nr: AtomicU64,
    schreiber: Mutex<Schreiber>,
    ablage: Option<Ablage>,
    geheim: Geheimnisse,
    eigen_ns: AtomicU64,
    zu: AtomicBool,
}

struct Schreiber {
    datei: File,
    zeile: u64,
    bytes: u64,
    grenze: u64,
    verworfen: u64,
    schreibfehler: u64,
    /// Die letzte Zeile blieb unvollständig; die nächste beginnt mit einem Zeilenende.
    offen: bool,
}

impl Schreiber {
    fn zeile_schreiben(&mut self, mut text: String, immer: bool) {
        text.push('\n');
        if self.offen {
            text.insert(0, '\n');
        }
        let n = text.len() as u64;
        if !immer && self.bytes.saturating_add(n) > self.grenze {
            self.verworfen += 1;
            return;
        }
        match self.datei.write_all(text.as_bytes()) {
            Ok(()) => {
                self.bytes += n;
                self.offen = false;
            }
            Err(_) => {
                self.schreibfehler += 1;
                self.offen = true;
            }
        }
    }
}

/// Beschreibung eines Schritts; Texte nur als Kennung, Daten nur als [`Verweis`].
#[derive(Debug, Clone, Default)]
pub struct Schritt {
    modul: &'static str,
    funktion: &'static str,
    schritt: &'static str,
    eltern: Option<u64>,
    zweig: Option<u64>,
    task: Option<String>,
    sitzung: Option<String>,
    aufruf: Option<String>,
    ein: Vec<Verweis>,
    aus: Vec<Verweis>,
    werte: BTreeMap<String, Wert>,
    nv: Vec<String>,
}

impl Schritt {
    /// `modul` und `funktion` wie im Quelltext, `schritt` als feste Bezeichnung (`modell.aufruf`).
    pub fn neu(modul: &'static str, funktion: &'static str, schritt: &'static str) -> Self {
        Schritt {
            modul,
            funktion,
            schritt,
            ..Schritt::default()
        }
    }

    pub fn eltern(mut self, nr: Option<u64>) -> Self {
        self.eltern = nr;
        self
    }

    pub fn zweig(mut self, nr: Option<u64>) -> Self {
        self.zweig = nr;
        self
    }

    pub fn task(mut self, id: &str) -> Self {
        self.task = Some(kennung(id));
        self
    }

    pub fn sitzung(mut self, id: &str) -> Self {
        self.sitzung = Some(kennung(id));
        self
    }

    pub fn aufruf(mut self, id: &str) -> Self {
        self.aufruf = Some(kennung(id));
        self
    }

    pub fn ein(mut self, v: Verweis) -> Self {
        self.ein.push(v);
        self
    }

    pub fn aus(mut self, v: Verweis) -> Self {
        self.aus.push(v);
        self
    }

    /// Ein Wert aus [`crate::eintrag::FELDER`]; ein unbekannter Name wird nicht aufgenommen.
    pub fn wert(mut self, name: &'static str, wert: impl Into<Wert>) -> Self {
        debug_assert!(feld(name).is_some(), "Feld {name} fehlt im Katalog");
        if feld(name).is_some() {
            self.werte.insert(name.to_owned(), wert.into());
        }
        self
    }

    /// Wie [`Self::wert`]; `None` heißt nicht verfügbar und steht so im Eintrag.
    pub fn wert_oder_nv(self, name: &'static str, wert: Option<impl Into<Wert>>) -> Self {
        match wert {
            Some(w) => self.wert(name, w),
            None => self.nv(name),
        }
    }

    pub fn nv(mut self, name: &'static str) -> Self {
        debug_assert!(feld(name).is_some(), "Feld {name} fehlt im Katalog");
        self.nv.push(name.to_owned());
        self
    }

    /// Übernimmt Daten, Werte und `nv` eines anderen Schritts (Angaben beim Ende).
    fn ergaenzen(&mut self, mut mehr: Schritt) {
        self.ein.append(&mut mehr.ein);
        self.aus.append(&mut mehr.aus);
        self.werte.append(&mut mehr.werte);
        self.nv.append(&mut mehr.nv);
    }
}

impl Spur {
    /// Nimmt nichts auf (Normalfall ohne `--spur`).
    pub fn aus() -> Spur {
        Spur(None)
    }

    pub fn an(&self) -> bool {
        self.0.is_some()
    }

    /// Legt eine neue Datei an (nie eine vorhandene) und schreibt den Kopf. Der Ordner entsteht bei
    /// Bedarf; sein übergeordneter Ordner muss da sein.
    pub fn anlegen(e: Einrichtung) -> Result<Spur, String> {
        let fehler = |x: std::io::Error| format!("--spur {}: {x}", e.ordner.display());
        ordner_anlegen(&e.ordner).map_err(fehler)?;
        let ablage = if e.inhalte {
            Some(Ablage::anlegen(&e.ordner).map_err(fehler)?)
        } else {
            None
        };
        let mut n = 1;
        let (prozess, pfad, datei) = loop {
            let prozess = format!("p{n}");
            let pfad = e.ordner.join(dateiname(&prozess));
            match OpenOptions::new().write(true).create_new(true).open(&pfad) {
                Ok(d) => break (prozess, pfad, d),
                Err(x) if x.kind() == ErrorKind::AlreadyExists && n < PROZESSE_MAX => n += 1,
                Err(x) => return Err(fehler(x)),
            }
        };
        Ok(Spur::mit_datei(e, prozess, pfad, datei, ablage))
    }

    fn mit_datei(
        e: Einrichtung,
        prozess: String,
        pfad: PathBuf,
        datei: File,
        ablage: Option<Ablage>,
    ) -> Spur {
        let kopf = Kopf {
            v: VERSION,
            art: "kopf".into(),
            trace: e.trace,
            task: kennung(&e.task),
            prozess,
            pid: std::process::id(),
            programm: kennung(&e.programm),
            version: kennung(&e.version),
            befehl: kennung(&e.befehl),
            os: std::env::consts::OS.into(),
            utc_us: utc_us(),
            inhalte: ablage.is_some(),
        };
        let start = Instant::now();
        let mut schreiber = Schreiber {
            datei,
            zeile: 0,
            bytes: 0,
            grenze: e.grenze_bytes,
            verworfen: 0,
            schreibfehler: 0,
            offen: false,
        };
        schreiber.zeile_schreiben(serde_json::to_string(&kopf).unwrap_or_default(), true);
        Spur(Some(Arc::new(Innen {
            kopf,
            datei: pfad,
            start,
            nr: AtomicU64::new(1),
            schreiber: Mutex::new(schreiber),
            ablage,
            geheim: e.geheim,
            eigen_ns: AtomicU64::new(0),
            zu: AtomicBool::new(false),
        })))
    }

    /// Datei dieser Spur.
    pub fn datei(&self) -> Option<&Path> {
        self.0.as_ref().map(|i| i.datei.as_path())
    }

    /// Beginnt einen Abschnitt. Endet der Wert ohne [`Abschnitt::ende`], gilt er als abgebrochen.
    pub fn beginn(&self, schritt: Schritt) -> Abschnitt {
        let Some(i) = &self.0 else {
            return Abschnitt { offen: None };
        };
        let nr = i.nr.fetch_add(1, Ordering::Relaxed);
        let beginn = Instant::now();
        i.schreiben(nr, Art::Beginn, None, &schritt, Status::Begonnen);
        // Angaben vom Beginn stehen schon in der Datei; das Ende trägt nur neue
        let kern = Schritt {
            ein: Vec::new(),
            aus: Vec::new(),
            werte: BTreeMap::new(),
            nv: Vec::new(),
            ..schritt
        };
        Abschnitt {
            offen: Some(Offen {
                innen: Arc::clone(i),
                nr,
                beginn,
                schritt: kern,
            }),
        }
    }

    /// Ein einzelnes Ereignis; gibt seine Nummer zurück.
    pub fn punkt(&self, schritt: Schritt, status: Status) -> Option<u64> {
        let i = self.0.as_ref()?;
        let nr = i.nr.fetch_add(1, Ordering::Relaxed);
        i.schreiben(nr, Art::Punkt, None, &schritt, status);
        Some(nr)
    }

    /// Ein kurzer Abschnitt in einer Zeile: seit `beginn` bis jetzt.
    pub fn fertig(&self, schritt: Schritt, status: Status, beginn: Instant) -> Option<u64> {
        let nr = self.nummer()?;
        self.fertig_als(nr, schritt, status, beginn);
        Some(nr)
    }

    /// Nimmt eine Nummer für einen Abschnitt, der erst mit [`Self::fertig_als`] geschrieben wird
    /// (untergeordnete Einträge nennen sie schon).
    pub fn nummer(&self) -> Option<u64> {
        self.0
            .as_ref()
            .map(|i| i.nr.fetch_add(1, Ordering::Relaxed))
    }

    pub fn fertig_als(&self, nr: u64, schritt: Schritt, status: Status, beginn: Instant) {
        if let Some(i) = &self.0 {
            i.schreiben(nr, Art::Punkt, Some(beginn.elapsed()), &schritt, status);
        }
    }

    /// Verweis auf Daten: Hash und Länge, dazu die Ablage, wenn Inhalte gewünscht sind.
    pub fn verweis(&self, art: &str, id: Option<&str>, inhalt: &str) -> Verweis {
        let beginn = Instant::now();
        let sha256 = sha256_hex(inhalt.as_bytes());
        let abgelegt = self.0.as_ref().and_then(|i| {
            i.ablage
                .as_ref()
                .map(|a| !i.geheim.enthalten(inhalt) && a.ablegen(&sha256, inhalt).is_ok())
        });
        let v = Verweis {
            art: kennung(art),
            id: id.map(kennung),
            sha256,
            zeichen: inhalt.chars().count() as u64,
            abgelegt,
        };
        self.eigenzeit(beginn.elapsed());
        v
    }

    /// Zählt Zeit, die der Aufrufer für die Aufnahme gebraucht hat, zum Eigenverbrauch.
    pub fn eigenzeit(&self, d: Duration) {
        if let Some(i) = &self.0 {
            i.eigen_ns.fetch_add(
                u64::try_from(d.as_nanos()).unwrap_or(u64::MAX),
                Ordering::Relaxed,
            );
        }
    }

    /// Schreibt den Schluss (einmal). Danach nimmt die Spur nichts mehr auf.
    pub fn schliessen(&self, status: Status) {
        let Some(i) = &self.0 else { return };
        if i.zu.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut s = i.schreiber.lock().unwrap_or_else(PoisonError::into_inner);
        s.zeile += 1;
        let schluss = Schluss {
            v: VERSION,
            art: "schluss".into(),
            trace: i.kopf.trace.clone(),
            prozess: i.kopf.prozess.clone(),
            status,
            zeile: s.zeile,
            t_us: mikros(i.start.elapsed()),
            utc_us: utc_us(),
            bytes: s.bytes,
            verworfen: s.verworfen,
            schreibfehler: s.schreibfehler,
            eigen_us: i.eigen_ns.load(Ordering::Relaxed) / 1_000,
        };
        s.zeile_schreiben(serde_json::to_string(&schluss).unwrap_or_default(), true);
    }
}

impl Innen {
    fn schreiben(
        &self,
        nr: u64,
        art: Art,
        dauer: Option<Duration>,
        schritt: &Schritt,
        status: Status,
    ) {
        let anfang = Instant::now();
        if self.zu.load(Ordering::SeqCst) {
            return;
        }
        let mut s = self
            .schreiber
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        s.zeile += 1;
        let e = Zeile {
            v: VERSION,
            trace: &self.kopf.trace,
            prozess: &self.kopf.prozess,
            nr,
            zeile: s.zeile,
            eltern: schritt.eltern,
            zweig: schritt.zweig,
            art,
            // unter der Sperre: Die Zeilen der Datei sind zeitlich geordnet
            t_us: mikros(self.start.elapsed()),
            dauer_us: dauer.map(mikros),
            modul: schritt.modul,
            funktion: schritt.funktion,
            schritt: schritt.schritt,
            task: schritt.task.as_deref(),
            sitzung: schritt.sitzung.as_deref(),
            aufruf: schritt.aufruf.as_deref(),
            status,
            ein: &schritt.ein,
            aus: &schritt.aus,
            werte: &schritt.werte,
            nv: &schritt.nv,
        };
        // Auch eine Kennung könnte Zugangsdaten sein: Sie werden aus der fertigen Zeile entfernt
        let text = self
            .geheim
            .entfernen(serde_json::to_string(&e).unwrap_or_default());
        s.zeile_schreiben(text, false);
        drop(s);
        self.eigen_ns.fetch_add(
            u64::try_from(anfang.elapsed().as_nanos()).unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );
    }
}

/// [`crate::Eintrag`] ohne Kopien (gleiche Felder in gleicher Reihenfolge).
#[derive(Serialize)]
struct Zeile<'a> {
    v: u32,
    trace: &'a str,
    prozess: &'a str,
    nr: u64,
    zeile: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    eltern: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    zweig: Option<u64>,
    art: Art,
    t_us: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    dauer_us: Option<u64>,
    modul: &'a str,
    funktion: &'a str,
    schritt: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    task: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sitzung: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    aufruf: Option<&'a str>,
    status: Status,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    ein: &'a [Verweis],
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    aus: &'a [Verweis],
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    werte: &'a BTreeMap<String, Wert>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    nv: &'a [String],
}

fn mikros(d: Duration) -> u64 {
    u64::try_from(d.as_micros()).unwrap_or(u64::MAX)
}

/// Dateiname eines Prozesses.
pub(crate) fn dateiname(prozess: &str) -> String {
    format!("spur-{prozess}.jsonl")
}

struct Offen {
    innen: Arc<Innen>,
    nr: u64,
    beginn: Instant,
    schritt: Schritt,
}

/// Ein laufender Abschnitt.
#[must_use = "ohne ende() gilt der Abschnitt als abgebrochen"]
pub struct Abschnitt {
    offen: Option<Offen>,
}

impl Abschnitt {
    /// Nummer für untergeordnete Einträge.
    pub fn nr(&self) -> Option<u64> {
        self.offen.as_ref().map(|o| o.nr)
    }

    /// Beendet den Abschnitt; `mehr` bringt Daten und Werte des Endes mit.
    pub fn ende(mut self, status: Status, mehr: Schritt) {
        if let Some(mut o) = self.offen.take() {
            o.schritt.ergaenzen(mehr);
            o.innen.schreiben(
                o.nr,
                Art::Ende,
                Some(o.beginn.elapsed()),
                &o.schritt,
                status,
            );
        }
    }

    /// Beendet den Abschnitt nach dem Ausgang von `r`; der Fehlertext wird nicht übernommen.
    pub fn nach<T, E>(self, r: &Result<T, E>) {
        let status = if r.is_ok() {
            Status::Ok
        } else {
            Status::Fehler
        };
        self.ende(status, Schritt::default());
    }
}

impl Drop for Abschnitt {
    fn drop(&mut self) {
        if let Some(o) = self.offen.take() {
            o.innen.schreiben(
                o.nr,
                Art::Ende,
                Some(o.beginn.elapsed()),
                &o.schritt,
                Status::Abgebrochen,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eintrag::Eintrag;

    fn einrichtung(ordner: &Path) -> Einrichtung {
        Einrichtung {
            ordner: ordner.to_owned(),
            trace: "0".repeat(32),
            task: "t1".into(),
            programm: "test".into(),
            version: "0".into(),
            befehl: "zug".into(),
            inhalte: false,
            geheim: Geheimnisse::default(),
            grenze_bytes: GRENZE_BYTES,
        }
    }

    fn eintraege(s: &Spur) -> Vec<Eintrag> {
        std::fs::read_to_string(s.datei().expect("datei"))
            .expect("lesen")
            .lines()
            .filter_map(|z| serde_json::from_str(z).ok())
            .collect()
    }

    #[test]
    fn aus_nimmt_nichts_auf() {
        let s = Spur::aus();
        assert!(!s.an());
        let a = s.beginn(Schritt::neu("m", "f", "s"));
        assert_eq!(a.nr(), None);
        a.ende(Status::Ok, Schritt::default());
        assert_eq!(s.punkt(Schritt::neu("m", "f", "s"), Status::Ok), None);
        let v = s.verweis("nachricht", None, "abc");
        assert_eq!((v.zeichen, v.abgelegt), (3, None));
        s.schliessen(Status::Ok);
    }

    #[test]
    fn abschnitte_mit_eltern_und_monotoner_zeit() {
        let d = tempfile::tempdir().expect("tempdir");
        let s = Spur::anlegen(einrichtung(&d.path().join("neu"))).expect("spur");
        let a = s.beginn(Schritt::neu("zug", "goose_zug", "zug").task("t1"));
        let b = s.beginn(Schritt::neu("modell", "stream", "modell.aufruf").eltern(a.nr()));
        std::thread::sleep(Duration::from_millis(3));
        b.ende(
            Status::Ok,
            Schritt::default()
                .wert("eingabe_tokens", 5_u64)
                .wert_oder_nv("cache_tokens", None::<i64>),
        );
        drop(a);
        s.schliessen(Status::Ok);
        s.schliessen(Status::Fehler);
        s.punkt(Schritt::neu("m", "f", "zu_spaet"), Status::Ok);
        let e = eintraege(&s);
        assert_eq!(e.len(), 4);
        assert_eq!((e[1].nr, e[1].eltern), (2, Some(1)));
        assert_eq!((e[2].nr, e[2].art), (2, Art::Ende));
        assert!(e[2].dauer_us.expect("dauer") >= 3_000);
        assert_eq!(e[2].werte["eingabe_tokens"], Wert::Zahl(5));
        assert_eq!(e[2].nv, ["cache_tokens"]);
        assert_eq!((e[3].nr, e[3].status), (1, Status::Abgebrochen));
        assert_eq!(e[3].task.as_deref(), Some("t1"));
        assert!(e.windows(2).all(|p| p[0].t_us <= p[1].t_us));
        let zeilen: Vec<u64> = e.iter().map(|x| x.zeile).collect();
        assert_eq!(zeilen, [1, 2, 3, 4]);
        let text = std::fs::read_to_string(s.datei().expect("datei")).expect("lesen");
        assert_eq!(text.matches("\"art\":\"schluss\"").count(), 1);
    }

    #[test]
    fn jeder_prozess_eine_eigene_datei() {
        let d = tempfile::tempdir().expect("tempdir");
        let a = Spur::anlegen(einrichtung(d.path())).expect("a");
        let b = Spur::anlegen(einrichtung(d.path())).expect("b");
        assert!(a.datei().expect("a").ends_with("spur-p1.jsonl"));
        assert!(b.datei().expect("b").ends_with("spur-p2.jsonl"));
    }

    #[test]
    fn parallel_geordnet_und_vollstaendig() {
        let d = tempfile::tempdir().expect("tempdir");
        let s = Spur::anlegen(einrichtung(d.path())).expect("spur");
        std::thread::scope(|f| {
            for _ in 0..8 {
                f.spawn(|| {
                    for _ in 0..200 {
                        let a = s.beginn(Schritt::neu("m", "f", "s"));
                        a.ende(Status::Ok, Schritt::default());
                    }
                });
            }
        });
        let e = eintraege(&s);
        assert_eq!(e.len(), 3_200);
        assert!(e.windows(2).all(|p| p[0].t_us <= p[1].t_us));
        assert!(e.iter().zip(1..).all(|(x, n)| x.zeile == n));
    }

    #[test]
    fn grenze_zaehlt_verworfene_zeilen() {
        let d = tempfile::tempdir().expect("tempdir");
        let s = Spur::anlegen(Einrichtung {
            grenze_bytes: 1_000,
            ..einrichtung(d.path())
        })
        .expect("spur");
        for _ in 0..50 {
            s.punkt(Schritt::neu("m", "f", "s"), Status::Ok);
        }
        s.schliessen(Status::Ok);
        let text = std::fs::read_to_string(s.datei().expect("datei")).expect("lesen");
        let schluss: Schluss =
            serde_json::from_str(text.lines().last().expect("zeile")).expect("schluss");
        let n = eintraege(&s).len() as u64;
        assert!(n > 0 && schluss.verworfen == 50 - n, "{schluss:?} {n}");
        assert_eq!(schluss.zeile, 51);
        assert!(text.len() < 1_500);
    }

    /// AK-8: Ist der Datenträger voll, läuft alles weiter und der Fehler wird gezählt.
    #[cfg(target_os = "linux")]
    #[test]
    fn voller_datentraeger_stoert_nicht() {
        let voll = OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .expect("/dev/full");
        let d = tempfile::tempdir().expect("tempdir");
        let s = Spur::mit_datei(
            einrichtung(d.path()),
            "p1".into(),
            "/dev/full".into(),
            voll,
            None,
        );
        let a = s.beginn(Schritt::neu("m", "f", "s"));
        a.ende(Status::Ok, Schritt::default());
        s.schliessen(Status::Ok);
        let innen = s.0.as_ref().expect("an");
        let w = innen.schreiber.lock().expect("sperre");
        assert_eq!((w.schreibfehler, w.bytes), (4, 0));
    }

    #[test]
    fn keine_texte_und_keine_zugangsdaten() {
        let d = tempfile::tempdir().expect("tempdir");
        let s = Spur::anlegen(Einrichtung {
            inhalte: true,
            geheim: Geheimnisse::neu(["sk-geheim-0815".to_owned()]),
            ..einrichtung(d.path())
        })
        .expect("spur");
        let offen = s.verweis("nachricht", Some("msg_1"), "Bitte baue das Pruefwort7 ein");
        let gesperrt = s.verweis("nachricht", None, "Schlüssel sk-geheim-0815 bitte nutzen");
        assert_eq!(
            (offen.abgelegt, gesperrt.abgelegt),
            (Some(true), Some(false))
        );
        s.punkt(
            Schritt::neu("m", "f", "s")
                .task("Titel mit Pruefwort7")
                .aufruf("sk-geheim-0815")
                .wert("werkzeug", "Pruefwort7 als Werkzeug")
                .ein(offen.clone())
                .ein(gesperrt.clone()),
            Status::Ok,
        );
        let text = std::fs::read_to_string(s.datei().expect("datei")).expect("lesen");
        assert!(!text.contains("Pruefwort7") && !text.contains("geheim-0815"));
        assert!(text.contains("[entfernt]") && text.contains(&offen.sha256));
        assert_eq!(
            crate::inhalte::lesen(d.path(), &offen.sha256).as_deref(),
            Some("Bitte baue das Pruefwort7 ein")
        );
        assert_eq!(crate::inhalte::lesen(d.path(), &gesperrt.sha256), None);
    }

    #[test]
    fn eigenzeit_wird_gemessen() {
        let d = tempfile::tempdir().expect("tempdir");
        let s = Spur::anlegen(einrichtung(d.path())).expect("spur");
        s.eigenzeit(Duration::from_millis(5));
        s.schliessen(Status::Ok);
        let text = std::fs::read_to_string(s.datei().expect("datei")).expect("lesen");
        let schluss: Schluss =
            serde_json::from_str(text.lines().last().expect("zeile")).expect("schluss");
        assert!(schluss.eigen_us >= 5_000);
        assert!(schluss.utc_us > 0);
    }
}
