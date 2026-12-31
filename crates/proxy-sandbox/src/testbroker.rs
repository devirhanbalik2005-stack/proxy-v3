//! Modell des Brokers fuer Tests des Harness ohne Windows (`cfg(test)` und Feature `testbroker`).
//!
//! Das Feature `testbroker` gibt es nur fuer die Tests anderer Crates (Goose-Bridge, AP 4.E V-4):
//! es darf nur unter `[dev-dependencies]` eingeschaltet werden, nie unter `[dependencies]`
//! (geprueft in `tests/architektur.rs`).
//!
//! Bildet die psb/3-Regeln von `psb_broker.c` nach (Modi, Anker-Pruefung, Befund, gebundene
//! Freigaben, Journalzeilen mit Hash-Kette). Es ist **kein** Nachweis fuer den echten Broker; den
//! liefern `test_psb` (C) und die Windows-E2E-Tests. Ein Absturz wird simuliert, indem ein neuer
//! `TestBroker` aus den Zeilen des alten entsteht.

use std::collections::BTreeMap;
use std::time::Duration;

use proxy_tasks::{Principal, TaskManager};
use serde_json::{json, Map, Value};

use crate::abgleich::{freigabe_anfordern, journal_anlegen, verbinden, FreigabeArt, Lage};
use crate::client::{Ausgabe, SandboxFehler};
use crate::garantien::{self, Garantien};
use crate::gcc::stamm;
use crate::harness::SandboxDienst;
use crate::journal::{zeile_lesen, Zeile};
use crate::protokoll::{
    Abbruch, Anker, Befund, Bindung, BrokerFehler, Ende, Ergebnis, FehlerCode, HelloErgebnis,
    Hex32, JobId, JournalPos, Modus, ModusErgebnis, OffenerZustand, Profil, Programmname,
    RecoverErgebnis, RustUmgebung, Sha256Hex, ShellAuftrag, ShellGrenzen, ShellZustand,
    StartAuftrag, Warten, Zustand, ZustandErgebnis, PROGRAMM_SHELL,
};

pub const TOKEN: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
pub const KONFIG: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
/// Broker- und Protokollversion, die das Modell in `hello` meldet.
pub const BROKER: &str = "0.7.0";
pub const PROTO: u32 = 3;
/// Version, ab der der Broker die Rust-Kette kennt (T-1b).
pub const BROKER_RUST: &str = "0.7.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum M {
    OhneJournal,
    Abgleich,
    Integritaet,
    Betrieb,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Slot {
    Frei,
    Laeuft(JobId),
    Beendet(JobId),
    Recovery(JobId, bool),
}

/// Modell eines Programms in einer Kette: bekommt Auftrag und Dateien der Kette, liefert Exit-Code und
/// Ausgabe (und darf Dateien anlegen).
pub type Simulator =
    Box<dyn FnMut(&StartAuftrag, &mut BTreeMap<String, Vec<u8>>) -> (u32, Vec<u8>) + Send>;

/// AP 4.E-b: Modell eines Programms außerhalb einer Kette (etwa des Prüflings): bekommt den
/// Auftrag, liefert Exit-Code und Ausgabe.
pub type Einzellauf = Box<dyn FnMut(&StartAuftrag) -> (u32, Vec<u8>) + Send>;

/// T-1b: Modell von `rustc` in einer Rust-Kette, dazu mit den Umgebungswerten des Auftrags.
pub type RustSimulator = Box<
    dyn FnMut(
            &StartAuftrag,
            Option<&RustUmgebung>,
            &mut BTreeMap<String, Vec<u8>>,
        ) -> (u32, Vec<u8>)
        + Send,
>;

/// ADR-049: Modell der Shell: bekommt den Auftrag, liefert Exit-Code und Ausgabe (und darf in der Arbeitskopie
/// arbeiten, die es kennt).
pub type ShellModell = Box<dyn FnMut(&ShellAuftrag) -> (u32, Vec<u8>) + Send>;

/// Kette im Modell (AP 4).
pub struct ModellKette {
    /// T-1b: Rust-Kette.
    pub rust: bool,
    pub id: JobId,
    pub schritte: bool,
    pub verwaist: bool,
    pub dateien: BTreeMap<String, Vec<u8>>,
}

pub struct TestBroker {
    pub zeilen: Vec<String>,
    hashes: Vec<Sha256Hex>,
    pub archiv: Vec<Vec<String>>,
    broker_id: Option<Hex32>,
    modus: M,
    grund: String,
    anker: Option<Anker>,
    slot: Slot,
    abbruch: bool,
    nonces: Vec<String>,
    jobs: Vec<String>,
    pos: Option<JournalPos>,
    /// So viele `wait` bis zum Ende eines Auftrags.
    pub waits_bis_ende: u32,
    waits: u32,
    /// Start scheitert mit E_START (Zeilen start, ende startfehler, release).
    pub start_scheitert: bool,
    /// Ab hier antwortet der Broker nicht mehr (Verbindungsverlust nach dem Schreiben).
    pub verloren_nach: Option<&'static str>,
    /// AP 4: Allowlist, Kette, Programm-Modell, Verlust beim n-ten Start (1 = erster).
    pub programme: Vec<String>,
    pub kette: Option<ModellKette>,
    pub ketten: Vec<String>,
    pub simulator: Option<Simulator>,
    /// T-1b: Modell von `rustc`; ohne Modell scheitert ein Start in der Rust-Kette.
    pub rust_simulator: Option<RustSimulator>,
    /// Version aus `hello`.
    pub version: String,
    /// AP 4.E-b: Modell für Läufe ohne Kette; ohne Modell Exit 0 und `Hallo`.
    pub einzellauf: Option<Einzellauf>,
    /// AP 4.E-b: Ende, das der Broker bei Läufen ohne Kette statt `normal` meldet (der Exit-Code
    /// bleibt der des Programms).
    pub ende_statt_normal: Option<Ende>,
    ende_lauf: Option<Ende>,
    /// ADR-049: Modell der Shell; ohne Modell meldet `hello` keine.
    pub shell: Option<ShellModell>,
    /// Alle Auftraege im Profil `shell`.
    pub shell_auftraege: Vec<ShellAuftrag>,
    /// Ende, das der Broker bei Kommandos statt `normal` meldet.
    pub shell_ende: Option<Ende>,
    pub starts: usize,
    pub verloren_bei_start: Option<usize>,
    pub geschlossen: usize,
    /// P-3: Die Ausgabe dieses Programms meldet der Broker als gekuerzt.
    pub gekuerzt_bei: Option<String>,
    gekuerzt: bool,
    exit_code: u32,
    ausgabe_daten: Vec<u8>,
    /// B-2: Garantien, die das Modell meldet; `None` = Tabelle des Windows-Backends fuer die
    /// Version aus `hello`.
    pub garantien: Option<Garantien>,
}

fn fehl(code: FehlerCode, detail: &str) -> SandboxFehler {
    SandboxFehler::Broker(BrokerFehler {
        code,
        detail: detail.into(),
        win32: 0,
    })
}

fn modus_text(m: M, slot: &Slot) -> &'static str {
    match m {
        M::OhneJournal => "ohne_journal",
        M::Abgleich => "abgleich",
        M::Integritaet => "integritaet",
        M::Betrieb if matches!(slot, Slot::Recovery(..)) => "recovery",
        M::Betrieb => "bereit",
    }
}

impl TestBroker {
    /// Start mit Journal (`Some`, auch leer) oder ohne (`None`).
    pub fn neu(journal: Option<Vec<String>>) -> Self {
        let mut b = Self {
            zeilen: Vec::new(),
            hashes: Vec::new(),
            archiv: Vec::new(),
            broker_id: None,
            modus: M::OhneJournal,
            grund: "-".into(),
            anker: None,
            slot: Slot::Frei,
            abbruch: false,
            nonces: Vec::new(),
            jobs: Vec::new(),
            pos: None,
            waits_bis_ende: 1,
            waits: 0,
            start_scheitert: false,
            verloren_nach: None,
            programme: vec!["hallo".into()],
            kette: None,
            ketten: Vec::new(),
            simulator: None,
            rust_simulator: None,
            version: BROKER.into(),
            einzellauf: None,
            ende_statt_normal: None,
            ende_lauf: None,
            shell: None,
            shell_auftraege: Vec::new(),
            shell_ende: None,
            gekuerzt_bei: None,
            gekuerzt: false,
            starts: 0,
            verloren_bei_start: None,
            geschlossen: 0,
            exit_code: 0,
            ausgabe_daten: b"Hallo".to_vec(),
            garantien: None,
        };
        let Some(zeilen) = journal else {
            return b;
        };
        if zeilen.is_empty() {
            b.modus = M::Integritaet;
            b.grund = "journal_leer".into();
            return b;
        }
        let v2 = zeilen[0].contains("\"art\":\"genesis\"");
        let mut vor = Sha256Hex::null();
        for (i, t) in zeilen.iter().enumerate() {
            let h = Sha256Hex::von_bytes(t.as_bytes());
            if v2 {
                let z = zeile_lesen(t, i as u64 + 1, &vor).expect("Testjournal gueltig");
                match z.zeile {
                    Zeile::Genesis {
                        broker_id, nonce, ..
                    } => {
                        b.broker_id = Some(broker_id);
                        b.nonces.push(nonce.to_string());
                    }
                    Zeile::Start { job_id, .. } => {
                        b.jobs.push(job_id.to_string());
                        b.slot = Slot::Recovery(job_id, false);
                    }
                    Zeile::Ende { job_id, .. } => b.slot = Slot::Recovery(job_id, true),
                    Zeile::Release { .. } => b.slot = Slot::Frei,
                    Zeile::Recover { nonce, .. } => {
                        b.nonces.push(nonce.to_string());
                        b.slot = Slot::Frei;
                    }
                    Zeile::IntegritaetAufgehoben { nonce, .. } => b.nonces.push(nonce.to_string()),
                    Zeile::Oeffnen { .. } => {}
                }
            }
            vor = h.clone();
            b.hashes.push(h);
            b.zeilen.push(t.clone());
        }
        if v2 {
            b.modus = M::Abgleich;
        } else {
            b.modus = M::Integritaet;
            b.grund = "journal_v1".into();
        }
        b
    }

    fn jpos(&self) -> JournalPos {
        match self.hashes.last() {
            Some(h) => JournalPos {
                n: self.hashes.len() as u64,
                sha256: h.clone(),
            },
            None => JournalPos::leer(),
        }
    }

    fn antwort<T>(&mut self, r: Result<T, SandboxFehler>) -> Result<T, SandboxFehler> {
        self.pos = Some(self.jpos());
        r
    }

    fn schreiben(&mut self, art: &str, felder: &[(&str, Value)]) {
        let p = self.jpos();
        let t = zeile(p.n + 1, &p.sha256, art, felder);
        self.hashes.push(Sha256Hex::von_bytes(t.as_bytes()));
        self.zeilen.push(t);
    }

    fn verlust(&self, op: &str) -> Result<(), SandboxFehler> {
        if self.verloren_nach == Some(op) {
            return Err(SandboxFehler::BrokerVerloren("Testbroker: Pipe zu".into()));
        }
        Ok(())
    }

    pub fn befund(&self) -> Befund {
        let p = self.jpos();
        let (abid, an, ash) = match &self.anker {
            Some(a) => (a.broker_id.to_string(), a.n, a.sha256.to_string()),
            None => ("-".into(), 0, "-".into()),
        };
        Befund {
            zustand: modus_text(self.modus, &self.slot).into(),
            grund: if self.modus == M::Integritaet {
                self.grund.clone()
            } else {
                "-".into()
            },
            konfig_sha256: Sha256Hex::neu(KONFIG).expect("sha"),
            ort: "vol:000000000000002a:id:000000000000000000000000000000ff".into(),
            broker_id: self
                .broker_id
                .as_ref()
                .map_or("-".into(), |b| b.to_string()),
            journal_n: p.n,
            journal_sha256: p.sha256,
            anker_broker_id: abid,
            anker_n: an,
            anker_sha256: ash,
            offener_job: match &self.slot {
                Slot::Recovery(j, _) => j.to_string(),
                _ => "-".into(),
            },
        }
    }

    fn modus_ergebnis(&self) -> ModusErgebnis {
        let befund = self.befund();
        let (oj, oz) = match (&self.slot, self.modus) {
            (Slot::Recovery(j, b), M::Betrieb) => (
                Some(j.clone()),
                Some(if *b {
                    OffenerZustand::Beendet
                } else {
                    OffenerZustand::Gestartet
                }),
            ),
            _ => (None, None),
        };
        ModusErgebnis {
            modus: Modus::aus_text(&befund.zustand).expect("modus"),
            broker_id: befund.broker_id.clone(),
            offener_job: oj,
            offener_zustand: oz,
            befund_sha256: befund.sha256(),
            befund,
        }
    }

    fn modus_fehler(&self) -> SandboxFehler {
        match self.modus {
            M::Integritaet => fehl(FehlerCode::Integritaet, "Integritaetsmodus"),
            M::OhneJournal | M::Abgleich => fehl(FehlerCode::Modus, "Modus"),
            M::Betrieb => fehl(FehlerCode::State, "Zustand"),
        }
    }

    fn bindung(&self, b: &Bindung) -> Result<(), SandboxFehler> {
        if self.befund().sha256() != b.befund_sha256 {
            return Err(fehl(FehlerCode::Freigabe, "befund_sha256 passt nicht"));
        }
        if self.nonces.contains(&b.nonce.to_string()) {
            return Err(fehl(FehlerCode::Freigabe, "nonce bereits verwendet"));
        }
        Ok(())
    }

    fn integritaet(&mut self, grund: &str) {
        self.modus = M::Integritaet;
        self.grund = grund.into();
    }

    fn zustand(&self, job: &JobId) -> ZustandErgebnis {
        let (z, e) = match &self.slot {
            Slot::Laeuft(_) if self.abbruch => (Zustand::BrichtAb, None),
            Slot::Laeuft(_) => (Zustand::Laeuft, None),
            Slot::Beendet(_) => (Zustand::Beendet, Some(self.ergebnis())),
            _ => (Zustand::Freigegeben, None),
        };
        ZustandErgebnis {
            job_id: job.clone(),
            zustand: z,
            ergebnis: e,
        }
    }

    fn ergebnis(&self) -> Ergebnis {
        Ergebnis {
            ende: if self.abbruch {
                Ende::Abbruch
            } else {
                self.ende_lauf.unwrap_or(Ende::Normal)
            },
            abbruch: if self.abbruch {
                Abbruch::Auftrag
            } else {
                Abbruch::Keiner
            },
            exit_code: if self.abbruch {
                0xDEAD_0003
            } else {
                self.exit_code
            },
            wall_ms: 1,
            user_ms: 0,
            kernel_ms: 0,
            prozesse_gesamt: 1,
            cpu_grenze: false,
            prozess_grenze: false,
            speicher_grenze: false,
            abnormale_enden: 0,
            restprozesse_beendet: false,
            alle_beendet: true,
            wartefehler: 0,
            ausgabe_erzeugt: self.ausgabe_daten.len() as u64,
            ausgabe_gespeichert: self.ausgabe_daten.len() as u32,
            ausgabe_gekuerzt: self.gekuerzt,
            ausgabe_sha256: Sha256Hex::von_bytes(&self.ausgabe_daten),
        }
    }

    /// Kettenoperation pruefen: Betrieb, Slot frei, offene Kette mit dieser Kennung, nicht verwaist.
    fn kette_pruefen(&self, kette: &JobId) -> Result<(), SandboxFehler> {
        self.betrieb()?;
        let Some(k) = &self.kette else {
            return Err(fehl(FehlerCode::State, "keine Kette offen"));
        };
        if &k.id != kette || k.verwaist {
            return Err(fehl(FehlerCode::State, "andere oder verworfene Kette"));
        }
        if self.slot != Slot::Frei {
            return Err(fehl(FehlerCode::Busy, "Slot belegt"));
        }
        Ok(())
    }

    fn verwaiste_verwerfen(&mut self) {
        if self.kette.as_ref().is_some_and(|k| k.verwaist) {
            self.kette = None;
            self.geschlossen += 1;
        }
    }

    fn slot_job(&self, job: &JobId) -> Result<(), SandboxFehler> {
        match &self.slot {
            Slot::Laeuft(j) | Slot::Beendet(j) if j == job => Ok(()),
            _ => Err(fehl(FehlerCode::UnknownJob, "anderer Auftrag")),
        }
    }

    fn betrieb(&self) -> Result<(), SandboxFehler> {
        if self.modus != M::Betrieb {
            return Err(self.modus_fehler());
        }
        if matches!(self.slot, Slot::Recovery(..)) {
            return Err(fehl(FehlerCode::Recovery, "recovery"));
        }
        Ok(())
    }

    /// Startet einen Auftrag wie der Broker; `umgebung` nur in der Rust-Kette (ADR-046).
    fn starten(
        &mut self,
        a: &StartAuftrag,
        umgebung: Option<&RustUmgebung>,
    ) -> Result<ZustandErgebnis, SandboxFehler> {
        if let Err(e) = self.betrieb() {
            return self.antwort(Err(e));
        }
        if self.slot != Slot::Frei {
            return self.antwort(Err(fehl(FehlerCode::Busy, "Slot belegt")));
        }
        if self.jobs.contains(&a.job_id.to_string()) {
            return self.antwort(Err(fehl(FehlerCode::Duplicate, "job_id")));
        }
        self.verwaiste_verwerfen();
        let passt = match (&a.kette_id, &self.kette) {
            (None, None) => true,
            (Some(id), Some(k)) => *id == k.id,
            _ => false,
        };
        if !passt {
            return self.antwort(Err(fehl(FehlerCode::State, "Kette passt nicht")));
        }
        if !self.programme.iter().any(|p| p == a.programm.as_str()) {
            return self.antwort(Err(fehl(FehlerCode::Path, "Allowlist")));
        }
        let in_rust = self.kette.as_ref().is_some_and(|k| k.rust);
        if in_rust != (a.programm.as_str() == "rustc") {
            return self.antwort(Err(fehl(FehlerCode::Path, "rustc nur in der Rust-Kette")));
        }
        if umgebung.is_some() && !in_rust {
            return self.antwort(Err(fehl(
                FehlerCode::State,
                "umgebung nur in der Rust-Kette",
            )));
        }
        // Wie der Broker vor jedem Schritt: nur Quellen und Metadaten liegen im Ordner
        let fremd = self.kette.as_ref().is_some_and(|k| {
            k.rust
                && k.dateien
                    .keys()
                    .any(|n| !n.ends_with(".rs") && !n.ends_with(".rmeta"))
        });
        if fremd {
            return self.antwort(Err(fehl(FehlerCode::Setup, "Datei im Kettenordner")));
        }
        self.schreiben(
            "start",
            &[
                ("job_id", a.job_id.as_str().into()),
                ("approval_id", a.approval_id.as_str().into()),
                ("programm", a.programm.as_str().into()),
                (
                    "warten",
                    match a.warten {
                        Warten::Job => "job",
                        Warten::Hauptprozess => "hauptprozess",
                    }
                    .into(),
                ),
            ],
        );
        self.jobs.push(a.job_id.to_string());
        if self.start_scheitert {
            self.schreiben(
                "ende",
                &[
                    ("job_id", a.job_id.as_str().into()),
                    ("ende", "startfehler".into()),
                    ("abbruch", "keiner".into()),
                    ("exit_code", 0.into()),
                    ("ausgabe_sha256", Sha256Hex::von_bytes(b"").as_str().into()),
                ],
            );
            self.schreiben("release", &[("job_id", a.job_id.as_str().into())]);
            return self.antwort(Err(fehl(FehlerCode::Start, "Start gescheitert (Modell)")));
        }
        self.slot = Slot::Laeuft(a.job_id.clone());
        self.abbruch = false;
        self.waits = 0;
        self.starts += 1;
        self.ende_lauf = None;
        // Programm-Modell: laeuft "sofort", das Ergebnis meldet wait
        self.exit_code = 0;
        self.ausgabe_daten = b"Hallo".to_vec();
        self.gekuerzt = self.gekuerzt_bei.as_deref() == Some(a.programm.as_str());
        if let Some(k) = self.kette.as_mut() {
            k.schritte = true;
            if k.rust {
                let sim = self.rust_simulator.as_mut().expect("Modell von rustc");
                let (code, aus) = sim(a, umgebung, &mut k.dateien);
                self.exit_code = code;
                self.ausgabe_daten = aus;
            } else if let Some(sim) = self.simulator.as_mut() {
                let (code, aus) = sim(a, &mut k.dateien);
                self.exit_code = code;
                self.ausgabe_daten = aus;
            }
        } else {
            if let Some(lauf) = self.einzellauf.as_mut() {
                let (code, aus) = lauf(a);
                self.exit_code = code;
                self.ausgabe_daten = aus;
            }
            self.ende_lauf = self.ende_statt_normal;
        }
        if self.verloren_bei_start == Some(self.starts) {
            return Err(SandboxFehler::BrokerVerloren("Testbroker: Pipe zu".into()));
        }
        self.verlust("start")?;
        let z = self.zustand(&a.job_id);
        self.antwort(Ok(z))
    }

    fn oeffnen(&mut self, kette: &JobId, rust: bool) -> Result<(), SandboxFehler> {
        if let Err(e) = self.betrieb() {
            return self.antwort(Err(e));
        }
        if self.slot != Slot::Frei {
            return self.antwort(Err(fehl(FehlerCode::Busy, "Slot belegt")));
        }
        self.verwaiste_verwerfen();
        if self.kette.is_some() {
            return self.antwort(Err(fehl(FehlerCode::State, "Kette offen")));
        }
        if self.ketten.contains(&kette.to_string()) {
            return self.antwort(Err(fehl(FehlerCode::Duplicate, "kette_id")));
        }
        self.ketten.push(kette.to_string());
        self.kette = Some(ModellKette {
            rust,
            id: kette.clone(),
            schritte: false,
            verwaist: false,
            dateien: BTreeMap::new(),
        });
        self.antwort(Ok(()))
    }

    fn schreiben_in_kette(
        &mut self,
        kette: &JobId,
        name: &str,
        daten: &[u8],
        rust: bool,
    ) -> Result<(), SandboxFehler> {
        if let Err(e) = self.kette_pruefen(kette) {
            return self.antwort(Err(e));
        }
        let k = self.kette.as_mut().expect("geprueft");
        let gueltig = if k.rust {
            crate::protokoll::eingabename_rust_gueltig(name)
        } else {
            crate::protokoll::eingabename_gueltig(name)
        };
        if k.rust != rust || !gueltig {
            return self.antwort(Err(fehl(FehlerCode::Path, "nur Quellen und Header")));
        }
        if rust && daten.is_empty() {
            return self.antwort(Err(fehl(FehlerCode::Limit, "leere Datei")));
        }
        if k.schritte || k.dateien.contains_key(name) {
            return self.antwort(Err(fehl(FehlerCode::State, "nach Schritt oder vorhanden")));
        }
        k.dateien.insert(name.to_owned(), daten.to_vec());
        self.antwort(Ok(()))
    }
}

impl TestBroker {
    /// Zustand der Shell wie in `hello`.
    pub fn shell_zustand(&self) -> ShellZustand {
        if self.shell.is_none() {
            return ShellZustand {
                verfuegbar: false,
                grund: "nicht konfiguriert".into(),
                grenzen: ShellGrenzen::default(),
            };
        }
        ShellZustand {
            verfuegbar: true,
            grund: String::new(),
            grenzen: ShellGrenzen {
                wandzeit_ms: 600_000,
                cpu_ms: 1_200_000,
                prozesse: 64,
                speicher_prozess_mb: 2048,
                speicher_job_mb: 4096,
                platte_mb: 2048,
                ausgabe_kb: 1024,
            },
        }
    }

    fn shell_starten(&mut self, a: &ShellAuftrag) -> Result<ZustandErgebnis, SandboxFehler> {
        if let Err(e) = self.betrieb() {
            return self.antwort(Err(e));
        }
        if self.slot != Slot::Frei {
            return self.antwort(Err(fehl(FehlerCode::Busy, "Slot belegt")));
        }
        if self.jobs.contains(&a.job_id.to_string()) {
            return self.antwort(Err(fehl(FehlerCode::Duplicate, "job_id")));
        }
        self.verwaiste_verwerfen();
        if self.kette.is_some() {
            return self.antwort(Err(fehl(FehlerCode::State, "Kette offen")));
        }
        if self.shell.is_none() {
            return self.antwort(Err(fehl(FehlerCode::Setup, "nicht konfiguriert")));
        }
        let warten = match a.warten {
            Warten::Job => "job",
            Warten::Hauptprozess => "hauptprozess",
        };
        self.schreiben(
            "start",
            &[
                ("job_id", a.job_id.as_str().into()),
                ("approval_id", a.approval_id.as_str().into()),
                ("programm", PROGRAMM_SHELL.into()),
                ("warten", warten.into()),
                ("profil", "shell".into()),
                ("kopie_id", a.kopie_id.as_str().into()),
                (
                    "skript_sha256",
                    Sha256Hex::von_bytes(&a.skript).as_str().into(),
                ),
            ],
        );
        self.jobs.push(a.job_id.to_string());
        self.shell_auftraege.push(a.clone());
        self.slot = Slot::Laeuft(a.job_id.clone());
        self.abbruch = false;
        self.waits = 0;
        self.starts += 1;
        self.gekuerzt = false;
        self.ende_lauf = self.shell_ende;
        if let Some(m) = self.shell.as_mut() {
            (self.exit_code, self.ausgabe_daten) = m(a);
        }
        if self.verloren_bei_start == Some(self.starts) {
            return Err(SandboxFehler::BrokerVerloren("Testbroker: Pipe zu".into()));
        }
        let z = self.zustand(&a.job_id);
        self.antwort(Ok(z))
    }
}

impl SandboxDienst for TestBroker {
    fn hello(
        &mut self,
        token: &str,
        anker: Option<&Anker>,
    ) -> Result<HelloErgebnis, SandboxFehler> {
        if token != TOKEN {
            return Err(fehl(FehlerCode::Auth, "Token falsch"));
        }
        self.anker = anker.cloned();
        if let Some(k) = self.kette.as_mut() {
            k.verwaist = true; // neue Verbindung (PROTOCOL.md 8a)
        }
        if self.modus != M::Integritaet {
            match (self.modus, anker) {
                (M::OhneJournal, Some(_)) => self.integritaet("journal_fehlt"),
                (M::OhneJournal, None) => {}
                (M::Betrieb, None) => self.integritaet("anker_fehlt"),
                (_, None) => {}
                (_, Some(a)) => {
                    if self.broker_id.as_ref() != Some(&a.broker_id) {
                        self.integritaet("broker_id_abweichend");
                    } else if a.n > self.hashes.len() as u64 {
                        self.integritaet("journal_kuerzer_als_anker");
                    } else if a.n == 0 || self.hashes[a.n as usize - 1] != a.sha256 {
                        self.integritaet("hash_abweichend");
                    }
                }
            }
        }
        let m = self.modus_ergebnis();
        let h = HelloErgebnis {
            proto: PROTO,
            broker: self.version.clone(),
            konfig_sha256: Sha256Hex::neu(KONFIG).expect("sha"),
            modus: m.modus,
            broker_id: m.broker_id,
            offener_job: m.offener_job,
            offener_zustand: m.offener_zustand,
            befund: m.befund,
            befund_sha256: m.befund_sha256,
            shell: self.shell_zustand(),
            programme: self
                .programme
                .iter()
                .map(|p| Programmname::neu(p).expect("name"))
                .collect(),
        };
        self.antwort(Ok(h))
    }

    fn position(&self) -> Option<JournalPos> {
        self.pos.clone()
    }

    fn journal_zeilen(&mut self, ab: u64, bis: u64) -> Result<Vec<String>, SandboxFehler> {
        let r = if self.zeilen.is_empty() || ab == 0 || bis > self.zeilen.len() as u64 {
            Err(fehl(FehlerCode::Limit, "ausserhalb"))
        } else {
            Ok(self.zeilen[(ab - 1) as usize..bis as usize].to_vec())
        };
        self.antwort(r)
    }

    fn abgleich_ende(&mut self, ziel: &JournalPos) -> Result<ModusErgebnis, SandboxFehler> {
        if self.modus != M::Abgleich {
            let e = self.modus_fehler();
            return self.antwort(Err(e));
        }
        if *ziel != self.jpos() {
            return self.antwort(Err(fehl(FehlerCode::Freigabe, "nicht das Ende")));
        }
        self.anker = Some(Anker {
            broker_id: self.broker_id.clone().expect("id"),
            n: ziel.n,
            sha256: ziel.sha256.clone(),
        });
        self.modus = M::Betrieb;
        self.schreiben(
            "oeffnen",
            &[("konfig_sha256", KONFIG.into()), ("broker", "0.4.0".into())],
        );
        let m = self.modus_ergebnis();
        self.antwort(Ok(m))
    }

    fn integritaet_melden(&mut self, befund: &Sha256Hex) -> Result<ModusErgebnis, SandboxFehler> {
        if self.modus != M::Abgleich {
            let e = self.modus_fehler();
            return self.antwort(Err(e));
        }
        if self.befund().sha256() != *befund {
            return self.antwort(Err(fehl(FehlerCode::Freigabe, "Befund")));
        }
        self.integritaet("harness_befund");
        let m = self.modus_ergebnis();
        self.antwort(Ok(m))
    }

    fn journal_anlegen(&mut self, b: &Bindung) -> Result<ModusErgebnis, SandboxFehler> {
        if !(self.modus == M::Integritaet || (self.modus == M::OhneJournal && self.anker.is_none()))
        {
            return self.antwort(Err(fehl(
                FehlerCode::State,
                "journal_anlegen nicht erlaubt",
            )));
        }
        if let Err(e) = self.bindung(b) {
            return self.antwort(Err(e));
        }
        let vor = self.jpos();
        if !self.zeilen.is_empty() {
            self.archiv.push(std::mem::take(&mut self.zeilen));
        }
        self.hashes.clear();
        let id = Hex32::zufaellig().expect("zufall");
        self.schreiben(
            "genesis",
            &[
                ("proto", 2.into()),
                ("broker_id", id.as_str().into()),
                ("approval_id", b.approval_id.as_str().into()),
                ("nonce", b.nonce.as_str().into()),
                ("befund_sha256", b.befund_sha256.as_str().into()),
                ("konfig_sha256", KONFIG.into()),
                ("broker", "0.4.0".into()),
                ("vorgaenger_n", vor.n.into()),
                ("vorgaenger_sha256", vor.sha256.as_str().into()),
            ],
        );
        self.nonces.push(b.nonce.to_string());
        self.broker_id = Some(id);
        self.anker = None;
        self.slot = Slot::Frei;
        self.grund = "-".into();
        self.modus = M::Abgleich;
        self.verlust("journal_anlegen")?;
        let m = self.modus_ergebnis();
        self.antwort(Ok(m))
    }

    fn integritaet_aufheben(&mut self, b: &Bindung) -> Result<ModusErgebnis, SandboxFehler> {
        if self.modus != M::Integritaet || self.broker_id.is_none() {
            return self.antwort(Err(fehl(FehlerCode::State, "nicht im Integritaetsmodus")));
        }
        if let Err(e) = self.bindung(b) {
            return self.antwort(Err(e));
        }
        let (an, ash) = match &self.anker {
            Some(a) => (a.n, a.sha256.to_string()),
            None => (0, Sha256Hex::null().to_string()),
        };
        self.schreiben(
            "integritaet_aufgehoben",
            &[
                ("approval_id", b.approval_id.as_str().into()),
                ("nonce", b.nonce.as_str().into()),
                ("befund_sha256", b.befund_sha256.as_str().into()),
                ("anker_n", an.into()),
                ("anker_sha256", ash.into()),
            ],
        );
        self.nonces.push(b.nonce.to_string());
        self.anker = None;
        self.grund = "-".into();
        self.modus = M::Abgleich;
        let m = self.modus_ergebnis();
        self.antwort(Ok(m))
    }

    fn recover(
        &mut self,
        job: &JobId,
        grund: &str,
        b: &Bindung,
    ) -> Result<RecoverErgebnis, SandboxFehler> {
        if self.modus != M::Betrieb {
            let e = self.modus_fehler();
            return self.antwort(Err(e));
        }
        match &self.slot {
            Slot::Recovery(j, _) if j == job => {}
            Slot::Recovery(..) => return self.antwort(Err(fehl(FehlerCode::UnknownJob, "job"))),
            _ => return self.antwort(Err(fehl(FehlerCode::State, "nicht recovery"))),
        }
        if let Err(e) = self.bindung(b) {
            return self.antwort(Err(e));
        }
        self.schreiben(
            "recover",
            &[
                ("job_id", job.as_str().into()),
                ("grund", grund.into()),
                ("approval_id", b.approval_id.as_str().into()),
                ("nonce", b.nonce.as_str().into()),
                ("befund_sha256", b.befund_sha256.as_str().into()),
            ],
        );
        self.nonces.push(b.nonce.to_string());
        self.slot = Slot::Frei;
        self.verlust("recover")?;
        self.antwort(Ok(RecoverErgebnis {
            job_id: job.clone(),
            modus: Modus::Bereit,
        }))
    }

    fn start(&mut self, a: &StartAuftrag) -> Result<ZustandErgebnis, SandboxFehler> {
        self.starten(a, None)
    }

    fn start_rust(
        &mut self,
        a: &StartAuftrag,
        umgebung: &RustUmgebung,
    ) -> Result<ZustandErgebnis, SandboxFehler> {
        self.starten(a, Some(umgebung))
    }

    fn start_shell(&mut self, a: &ShellAuftrag) -> Result<ZustandErgebnis, SandboxFehler> {
        self.shell_starten(a)
    }

    fn garantien_shell(&self) -> Garantien {
        garantien::garantien_im_profil(
            garantien::BACKEND_WINDOWS,
            PROTO,
            &self.version,
            Profil::Shell,
        )
    }

    fn wait(&mut self, job: &JobId, _timeout_ms: u32) -> Result<ZustandErgebnis, SandboxFehler> {
        if let Err(e) = self.betrieb().and_then(|()| self.slot_job(job)) {
            return self.antwort(Err(e));
        }
        if matches!(self.slot, Slot::Laeuft(_)) {
            self.waits += 1;
            if self.abbruch || self.waits >= self.waits_bis_ende {
                let e = self.ergebnis();
                self.schreiben(
                    "ende",
                    &[
                        ("job_id", job.as_str().into()),
                        (
                            "ende",
                            if self.abbruch { "abbruch" } else { "normal" }.into(),
                        ),
                        (
                            "abbruch",
                            if self.abbruch { "auftrag" } else { "keiner" }.into(),
                        ),
                        ("exit_code", json!(e.exit_code)),
                        ("ausgabe_sha256", e.ausgabe_sha256.as_str().into()),
                    ],
                );
                self.slot = Slot::Beendet(job.clone());
            }
        }
        self.verlust("wait")?;
        let z = self.zustand(job);
        self.antwort(Ok(z))
    }

    fn cancel(&mut self, job: &JobId) -> Result<ZustandErgebnis, SandboxFehler> {
        if let Err(e) = self.betrieb().and_then(|()| self.slot_job(job)) {
            return self.antwort(Err(e));
        }
        if matches!(self.slot, Slot::Beendet(_)) {
            return self.antwort(Err(fehl(FehlerCode::State, "beendet")));
        }
        self.abbruch = true;
        let z = self.zustand(job);
        self.antwort(Ok(z))
    }

    fn ausgabe(&mut self, job: &JobId) -> Result<Ausgabe, SandboxFehler> {
        if let Err(e) = self.betrieb().and_then(|()| self.slot_job(job)) {
            return self.antwort(Err(e));
        }
        self.verlust("output")?;
        let daten = self.ausgabe_daten.clone();
        self.antwort(Ok(Ausgabe {
            sha256: Sha256Hex::von_bytes(&daten),
            daten,
            gekuerzt: self.gekuerzt,
        }))
    }

    fn release(&mut self, job: &JobId) -> Result<ZustandErgebnis, SandboxFehler> {
        if let Err(e) = self.betrieb().and_then(|()| self.slot_job(job)) {
            return self.antwort(Err(e));
        }
        if !matches!(self.slot, Slot::Beendet(_)) {
            return self.antwort(Err(fehl(FehlerCode::State, "laeuft")));
        }
        self.schreiben("release", &[("job_id", job.as_str().into())]);
        self.slot = Slot::Frei;
        self.verlust("release")?;
        self.antwort(Ok(ZustandErgebnis {
            job_id: job.clone(),
            zustand: Zustand::Freigegeben,
            ergebnis: None,
        }))
    }

    fn kette_oeffnen(&mut self, kette: &JobId) -> Result<(), SandboxFehler> {
        self.oeffnen(kette, false)
    }

    fn kette_oeffnen_rust(&mut self, kette: &JobId) -> Result<(), SandboxFehler> {
        self.oeffnen(kette, true)
    }

    fn datei_schreiben(
        &mut self,
        kette: &JobId,
        name: &str,
        daten: &[u8],
    ) -> Result<(), SandboxFehler> {
        self.schreiben_in_kette(kette, name, daten, false)
    }

    fn datei_schreiben_rust(
        &mut self,
        kette: &JobId,
        name: &str,
        daten: &[u8],
    ) -> Result<(), SandboxFehler> {
        self.schreiben_in_kette(kette, name, daten, true)
    }

    fn datei_lesen(
        &mut self,
        kette: &JobId,
        name: &str,
    ) -> Result<(Vec<u8>, Sha256Hex), SandboxFehler> {
        if let Err(e) = self.kette_pruefen(kette) {
            return self.antwort(Err(e));
        }
        let k = self.kette.as_ref().expect("geprueft");
        let r = match k.dateien.get(name) {
            Some(d) => Ok((d.clone(), Sha256Hex::von_bytes(d))),
            None => Err(fehl(FehlerCode::Path, "Datei fehlt")),
        };
        self.antwort(r)
    }

    fn kette_schliessen(&mut self, kette: &JobId) -> Result<(), SandboxFehler> {
        if let Err(e) = self.kette_pruefen(kette) {
            return self.antwort(Err(e));
        }
        self.kette = None;
        self.geschlossen += 1;
        self.antwort(Ok(()))
    }

    fn garantien(&self) -> Garantien {
        self.garantien.clone().unwrap_or_else(|| {
            garantien::garantien(garantien::BACKEND_WINDOWS, PROTO, &self.version)
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Journalzeilen, bereiter Broker, GCC-Modell (gemeinsam fuer die Tests dieses Crates und der Bridge)

/// Zeit in allen Zeilen des Modells.
pub const ZEIT: &str = "2026-12-08T12:00:00.000Z";

/// Baut eine Zeile wie der Broker (Schluessel in der Reihenfolge des Brokers).
pub fn zeile(n: u64, vor: &Sha256Hex, art: &str, felder: &[(&str, Value)]) -> String {
    let mut m = Map::new();
    m.insert("n".into(), n.into());
    m.insert("vor".into(), vor.as_str().into());
    m.insert("zeit".into(), ZEIT.into());
    m.insert("art".into(), art.into());
    for (k, v) in felder {
        m.insert((*k).into(), v.clone());
    }
    serde_json::to_string(&Value::Object(m)).expect("json")
}

/// Broker ohne Journal, verbunden, Genesis mit der Freigabe von `mensch`, abgeglichen.
pub fn bereit(tm: &mut TaskManager, mensch: &Principal) -> TestBroker {
    let mut b = TestBroker::neu(None);
    let Lage::OhneJournal {
        befund,
        befund_sha256,
    } = verbinden(tm, &mut b, TOKEN).expect("verbinden")
    else {
        panic!("ohne Journal erwartet");
    };
    let a = freigabe_anfordern(
        tm,
        &befund,
        &befund_sha256,
        FreigabeArt::JournalGenesis,
        Duration::from_secs(600),
    )
    .expect("anfordern");
    tm.decide(a.id, true, mensch).expect("grant");
    assert_eq!(
        journal_anlegen(tm, &mut b, a.id).expect("genesis"),
        Lage::Bereit
    );
    b
}

/// Programme der Allowlist fuer GCC-Ketten.
pub const GCC_PROGRAMME: [&str; 6] = ["gcc", "gxx", "cc1", "cc1plus", "as", "ld"];

impl TestBroker {
    /// Allowlist der GCC-Programme und [`gcc_modell`] als Simulator.
    pub fn mit_gcc(&mut self) {
        self.programme = GCC_PROGRAMME.iter().map(|p| (*p).to_owned()).collect();
        self.simulator = Some(Box::new(gcc_modell));
    }

    /// T-1b: Broker mit Rust-Kette, `rustc` in der Allowlist und `modell` als Simulator.
    pub fn mit_rust(&mut self, modell: RustSimulator) {
        self.version = BROKER_RUST.into();
        self.programme.push("rustc".into());
        self.rust_simulator = Some(modell);
    }

    /// Allowlist als Programmnamen (wie aus `hello`).
    pub fn programmnamen(&self) -> Vec<Programmname> {
        self.programme
            .iter()
            .map(|p| Programmname::neu(p).expect("name"))
            .collect()
    }
}

pub const GCC_VERSION: &str = "gcc version 15.2.0 (Rev8, Built by MSYS2 project)";
pub const GCC_ORDNER: &str = "C:/Program Files/proxy-gcc-ucrt64";

fn q(a: &str) -> String {
    format!("\"{}\"", a.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn gcc_zeile(teile: &[String]) -> String {
    let z: Vec<String> = teile.iter().map(|t| q(t)).collect();
    format!(" {}\n", z.join(" "))
}

fn s(x: &str) -> String {
    x.to_owned()
}

/// Modell des GCC-Treibers (`-###`) und der Werkzeuge; schreibt Dateien in die Kette. Eine Quelle
/// mit `FEHLER` scheitert in `cc1` mit einer GCC-Meldung (`<quelle>:1:1: error: FEHLER`); für die
/// erzeugte Quelle eines Testprogramms gilt das auch für die Datei, die sie einbindet.
pub fn gcc_modell(a: &StartAuftrag, dateien: &mut BTreeMap<String, Vec<u8>>) -> (u32, Vec<u8>) {
    let argv = &a.argv;
    let ausgabe_nach = |argv: &[String]| {
        argv.windows(2)
            .find(|w| w[0] == "-o")
            .map(|w| w[1].clone())
            .expect("-o")
    };
    match a.programm.as_str() {
        "gcc" | "gxx" => {
            assert_eq!(argv[0], "-###");
            let mut t = format!(
                "Using built-in specs.\nCOLLECT_GCC={GCC_ORDNER}/bin/gcc.exe\nTarget: x86_64-w64-mingw32\nThread model: posix\n{GCC_VERSION}\n"
            );
            let cc = if a.programm.as_str() == "gcc" {
                "cc1"
            } else {
                "cc1plus"
            };
            let libexec = format!("{GCC_ORDNER}/lib/gcc/x86_64-w64-mingw32/15.2.0");
            if argv[1] == "-S" {
                let opts: Vec<&String> = argv[2..].iter().filter(|x| x.starts_with('-')).collect();
                for src in argv[2..].iter().filter(|x| !x.starts_with('-')) {
                    let st = stamm(src);
                    let mut z = vec![
                        format!("{libexec}/{cc}.exe"),
                        s("-quiet"),
                        s("-iprefix"),
                        format!("{GCC_ORDNER}/bin/../lib/gcc/x86_64-w64-mingw32/15.2.0/"),
                        s("-D_REENTRANT"),
                        src.clone(),
                        s("-quiet"),
                        s("-dumpbase"),
                        src.clone(),
                    ];
                    z.extend(opts.iter().map(|o| (*o).clone()));
                    z.extend([s("-o"), format!("{st}.s")]);
                    t += &gcc_zeile(&z);
                }
            } else if argv[1] == "-c" {
                for src in &argv[2..] {
                    let st = stamm(src);
                    t += &gcc_zeile(&[
                        format!("{GCC_ORDNER}/x86_64-w64-mingw32/bin/as.exe"),
                        s("-o"),
                        format!("{st}.o"),
                        src.clone(),
                    ]);
                }
            } else {
                let mut z = vec![
                    format!("{libexec}/collect2.exe"),
                    s("-plugin"),
                    format!("{libexec}/liblto_plugin.dll"),
                    format!("-plugin-opt={libexec}/lto-wrapper.exe"),
                    s("-plugin-opt=-fresolution=C:\\Users\\x\\AppData\\Local\\Temp\\ccA.res"),
                    s("-m"),
                    s("i386pep"),
                    s("-Bdynamic"),
                ];
                z.extend(argv[1..].iter().cloned());
                t += &gcc_zeile(&z);
            }
            (0, t.into_bytes())
        }
        "cc1" | "cc1plus" => {
            let ein = argv
                .iter()
                .find(|x| x.ends_with(".c") || x.ends_with(".cpp"))
                .expect("quelle");
            let quelle = dateien
                .get(ein.as_str())
                .expect("Quelle in der Kette")
                .clone();
            // MA-03: Die erzeugte Quelle eines Testprogramms bindet dessen Datei ein.
            let text = String::from_utf8_lossy(&quelle).into_owned();
            let programm = text
                .lines()
                .find_map(|z| z.strip_prefix("#define PROGRAMM_DATEI \""))
                .map(|z| z.trim_end_matches('"').to_owned());
            let eingebunden = programm
                .as_ref()
                .map(|p| dateien.get(p).expect("Testprogramm in der Kette").clone())
                .unwrap_or_default();
            for (name, inhalt) in [
                (ein, &quelle),
                (programm.as_ref().unwrap_or(ein), &eingebunden),
            ] {
                if String::from_utf8_lossy(inhalt).contains("FEHLER") {
                    return (1, format!("{name}:1:1: error: FEHLER\n").into_bytes());
                }
            }
            let aus = ausgabe_nach(argv);
            dateien.insert(aus, [b"asm:".as_slice(), &quelle, &eingebunden].concat());
            (0, Vec::new())
        }
        "as" => {
            let ein = argv.last().expect("ein");
            let d = dateien.get(ein.as_str()).expect(".s in der Kette").clone();
            dateien.insert(ausgabe_nach(argv), [b"obj:".as_slice(), &d].concat());
            (0, Vec::new())
        }
        "ld" => {
            assert!(!argv.iter().any(|x| x.contains("plugin")), "{argv:?}");
            let mut prog = b"MZ".to_vec();
            for o in argv.iter().filter(|x| x.ends_with(".o")) {
                prog.extend(dateien.get(o.as_str()).expect(".o in der Kette"));
            }
            dateien.insert(ausgabe_nach(argv), prog);
            (0, Vec::new())
        }
        p => panic!("unerwartetes Programm {p}"),
    }
}
