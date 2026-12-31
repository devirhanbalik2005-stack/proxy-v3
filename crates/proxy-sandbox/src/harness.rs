//! Anbindung des Sandbox-Brokers an den Task-Manager (AP 3, Paket 3, Schritt 3.6; psb/3).
//!
//! Ein Lauf ist nur fuer eine Aufgabe im Zustand `READY` moeglich, nur mit genau der Freigabe,
//! die der letzte Uebergang nach `READY` verbraucht hat, und nur wenn der Anker im Event Store
//! die aktuelle Journal-Position des Brokers ist ([`crate::abgleich::verbinden`]). Jeder Schritt
//! steht als Ereignis `sandbox.*` im Event Store; Absicht und Uebergang nach `RUNNING` sowie jedes
//! Ergebnis des Brokers und der neue Anker entstehen jeweils in **einer** Transaktion:
//!
//! | Lage | Ereignisse (je Zeile eine Transaktion) | Zustand danach |
//! |---|---|---|
//! | vor dem Start | angefordert + Uebergang | `RUNNING` |
//! | Start bestaetigt | gestartet + Anker (`start`) | `RUNNING` |
//! | Auftrag lief bis zum Ende | beendet + Anker (`ende`, `release`) + Uebergang | `VALIDATING` |
//! | Abbruch durch das Harness | ... abbruch_angefordert, beendet + Anker | `CANCELLED` |
//! | Broker lehnt ab: `BUSY`, `E_RECOVERY`, `E_MODUS`, `E_INTEGRITAET` | abgelehnt + Anker | `BLOCKED` |
//! | Broker lehnt ab: andere Codes | abgelehnt + Anker | `FAILED` |
//! | Broker verloren, Frist, Protokollfehler | ..., broker_verloren | `RECOVERY_REQUIRED` |
//! | Journalzeile passt nicht zum Lauf | integritaet | `RECOVERY_REQUIRED` |
//!
//! Ob das Ergebnis fachlich gut ist (Exit-Code, Grenzen), entscheidet die Validierung danach,
//! nicht dieser Schritt. Ein Auftrag wird nie automatisch wiederholt.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use proxy_tasks::{Principal, TaskError, TaskManager, TaskState, TransitionInput};
use serde_json::{json, Value};

use crate::abgleich::{anker_lesen, verankern, AnkerStand, Verankerung};
use crate::client::{Ausgabe, Client, SandboxFehler, Transport};
use crate::garantien::{self, Garantie, Garantien, MINDESTGARANTIEN};
use crate::protokoll::{
    Abbruch, Anker, Bindung, BrokerFehler, Ende, Ergebnis, FehlerCode, Grenzen, HelloErgebnis,
    JobId, JournalPos, ModusErgebnis, Profil, Programmname, RecoverErgebnis, RustUmgebung,
    Sha256Hex, ShellAuftrag, StartAuftrag, Warten, Zustand, ZustandErgebnis, MAX_WARTEN_MS,
};

/// Was das Harness vom Broker braucht (der echte Client oder eine Attrappe in Tests).
pub trait SandboxDienst {
    fn hello(&mut self, token: &str, anker: Option<&Anker>)
        -> Result<HelloErgebnis, SandboxFehler>;
    /// Journal-Position aus der letzten Antwort.
    fn position(&self) -> Option<JournalPos>;
    fn journal_zeilen(&mut self, ab: u64, bis: u64) -> Result<Vec<String>, SandboxFehler>;
    fn abgleich_ende(&mut self, ziel: &JournalPos) -> Result<ModusErgebnis, SandboxFehler>;
    fn integritaet_melden(&mut self, befund: &Sha256Hex) -> Result<ModusErgebnis, SandboxFehler>;
    fn journal_anlegen(&mut self, b: &Bindung) -> Result<ModusErgebnis, SandboxFehler>;
    fn integritaet_aufheben(&mut self, b: &Bindung) -> Result<ModusErgebnis, SandboxFehler>;
    fn recover(
        &mut self,
        job: &JobId,
        grund: &str,
        b: &Bindung,
    ) -> Result<RecoverErgebnis, SandboxFehler>;
    fn start(&mut self, a: &StartAuftrag) -> Result<ZustandErgebnis, SandboxFehler>;
    fn wait(&mut self, job: &JobId, timeout_ms: u32) -> Result<ZustandErgebnis, SandboxFehler>;
    fn cancel(&mut self, job: &JobId) -> Result<ZustandErgebnis, SandboxFehler>;
    fn ausgabe(&mut self, job: &JobId) -> Result<Ausgabe, SandboxFehler>;
    fn release(&mut self, job: &JobId) -> Result<ZustandErgebnis, SandboxFehler>;
    /// AP 4: Kette (Broker 0.5.0).
    fn kette_oeffnen(&mut self, kette: &JobId) -> Result<(), SandboxFehler>;
    fn datei_schreiben(
        &mut self,
        kette: &JobId,
        name: &str,
        daten: &[u8],
    ) -> Result<(), SandboxFehler>;
    fn datei_lesen(
        &mut self,
        kette: &JobId,
        name: &str,
    ) -> Result<(Vec<u8>, Sha256Hex), SandboxFehler>;
    fn kette_schliessen(&mut self, kette: &JobId) -> Result<(), SandboxFehler>;
    /// Rust-Kette (Broker 0.6.0, ADR-046). Ein Dienst ohne sie lehnt alle drei Operationen ab.
    fn kette_oeffnen_rust(&mut self, _kette: &JobId) -> Result<(), SandboxFehler> {
        Err(ohne_rust())
    }
    fn datei_schreiben_rust(
        &mut self,
        _kette: &JobId,
        _name: &str,
        _daten: &[u8],
    ) -> Result<(), SandboxFehler> {
        Err(ohne_rust())
    }
    fn start_rust(
        &mut self,
        _a: &StartAuftrag,
        _umgebung: &RustUmgebung,
    ) -> Result<ZustandErgebnis, SandboxFehler> {
        Err(ohne_rust())
    }
    /// Profil `shell` (Broker 0.7.0, ADR-048). Ein Dienst ohne es lehnt ab.
    fn start_shell(&mut self, _a: &ShellAuftrag) -> Result<ZustandErgebnis, SandboxFehler> {
        Err(SandboxFehler::Lokal("dieser Dienst hat keine Shell".into()))
    }
    /// Garantietabelle des Profils `shell`; ohne Shell ist alles `NOT_SUPPORTED`.
    fn garantien_shell(&self) -> Garantien {
        Garantien::unbekannt(garantien::backend_aktuell(), 0, "-", "keine Shell")
    }
    /// B-2 (ADR-016): Garantietabelle fuer die verbundene Gegenstelle. Ohne Verbindung,
    /// ohne Backend oder bei unbekannter Version ist alles `NOT_SUPPORTED` (fail closed).
    fn garantien(&self) -> Garantien;
}

fn ohne_rust() -> SandboxFehler {
    SandboxFehler::Lokal("dieser Dienst hat keine Rust-Kette".into())
}

impl<T: Transport> SandboxDienst for Client<T> {
    fn hello(
        &mut self,
        token: &str,
        anker: Option<&Anker>,
    ) -> Result<HelloErgebnis, SandboxFehler> {
        Client::hello(self, token, anker)
    }
    fn position(&self) -> Option<JournalPos> {
        Client::position(self).cloned()
    }
    fn journal_zeilen(&mut self, ab: u64, bis: u64) -> Result<Vec<String>, SandboxFehler> {
        Client::journal_zeilen(self, ab, bis)
    }
    fn abgleich_ende(&mut self, ziel: &JournalPos) -> Result<ModusErgebnis, SandboxFehler> {
        Client::abgleich_ende(self, ziel)
    }
    fn integritaet_melden(&mut self, befund: &Sha256Hex) -> Result<ModusErgebnis, SandboxFehler> {
        Client::integritaet_melden(self, befund)
    }
    fn journal_anlegen(&mut self, b: &Bindung) -> Result<ModusErgebnis, SandboxFehler> {
        Client::journal_anlegen(self, b)
    }
    fn integritaet_aufheben(&mut self, b: &Bindung) -> Result<ModusErgebnis, SandboxFehler> {
        Client::integritaet_aufheben(self, b)
    }
    fn recover(
        &mut self,
        job: &JobId,
        grund: &str,
        b: &Bindung,
    ) -> Result<RecoverErgebnis, SandboxFehler> {
        Client::recover(self, job, grund, b)
    }
    fn start(&mut self, a: &StartAuftrag) -> Result<ZustandErgebnis, SandboxFehler> {
        Client::start(self, a)
    }
    fn wait(&mut self, job: &JobId, timeout_ms: u32) -> Result<ZustandErgebnis, SandboxFehler> {
        Client::wait(self, job, timeout_ms)
    }
    fn cancel(&mut self, job: &JobId) -> Result<ZustandErgebnis, SandboxFehler> {
        Client::cancel(self, job)
    }
    fn ausgabe(&mut self, job: &JobId) -> Result<Ausgabe, SandboxFehler> {
        Client::ausgabe(self, job)
    }
    fn release(&mut self, job: &JobId) -> Result<ZustandErgebnis, SandboxFehler> {
        Client::release(self, job)
    }
    fn kette_oeffnen(&mut self, kette: &JobId) -> Result<(), SandboxFehler> {
        Client::kette_oeffnen(self, kette).map(|_| ())
    }
    fn datei_schreiben(
        &mut self,
        kette: &JobId,
        name: &str,
        daten: &[u8],
    ) -> Result<(), SandboxFehler> {
        Client::datei_schreiben(self, kette, name, daten)
    }
    fn datei_lesen(
        &mut self,
        kette: &JobId,
        name: &str,
    ) -> Result<(Vec<u8>, Sha256Hex), SandboxFehler> {
        Client::datei_lesen(self, kette, name)
    }
    fn kette_schliessen(&mut self, kette: &JobId) -> Result<(), SandboxFehler> {
        Client::kette_schliessen(self, kette).map(|_| ())
    }
    fn kette_oeffnen_rust(&mut self, kette: &JobId) -> Result<(), SandboxFehler> {
        Client::kette_oeffnen_rust(self, kette).map(|_| ())
    }
    fn datei_schreiben_rust(
        &mut self,
        kette: &JobId,
        name: &str,
        daten: &[u8],
    ) -> Result<(), SandboxFehler> {
        Client::datei_schreiben_rust(self, kette, name, daten)
    }
    fn start_rust(
        &mut self,
        a: &StartAuftrag,
        umgebung: &RustUmgebung,
    ) -> Result<ZustandErgebnis, SandboxFehler> {
        Client::start_rust(self, a, umgebung)
    }
    fn start_shell(&mut self, a: &ShellAuftrag) -> Result<ZustandErgebnis, SandboxFehler> {
        Client::start_shell(self, a)
    }
    fn garantien_shell(&self) -> Garantien {
        let backend = garantien::backend_aktuell();
        match self.gegenstelle() {
            Some((proto, broker)) => {
                garantien::garantien_im_profil(backend, proto, broker, Profil::Shell)
            }
            None => Garantien::unbekannt(backend, 0, "-", "nicht verbunden"),
        }
    }
    fn garantien(&self) -> Garantien {
        let backend = garantien::backend_aktuell();
        match self.gegenstelle() {
            Some((proto, broker)) => garantien::garantien(backend, proto, broker),
            None => Garantien::unbekannt(backend, 0, "-", "nicht verbunden"),
        }
    }
}

/// Ein gewuenschter Lauf.
#[derive(Debug, Clone)]
pub struct Lauf {
    pub job_id: JobId,
    pub programm: Programmname,
    pub argv: Vec<String>,
    pub grenzen: Option<Grenzen>,
    pub warten: Warten,
    /// Frist des Harness; danach bricht es den Auftrag ab (zusaetzlich zur Wandzeit im Broker).
    pub max_dauer: Duration,
}

/// Angaben zum Broker fuer die Ereignisse.
#[derive(Debug, Clone)]
pub struct BrokerInfo {
    pub version: String,
    pub konfig_sha256: String,
}

/// Ergebnis eines vollstaendigen Laufs.
#[derive(Debug, Clone)]
pub struct LaufBericht {
    pub job_id: JobId,
    pub ergebnis: Ergebnis,
    pub ausgabe: Ausgabe,
    pub endzustand: TaskState,
}

#[derive(Debug, thiserror::Error)]
pub enum HarnessFehler {
    #[error(transparent)]
    Task(#[from] TaskError),
    /// Vor dem Lauf abgelehnt (kein Ereignis, kein Zustandswechsel).
    #[error("Lauf nicht zulaessig: {0}")]
    NichtZulaessig(String),
    /// Der Broker hat den Start abgelehnt; die Aufgabe steht danach in `endzustand`.
    #[error("Broker lehnt ab: {:?} ({})", .fehler.code, .fehler.detail)]
    Abgelehnt {
        fehler: BrokerFehler,
        endzustand: TaskState,
    },
    /// Broker verloren; die Aufgabe steht danach in `RECOVERY_REQUIRED`.
    #[error("Broker verloren: {0}")]
    BrokerVerloren(String),
    /// Fehler des Brokers ausserhalb eines Laufs (Verbinden, Abgleich, Freigaben).
    #[error("Broker: {0}")]
    Broker(SandboxFehler),
    /// Der Broker widerspricht sich selbst (Befund, Position).
    #[error("Broker widerspricht sich: {0}")]
    Protokoll(String),
    /// Journal und Event Store passen nicht zusammen; nur eine Freigabe hilft weiter.
    #[error("Integritaet des Broker-Journals: {0}")]
    Integritaet(String),
    /// Freigabe fehlt, passt nicht oder ist abgelaufen.
    #[error("Freigabe: {0}")]
    Freigabe(String),
    /// Eine GCC-Kette ist gescheitert (Schritt-, Datei- oder Sondenfehler); die Aufgabe steht
    /// danach in `endzustand`. Eine neue Freigabe ist noetig, es gibt keinen automatischen Neuversuch.
    #[error("GCC-Kette gescheitert ({endzustand:?}): {grund}")]
    Kette {
        grund: String,
        endzustand: TaskState,
    },
}

fn ende_text(e: Ende) -> &'static str {
    match e {
        Ende::Normal => "normal",
        Ende::Wandzeit => "wandzeit",
        Ende::Cpuzeit => "cpuzeit",
        Ende::Abbruch => "abbruch",
        Ende::Fehler => "fehler",
        Ende::Platte => "platte",
    }
}

fn abbruch_text(a: Abbruch) -> &'static str {
    match a {
        Abbruch::Keiner => "keiner",
        Abbruch::Auftrag => "auftrag",
        Abbruch::Verbindung => "verbindung",
        Abbruch::Beenden => "beenden",
    }
}

pub(crate) fn grenzen_wert(g: &Option<Grenzen>) -> Value {
    grenzen_json(g)
}

fn grenzen_json(g: &Option<Grenzen>) -> Value {
    match g {
        None => Value::Null,
        Some(g) => json!({
            "wandzeit_ms": g.wandzeit_ms, "cpu_ms": g.cpu_ms, "prozesse": g.prozesse,
            "speicher_prozess_mb": g.speicher_prozess_mb, "speicher_job_mb": g.speicher_job_mb,
        }),
    }
}

fn mit_job(job: &JobId, mut p: Value) -> Value {
    if let Value::Object(m) = &mut p {
        m.insert("job_id".into(), json!(job.as_str()));
    }
    p
}

fn grund(reason: String) -> TransitionInput {
    TransitionInput {
        reason,
        ..Default::default()
    }
}

/// Ereignisse (Art, Inhalt), die zusammen mit einem Anker in derselben Transaktion entstehen.
pub(crate) type Zusatz = Vec<(&'static str, Value)>;

/// Uebergang und Zusatzereignisse nach dem Ende eines Auftrags (in der Transaktion des Ankers).
pub(crate) type Abschluss = (Option<(TaskState, String)>, Zusatz);

pub(crate) struct Ablauf<'a> {
    pub(crate) tm: &'a mut TaskManager,
    pub(crate) task: &'a str,
    pub(crate) job: JobId,
    pub(crate) anker: AnkerStand,
}

impl Ablauf<'_> {
    pub(crate) fn ereignis(&mut self, art: &str, p: Value) -> Result<(), HarnessFehler> {
        self.tm.record(
            self.task,
            &format!("sandbox.{art}"),
            mit_job(&self.job, p),
            &Principal::System,
        )?;
        Ok(())
    }

    /// Neue Journalzeilen des eigenen Auftrags pruefen und zusammen mit `art`/`p`, `zusatz` und
    /// einem optionalen Uebergang verankern.
    pub(crate) fn verankern(
        &mut self,
        dienst: &mut dyn SandboxDienst,
        art: &str,
        p: Value,
        nach: Option<(TaskState, String)>,
        zusatz: Zusatz,
    ) -> Result<(), HarnessFehler> {
        let task = self.task;
        let job = self.job.clone();
        let kind = format!("sandbox.{art}");
        let payload = mit_job(&job, p);
        let basis = self.anker.position();
        let broker_id = self.anker.broker_id.clone();
        let v = Verankerung {
            basis: &basis,
            broker_id: &broker_id,
            laufend: Some(&job),
            neustart: false,
            grund: art,
        };
        let r = verankern(self.tm, dienst, v, |t| {
            t.record(task, &kind, payload, &Principal::System)?;
            for (k, p) in zusatz {
                t.record(task, k, p, &Principal::System)?;
            }
            if let Some((to, reason)) = nach {
                t.transition(task, to, grund(reason), &Principal::System)?;
            }
            Ok(())
        })?;
        match r {
            Ok(a) => {
                self.anker = a;
                Ok(())
            }
            Err(text) => Err(self.integritaet(&text)),
        }
    }

    /// Eine Journalzeile passt nicht zum eigenen Lauf: festhalten, RECOVERY_REQUIRED, kein
    /// neuer Anker (jeder weitere Lauf wird abgelehnt, bis ein Abgleich mit Freigabe erfolgt).
    pub(crate) fn integritaet(&mut self, text: &str) -> HarnessFehler {
        let task = self.task;
        let job = self.job.clone();
        let r = self.tm.atomic(|t| {
            t.record_system(
                "sandbox.integritaet",
                json!({ "grund": text, "job_id": job.as_str(), "task_id": task }),
                &Principal::System,
            )?;
            if t.get(task)?.state == TaskState::Running {
                t.transition(
                    task,
                    TaskState::RecoveryRequired,
                    grund(format!("Integritaet des Broker-Journals: {text}")),
                    &Principal::System,
                )?;
            }
            Ok(())
        });
        match r {
            Ok(()) => HarnessFehler::Integritaet(text.to_owned()),
            Err(e) => e.into(),
        }
    }

    /// Broker verloren: Ereignis, RECOVERY_REQUIRED, Fehler.
    pub(crate) fn verloren(&mut self, phase: &str, e: &SandboxFehler) -> HarnessFehler {
        let text = e.to_string();
        let task = self.task;
        let job = self.job.clone();
        let r = self.tm.atomic(|t| {
            t.record(
                task,
                "sandbox.broker_verloren",
                mit_job(&job, json!({ "phase": phase, "fehler": text })),
                &Principal::System,
            )?;
            if t.get(task)?.state == TaskState::Running {
                t.transition(
                    task,
                    TaskState::RecoveryRequired,
                    grund(format!(
                        "Sandbox-Broker verloren ({phase}); Auftrag {job} nicht wiederholen"
                    )),
                    &Principal::System,
                )?;
            }
            Ok(())
        });
        match r {
            Ok(()) => HarnessFehler::BrokerVerloren(text),
            Err(f) => f.into(),
        }
    }
}

/// Zielzustand, wenn der Broker einen Start ablehnt (ohne die Verbindung zu trennen).
pub(crate) fn ablehnung_ziel(code: FehlerCode) -> TaskState {
    if matches!(
        code,
        FehlerCode::Busy | FehlerCode::Recovery | FehlerCode::Modus | FehlerCode::Integritaet
    ) {
        TaskState::Blocked
    } else {
        TaskState::Failed
    }
}

/// Inhalt des Ereignisses `sandbox.beendet`.
pub(crate) fn beendet_json(e: &Ergebnis) -> Value {
    json!({
        "ende": ende_text(e.ende),
        "abbruch": abbruch_text(e.abbruch),
        "exit_code": e.exit_code,
        "wall_ms": e.wall_ms,
        "user_ms": e.user_ms,
        "kernel_ms": e.kernel_ms,
        "prozesse_gesamt": e.prozesse_gesamt,
        "cpu_grenze": e.cpu_grenze,
        "prozess_grenze": e.prozess_grenze,
        "speicher_grenze": e.speicher_grenze,
        "alle_beendet": e.alle_beendet,
        "ausgabe_erzeugt": e.ausgabe_erzeugt,
        "ausgabe_gespeichert": e.ausgabe_gespeichert,
        "ausgabe_gekuerzt": e.ausgabe_gekuerzt,
        "ausgabe_sha256": e.ausgabe_sha256.as_str(),
    })
}

pub(crate) fn ende_name(e: Ende) -> &'static str {
    ende_text(e)
}

/// Welche Operation des Brokers einen Auftrag startet.
#[derive(Clone, Copy)]
pub(crate) enum Startart<'a> {
    /// Programm der Allowlist; mit Umgebungswerten nur als Schritt der Rust-Kette (ADR-046).
    Programm(&'a StartAuftrag, Option<&'a RustUmgebung>),
    /// Skript im Profil `shell` (ADR-048).
    Shell(&'a ShellAuftrag),
}

/// Ein Auftrag von `start` bis `release` mit Ankern (gemeinsam fuer Einzellauf, GCC- und Rust-Kette).
/// `ab.job` muss die `job_id` des Auftrags sein; `sandbox.angefordert` hat der Aufrufer bereits festgehalten.
/// Lehnt der Broker ab, geht die Aufgabe nach `BLOCKED`/`FAILED` (mit `bei_ablehnung` in derselben
/// Transaktion). Nach dem Ende entscheidet `bei_ende(ergebnis, ausgabe, abgebrochen)` ueber Uebergang und
/// Zusatzereignisse. Rueckgabe: Ergebnis, Ausgabe, abgebrochen.
pub(crate) fn auftrag_ausfuehren(
    ab: &mut Ablauf<'_>,
    dienst: &mut dyn SandboxDienst,
    auftrag: Startart<'_>,
    max_dauer: Duration,
    abbruch: &AtomicBool,
    bei_ablehnung: &dyn Fn(&BrokerFehler, TaskState) -> Zusatz,
    bei_ende: &dyn Fn(&Ergebnis, &Ausgabe, bool) -> Abschluss,
) -> Result<(Ergebnis, Ausgabe, bool), HarnessFehler> {
    let job = ab.job.clone();
    // Start
    let gestartet = match auftrag {
        Startart::Programm(a, None) => dienst.start(a),
        Startart::Programm(a, Some(u)) => dienst.start_rust(a, u),
        Startart::Shell(a) => dienst.start_shell(a),
    };
    match gestartet {
        Ok(r) if r.zustand == Zustand::Laeuft => {
            ab.verankern(dienst, "gestartet", json!({}), None, Vec::new())?;
        }
        Ok(r) => {
            let e = SandboxFehler::Lokal(format!("Start meldet {:?}", r.zustand));
            return Err(ab.verloren("start", &e));
        }
        Err(SandboxFehler::Broker(f)) if !f.code.trennt() => {
            let ziel = ablehnung_ziel(f.code);
            let zusatz = bei_ablehnung(&f, ziel);
            ab.verankern(
                dienst,
                "abgelehnt",
                json!({ "code": format!("{:?}", f.code), "detail": f.detail, "win32": f.win32 }),
                Some((ziel, format!("Broker lehnt den Start ab: {:?}", f.code))),
                zusatz,
            )?;
            return Err(HarnessFehler::Abgelehnt {
                fehler: f,
                endzustand: ziel,
            });
        }
        // Frist, Verlust, Protokollfehler, trennende Codes: ob der Auftrag laeuft, ist unklar
        Err(e) => return Err(ab.verloren("start", &e)),
    }

    // Warten
    let beginn = Instant::now();
    let mut abgebrochen = false;
    let ergebnis = loop {
        let frist_um = beginn.elapsed() >= max_dauer;
        if !abgebrochen && (abbruch.load(Ordering::SeqCst) || frist_um) {
            abgebrochen = true;
            let g = if frist_um { "harness_frist" } else { "harness" };
            ab.ereignis("abbruch_angefordert", json!({ "grund": g }))?;
            if let Err(e) = dienst.cancel(&job) {
                // E_STATE: der Auftrag ist gerade von selbst zu Ende gegangen
                if e.broker_code() != Some(FehlerCode::State) {
                    return Err(ab.verloren("cancel", &e));
                }
            }
        }
        match dienst.wait(&job, MAX_WARTEN_MS.min(5000)) {
            Ok(ZustandErgebnis {
                zustand: Zustand::Beendet,
                ergebnis: Some(e),
                ..
            }) => break e,
            Ok(_) => {}
            Err(e) => return Err(ab.verloren("wait", &e)),
        }
    };

    // Ausgabe und Freigabe des Slots
    let ausgabe = match dienst.ausgabe(&job) {
        Ok(a) => a,
        Err(e) => return Err(ab.verloren("output", &e)),
    };
    if let Err(e) = dienst.release(&job) {
        return Err(ab.verloren("release", &e));
    }
    let (nach, zusatz) = bei_ende(&ergebnis, &ausgabe, abgebrochen);
    ab.verankern(dienst, "beendet", beendet_json(&ergebnis), nach, zusatz)?;
    Ok((ergebnis, ausgabe, abgebrochen))
}

/// Vorbedingungen eines Laufs: `READY`, Freigabe des READY-Uebergangs, Broker abgeglichen,
/// alle verlangten Garantien `ENFORCED` (B-2, ADR-016). Scheitert eine Vorbedingung, aendert
/// sich nichts: kein Ereignis, kein Uebergang, kein Auftrag an den Broker (fail closed).
pub(crate) fn lauf_vorpruefen(
    tm: &TaskManager,
    task_id: &str,
    dienst: &dyn SandboxDienst,
    verlangt: &[Garantie],
) -> Result<(i64, AnkerStand, Garantien), HarnessFehler> {
    // ADR-049: eine Ziehung aus der Freigabe der Shell traegt nur Kommandos ([`crate::shelllauf`])
    if tm.ready_shell_draw(task_id)?.is_some() {
        return Err(HarnessFehler::NichtZulaessig(
            "die Freigabe der Shell gilt nur fuer Kommandos im Profil shell".into(),
        ));
    }
    let g = dienst.garantien();
    let (approval, anker) = vorpruefen_mit(tm, task_id, dienst, &g, verlangt)?;
    Ok((approval, anker, g))
}

/// Wie [`lauf_vorpruefen`], mit der Garantietabelle des verlangten Profils.
pub(crate) fn vorpruefen_mit(
    tm: &TaskManager,
    task_id: &str,
    dienst: &dyn SandboxDienst,
    g: &Garantien,
    verlangt: &[Garantie],
) -> Result<(i64, AnkerStand), HarnessFehler> {
    let task = tm.get(task_id)?;
    if task.state != TaskState::Ready {
        return Err(HarnessFehler::NichtZulaessig(format!(
            "Aufgabe {task_id} ist {}, nicht READY",
            task.state
        )));
    }
    let Some(approval) = tm.ready_approval(task_id)? else {
        return Err(HarnessFehler::NichtZulaessig(
            "keine Freigabe fuer den aktuellen READY-Zustand".into(),
        ));
    };
    // S3-1: nur gegen einen abgeglichenen Broker (Anker = aktuelle Position)
    let anker = anker_lesen(tm)?;
    let abgeglichen = match (&anker, dienst.position()) {
        (Some(a), Some(p)) => a.position() == p,
        _ => false,
    };
    let Some(anker) = anker.filter(|_| abgeglichen) else {
        return Err(HarnessFehler::NichtZulaessig(
            "Journal des Brokers nicht abgeglichen: zuerst verbinden".into(),
        ));
    };
    // B-2: Garantien der Gegenstelle (F-2)
    if let Err(fehlend) = garantien::pruefen(g, verlangt) {
        return Err(HarnessFehler::NichtZulaessig(format!(
            "Garantien nicht erfuellt (Broker {}/psb {}, Tabelle {}): {fehlend}",
            g.broker, g.proto, g.tabelle_version
        )));
    }
    Ok((approval, anker))
}

pub(crate) fn warten_text(w: Warten) -> &'static str {
    match w {
        Warten::Hauptprozess => "hauptprozess",
        Warten::Job => "job",
    }
}

/// Fuehrt einen Lauf fuer eine Aufgabe im Zustand `READY` aus.
pub fn im_sandbox_ausfuehren(
    tm: &mut TaskManager,
    task_id: &str,
    dienst: &mut dyn SandboxDienst,
    lauf: &Lauf,
    broker: &BrokerInfo,
    abbruch: &AtomicBool,
) -> Result<LaufBericht, HarnessFehler> {
    // AP 4.E-1: eine Ziehung aus einer Pruefplan-Freigabe traegt nur GCC-Ketten; AP 4.E-b: ein
    // Testlauf aus einer Ziehung laeuft nur ueber `prueflauf` (Pruefling derselben Ziehung)
    if tm.ready_draw(task_id)?.is_some() || tm.ready_test_draw(task_id)?.is_some() {
        return Err(HarnessFehler::NichtZulaessig(
            "Pruefplan-Freigaben gelten nur fuer GCC-Ketten und ihre Testlaeufe (AP 4.E)".into(),
        ));
    }
    // AP 4.E-b, B-1: der Pruefling laeuft nur ueber eine Testziehung (an den SHA-256 gebunden),
    // nie ueber eine Einzelfreigabe (sonst liefe eine aeltere Datei ohne Bindung)
    if lauf.programm.as_str() == crate::pruefplan::PRUEFLING {
        return Err(HarnessFehler::NichtZulaessig(format!(
            "{} startet nur als Testlauf aus einer Pruefplan-Ziehung (AP 4.E-b)",
            crate::pruefplan::PRUEFLING
        )));
    }
    lauf_mit_freigabe(tm, task_id, dienst, lauf, broker, abbruch, MINDESTGARANTIEN)
}

/// AP 4.E-b: Startet den Pruefling (Allowlist-Eintrag [`crate::pruefplan::PRUEFLING`]) fuer einen
/// Test-Task, der ueber eine Testziehung `READY` ist (WT-1 bis WT-6 in `proxy-tasks`), mit den
/// Garantien [`crate::pruefling::PRUEFLING_GARANTIEN`] (WT-7). Die Bindung an das Programm der
/// Ziehung (WT-5) prueft der Aufrufer (`prueflauf`) unmittelbar davor.
pub(crate) fn pruefling_starten(
    tm: &mut TaskManager,
    task_id: &str,
    dienst: &mut dyn SandboxDienst,
    lauf: &Lauf,
    broker: &BrokerInfo,
    abbruch: &AtomicBool,
) -> Result<LaufBericht, HarnessFehler> {
    if tm.ready_test_draw(task_id)?.is_none() {
        return Err(HarnessFehler::NichtZulaessig(format!(
            "{task_id} ist nicht ueber eine Testziehung READY"
        )));
    }
    if lauf.programm.as_str() != crate::pruefplan::PRUEFLING {
        return Err(HarnessFehler::NichtZulaessig(format!(
            "ein Testlauf startet nur {}",
            crate::pruefplan::PRUEFLING
        )));
    }
    lauf_mit_freigabe(
        tm,
        task_id,
        dienst,
        lauf,
        broker,
        abbruch,
        crate::pruefling::PRUEFLING_GARANTIEN,
    )
}

fn lauf_mit_freigabe(
    tm: &mut TaskManager,
    task_id: &str,
    dienst: &mut dyn SandboxDienst,
    lauf: &Lauf,
    broker: &BrokerInfo,
    abbruch: &AtomicBool,
    verlangt: &[Garantie],
) -> Result<LaufBericht, HarnessFehler> {
    let (approval, anker, g) = lauf_vorpruefen(tm, task_id, dienst, verlangt)?;
    let auftrag = StartAuftrag {
        job_id: lauf.job_id.clone(),
        approval_id: approval.to_string(),
        programm: lauf.programm.clone(),
        argv: lauf.argv.clone(),
        grenzen: lauf.grenzen.clone(),
        warten: lauf.warten,
        kette_id: None,
    };
    // Absicht und RUNNING in einer Transaktion (S3-1, Korrektur 1)
    tm.atomic(|t| {
        t.record(
            task_id,
            "sandbox.angefordert",
            json!({
                "job_id": lauf.job_id.as_str(),
                "approval_id": approval.to_string(),
                "programm": lauf.programm.as_str(),
                "argv": lauf.argv,
                "grenzen": grenzen_json(&lauf.grenzen),
                "warten": warten_text(lauf.warten),
                "broker": broker.version,
                "konfig_sha256": broker.konfig_sha256,
                "garantien": g.nachweis(verlangt),
            }),
            &Principal::System,
        )?;
        t.transition(
            task_id,
            TaskState::Running,
            grund(format!("Sandbox-Lauf {} gestartet", lauf.job_id)),
            &Principal::System,
        )?;
        Ok(())
    })?;
    let mut ab = Ablauf {
        tm,
        task: task_id,
        job: lauf.job_id.clone(),
        anker,
    };
    let job = lauf.job_id.clone();
    let (ergebnis, ausgabe, abgebrochen) = auftrag_ausfuehren(
        &mut ab,
        dienst,
        Startart::Programm(&auftrag, None),
        lauf.max_dauer,
        abbruch,
        &|_, _| Vec::new(),
        &|e, _, abgebrochen| {
            let ziel = if abgebrochen {
                TaskState::Cancelled
            } else {
                TaskState::Validating
            };
            (
                Some((
                    ziel,
                    format!(
                        "Sandbox-Lauf {} beendet: {} (Exit 0x{:08X})",
                        job,
                        ende_text(e.ende),
                        e.exit_code
                    ),
                )),
                Vec::new(),
            )
        },
    )?;
    let endzustand = if abgebrochen {
        TaskState::Cancelled
    } else {
        TaskState::Validating
    };
    Ok(LaufBericht {
        job_id: lauf.job_id.clone(),
        ergebnis,
        ausgabe,
        endzustand,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::abgleich::anker_lesen;
    use crate::testbroker::TestBroker;
    use proxy_store::Store;

    pub(crate) fn manager() -> (tempfile::TempDir, TaskManager) {
        let d = tempfile::tempdir().expect("tempdir");
        let s = Store::open(&d.path().join("t.db")).expect("store");
        (d, TaskManager::new(s).expect("tm"))
    }

    pub(crate) fn mensch() -> Principal {
        Principal::User("mensch".into())
    }

    pub(crate) fn bis_ready(m: &mut TaskManager, id: &str) -> i64 {
        let sys = Principal::System;
        m.create(id, "lauf", None, &[], &sys).expect("create");
        for s in [
            TaskState::Analyzing,
            TaskState::Planning,
            TaskState::AwaitingApproval,
        ] {
            m.transition(id, s, grund("t".into()), &sys)
                .expect("transition");
        }
        let a = m.request_approval(id, "lauf", &sys).expect("request");
        m.decide(a.id, true, &mensch()).expect("grant");
        m.transition(
            id,
            TaskState::Ready,
            TransitionInput {
                reason: "frei".into(),
                approval_id: Some(a.id),
                ..Default::default()
            },
            &sys,
        )
        .expect("ready");
        a.id
    }

    /// Broker ohne Journal, Genesis mit menschlicher Freigabe, abgeglichen.
    pub(crate) fn bereiter_broker(tm: &mut TaskManager) -> TestBroker {
        crate::testbroker::bereit(tm, &mensch())
    }

    pub(crate) fn lauf_mit(job: &str) -> Lauf {
        Lauf {
            job_id: JobId::neu(job).expect("ok"),
            programm: Programmname::neu("hallo").expect("ok"),
            argv: vec!["echo".into(), "Hallo".into()],
            grenzen: None,
            warten: Warten::Hauptprozess,
            max_dauer: Duration::from_secs(60),
        }
    }

    pub(crate) const JOB: &str = "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f";

    fn lauf() -> Lauf {
        lauf_mit(JOB)
    }

    pub(crate) fn info() -> BrokerInfo {
        BrokerInfo {
            version: "0.4.0".into(),
            konfig_sha256: crate::testbroker::KONFIG.into(),
        }
    }

    pub(crate) fn arten(tm: &TaskManager, id: &str) -> Vec<String> {
        tm.store()
            .task_events(id)
            .expect("events")
            .into_iter()
            .map(|e| e.kind)
            .filter(|k| k.starts_with("sandbox."))
            .collect()
    }

    pub(crate) fn anker_ist_position(tm: &TaskManager, b: &TestBroker) -> bool {
        anker_lesen(tm).expect("anker").map(|a| a.position()) == b.position()
    }

    #[test]
    fn normaler_lauf_endet_in_validating() {
        let (_d, mut tm) = manager();
        let mut b = bereiter_broker(&mut tm);
        let approval = bis_ready(&mut tm, "a");
        b.waits_bis_ende = 2;
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "a",
            &mut b,
            &lauf(),
            &info(),
            &AtomicBool::new(false),
        )
        .expect("lauf");
        assert_eq!(r.endzustand, TaskState::Validating);
        assert_eq!(r.ausgabe.daten, b"Hallo");
        assert_eq!(tm.get("a").expect("task").state, TaskState::Validating);
        assert_eq!(
            arten(&tm, "a"),
            [
                "sandbox.angefordert",
                "sandbox.gestartet",
                "sandbox.beendet"
            ]
        );
        // Die Freigabe der Aufgabe steht in der start-Zeile des Journals
        assert!(b
            .zeilen
            .iter()
            .any(|z| z.contains(&format!("\"approval_id\":\"{approval}\""))
                && z.contains("\"art\":\"start\"")));
        // Anker = Ende des Journals (genesis, oeffnen, start, ende, release)
        assert!(anker_ist_position(&tm, &b));
        assert_eq!(anker_lesen(&tm).expect("anker").expect("da").n, 5);
        assert!(tm.projection_matches_events().expect("rebuild"));
        assert!(tm.store().verify_chain().is_ok());
    }

    /// AP 4.E-b, B-1: Auch mit menschlicher Einzelfreigabe startet der Prüfling nicht; er läuft
    /// nur als Testlauf aus einer Prüfplan-Ziehung (gebunden an den SHA-256 der Kette).
    #[test]
    fn pruefling_nicht_ueber_einzelfreigabe() {
        let (_d, mut tm) = manager();
        let mut b = bereiter_broker(&mut tm);
        b.programme.push(crate::pruefplan::PRUEFLING.into());
        bis_ready(&mut tm, "a");
        let mut l = lauf();
        l.programm = Programmname::neu(crate::pruefplan::PRUEFLING).expect("name");
        let e = im_sandbox_ausfuehren(&mut tm, "a", &mut b, &l, &info(), &AtomicBool::new(false))
            .expect_err("abgelehnt");
        assert!(e.to_string().contains("nur als Testlauf"), "{e}");
        assert_eq!(tm.get("a").expect("task").state, TaskState::Ready);
        assert_eq!(b.starts, 0);
        assert!(arten(&tm, "a").is_empty());
    }

    #[test]
    fn nur_aus_ready_nur_einmal_nur_abgeglichen() {
        let (_d, mut tm) = manager();
        // ohne Abgleich (kein hello, kein Anker): kein Lauf, kein Ereignis
        bis_ready(&mut tm, "z");
        let mut roh = TestBroker::neu(None);
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "z",
            &mut roh,
            &lauf(),
            &info(),
            &AtomicBool::new(false),
        );
        assert!(matches!(r, Err(HarnessFehler::NichtZulaessig(_))));
        assert!(arten(&tm, "z").is_empty());
        let mut b = bereiter_broker(&mut tm);
        tm.create("b", "x", None, &[], &Principal::System)
            .expect("create");
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "b",
            &mut b,
            &lauf(),
            &info(),
            &AtomicBool::new(false),
        );
        assert!(matches!(r, Err(HarnessFehler::NichtZulaessig(_))));
        assert!(arten(&tm, "b").is_empty());
        bis_ready(&mut tm, "c");
        im_sandbox_ausfuehren(
            &mut tm,
            "c",
            &mut b,
            &lauf(),
            &info(),
            &AtomicBool::new(false),
        )
        .expect("erster Lauf");
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "c",
            &mut b,
            &lauf(),
            &info(),
            &AtomicBool::new(false),
        );
        assert!(matches!(r, Err(HarnessFehler::NichtZulaessig(_))));
    }

    fn angefordert(tm: &TaskManager, id: &str) -> Vec<Value> {
        tm.store()
            .task_events(id)
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == "sandbox.angefordert")
            .map(|e| serde_json::from_str(&e.payload).expect("json"))
            .collect()
    }

    /// B-2 T-4: Fehlt eine Mindestgarantie oder kennt die Tabelle die Broker-Version nicht, lehnt
    /// das Gate vor jedem Zustandswechsel ab: Aufgabe bleibt READY, kein Ereignis, kein Auftrag
    /// an den Broker. Mit voller Tabelle laeuft derselbe Auftrag, und `sandbox.angefordert`
    /// traegt den Nachweis (F-3).
    #[test]
    fn t4_gate_lehnt_ohne_mindestgarantie_ab() {
        use crate::garantien::{Status, BACKEND_WINDOWS};
        let (_d, mut tm) = manager();
        let mut b = bereiter_broker(&mut tm);
        bis_ready(&mut tm, "g");
        let voll = b.garantien();
        assert_eq!(voll.tabelle_version, 1);
        let zeilen = b.zeilen.len();
        for (g, erwartet) in [
            (
                voll.clone()
                    .mit_status(Garantie::SpeicherJob, Status::NotSupported, Some("Test")),
                "Garantie SpeicherJob: NOT_SUPPORTED (Test)",
            ),
            (
                garantien::garantien(BACKEND_WINDOWS, 3, "9.9.9"),
                "Tabelle kennt Broker 9.9.9/psb 3 nicht",
            ),
            (
                garantien::garantien(garantien::BACKEND_KEINS, 3, "0.7.0"),
                "NOT_SUPPORTED (kein Backend)",
            ),
        ] {
            b.garantien = Some(g);
            let r = im_sandbox_ausfuehren(
                &mut tm,
                "g",
                &mut b,
                &lauf(),
                &info(),
                &AtomicBool::new(false),
            );
            match r {
                Err(HarnessFehler::NichtZulaessig(t)) => assert!(t.contains(erwartet), "{t}"),
                x => panic!("{x:?}"),
            }
            assert_eq!(tm.get("g").expect("task").state, TaskState::Ready);
            assert!(arten(&tm, "g").is_empty());
            assert_eq!(b.starts, 0);
            assert_eq!(b.zeilen.len(), zeilen);
        }
        // Tabelle passt: derselbe Auftrag laeuft
        b.garantien = None;
        im_sandbox_ausfuehren(
            &mut tm,
            "g",
            &mut b,
            &lauf(),
            &info(),
            &AtomicBool::new(false),
        )
        .expect("lauf");
        assert_eq!(b.starts, 1);
        let p = angefordert(&tm, "g");
        assert_eq!(p.len(), 1);
        assert_eq!(p[0]["garantien"], voll.nachweis(MINDESTGARANTIEN));
        assert_eq!(p[0]["garantien"]["tabelle_version"], 1);
        assert_eq!(p[0]["garantien"]["broker"], "0.7.0");
        assert_eq!(p[0]["garantien"]["sha256"], voll.sha256.as_str());
    }

    /// B-2: Der echte Client ist ohne `hello` fail closed (alles NOT_SUPPORTED), nach `hello`
    /// gilt die Tabelle des Backends dieses Rechners (Linux und macOS: kein Backend).
    #[test]
    fn garantien_des_clients() {
        let mut c = Client::neu(crate::client::tests::Attrappe::neu(&[&String::from_utf8(
            std::fs::read(
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../broker/protocol/beispiele/antworten/gueltig/hello__bereit.json"),
            )
            .expect("Beispiel"),
        )
        .expect("utf8")]));
        let g = SandboxDienst::garantien(&c);
        assert_eq!(g.tabelle_version, 0);
        assert!(garantien::pruefen(&g, MINDESTGARANTIEN)
            .expect_err("ohne hello")
            .contains("nicht verbunden"));
        c.hello("00", None).expect("hello");
        let g = SandboxDienst::garantien(&c);
        assert_eq!((g.proto, g.broker.as_str()), (3, "0.7.0"));
        if cfg!(windows) {
            assert_eq!(g.tabelle_version, 1);
            assert_eq!(garantien::pruefen(&g, MINDESTGARANTIEN), Ok(()));
        } else {
            assert_eq!(g.tabelle_version, 0);
            assert!(garantien::pruefen(&g, MINDESTGARANTIEN)
                .expect_err("kein Backend")
                .contains("kein Backend"));
        }
    }

    #[test]
    fn ablehnungen_werden_verankert() {
        // E_START: der Broker schreibt start, ende (startfehler), release
        let (_d, mut tm) = manager();
        let mut b = bereiter_broker(&mut tm);
        bis_ready(&mut tm, "d");
        b.start_scheitert = true;
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "d",
            &mut b,
            &lauf(),
            &info(),
            &AtomicBool::new(false),
        );
        assert!(matches!(
            r,
            Err(HarnessFehler::Abgelehnt {
                endzustand: TaskState::Failed,
                ..
            })
        ));
        assert_eq!(tm.get("d").expect("task").state, TaskState::Failed);
        assert_eq!(
            arten(&tm, "d"),
            ["sandbox.angefordert", "sandbox.abgelehnt"]
        );
        assert!(anker_ist_position(&tm, &b));
        // E_PATH: keine Zeile, Anker bleibt
        b.start_scheitert = false;
        bis_ready(&mut tm, "e");
        let mut l = lauf_mit("11111111-2222-4333-8444-555555555555");
        l.programm = Programmname::neu("fremd").expect("name");
        let r = im_sandbox_ausfuehren(&mut tm, "e", &mut b, &l, &info(), &AtomicBool::new(false));
        assert!(matches!(
            r,
            Err(HarnessFehler::Abgelehnt {
                endzustand: TaskState::Failed,
                ..
            })
        ));
        assert!(anker_ist_position(&tm, &b));
        // dieselbe job_id ein zweites Mal: E_DUPLICATE
        bis_ready(&mut tm, "f");
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "f",
            &mut b,
            &lauf(),
            &info(),
            &AtomicBool::new(false),
        );
        assert!(matches!(
            r,
            Err(HarnessFehler::Abgelehnt { ref fehler, .. }) if fehler.code == FehlerCode::Duplicate
        ));
        assert!(tm.projection_matches_events().expect("rebuild"));
    }

    #[test]
    fn broker_verloren_fuehrt_zu_recovery() {
        for phase in ["start", "wait", "output", "release"] {
            let (_d, mut tm) = manager();
            let mut b = bereiter_broker(&mut tm);
            bis_ready(&mut tm, "g");
            b.verloren_nach = Some(phase);
            let r = im_sandbox_ausfuehren(
                &mut tm,
                "g",
                &mut b,
                &lauf(),
                &info(),
                &AtomicBool::new(false),
            );
            assert!(
                matches!(r, Err(HarnessFehler::BrokerVerloren(_))),
                "{phase}"
            );
            assert_eq!(
                tm.get("g").expect("task").state,
                TaskState::RecoveryRequired
            );
            assert_eq!(
                arten(&tm, "g").last().map(String::as_str),
                Some("sandbox.broker_verloren")
            );
            // Zeilen nach dem Verlust bleiben unverankert (Abgleich beim naechsten Verbinden)
            let n = anker_lesen(&tm).expect("anker").expect("da").n;
            assert!(n < b.zeilen.len() as u64, "{phase}");
        }
    }

    #[test]
    fn abbruch_und_frist_des_harness() {
        let (_d, mut tm) = manager();
        let mut b = bereiter_broker(&mut tm);
        bis_ready(&mut tm, "h");
        b.waits_bis_ende = 100;
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "h",
            &mut b,
            &lauf(),
            &info(),
            &AtomicBool::new(true),
        )
        .expect("lauf");
        assert_eq!(r.endzustand, TaskState::Cancelled);
        assert_eq!(r.ergebnis.ende, Ende::Abbruch);
        assert_eq!(
            arten(&tm, "h"),
            [
                "sandbox.angefordert",
                "sandbox.gestartet",
                "sandbox.abbruch_angefordert",
                "sandbox.beendet"
            ]
        );
        bis_ready(&mut tm, "i");
        let mut l = lauf_mit("22222222-2222-4333-8444-555555555555");
        l.max_dauer = Duration::ZERO;
        let r = im_sandbox_ausfuehren(&mut tm, "i", &mut b, &l, &info(), &AtomicBool::new(false))
            .expect("lauf");
        assert_eq!(r.endzustand, TaskState::Cancelled);
        let ev = tm.store().task_events("i").expect("events");
        assert!(ev.iter().any(
            |e| e.kind == "sandbox.abbruch_angefordert" && e.payload.contains("harness_frist")
        ));
        assert!(anker_ist_position(&tm, &b));
    }

    #[test]
    fn fremde_journalzeile_im_lauf_ist_integritaet() {
        let (_d, mut tm) = manager();
        let mut b = bereiter_broker(&mut tm);
        bis_ready(&mut tm, "j");
        // Der Broker meldet eine andere approval_id in der start-Zeile als die verbrauchte
        let mut l = lauf();
        l.job_id = JobId::neu("33333333-2222-4333-8444-555555555555").expect("id");
        // Absicht passt nicht: wir faelschen die Zeile nach dem Start
        b.waits_bis_ende = 1;
        struct Faelscher<'a>(&'a mut TestBroker);
        impl SandboxDienst for Faelscher<'_> {
            fn hello(
                &mut self,
                t: &str,
                a: Option<&Anker>,
            ) -> Result<HelloErgebnis, SandboxFehler> {
                self.0.hello(t, a)
            }
            fn position(&self) -> Option<JournalPos> {
                self.0.position()
            }
            fn journal_zeilen(&mut self, ab: u64, bis: u64) -> Result<Vec<String>, SandboxFehler> {
                let mut z = self.0.journal_zeilen(ab, bis)?;
                for x in &mut z {
                    *x = x.replace("\"programm\":\"hallo\"", "\"programm\":\"boese\"");
                }
                Ok(z)
            }
            fn abgleich_ende(&mut self, z: &JournalPos) -> Result<ModusErgebnis, SandboxFehler> {
                self.0.abgleich_ende(z)
            }
            fn integritaet_melden(
                &mut self,
                s: &Sha256Hex,
            ) -> Result<ModusErgebnis, SandboxFehler> {
                self.0.integritaet_melden(s)
            }
            fn journal_anlegen(&mut self, b: &Bindung) -> Result<ModusErgebnis, SandboxFehler> {
                self.0.journal_anlegen(b)
            }
            fn integritaet_aufheben(
                &mut self,
                b: &Bindung,
            ) -> Result<ModusErgebnis, SandboxFehler> {
                self.0.integritaet_aufheben(b)
            }
            fn recover(
                &mut self,
                j: &JobId,
                g: &str,
                b: &Bindung,
            ) -> Result<RecoverErgebnis, SandboxFehler> {
                self.0.recover(j, g, b)
            }
            fn start(&mut self, a: &StartAuftrag) -> Result<ZustandErgebnis, SandboxFehler> {
                self.0.start(a)
            }
            fn wait(&mut self, j: &JobId, t: u32) -> Result<ZustandErgebnis, SandboxFehler> {
                self.0.wait(j, t)
            }
            fn cancel(&mut self, j: &JobId) -> Result<ZustandErgebnis, SandboxFehler> {
                self.0.cancel(j)
            }
            fn ausgabe(&mut self, j: &JobId) -> Result<Ausgabe, SandboxFehler> {
                self.0.ausgabe(j)
            }
            fn release(&mut self, j: &JobId) -> Result<ZustandErgebnis, SandboxFehler> {
                self.0.release(j)
            }
            fn kette_oeffnen(&mut self, k: &JobId) -> Result<(), SandboxFehler> {
                self.0.kette_oeffnen(k)
            }
            fn datei_schreiben(
                &mut self,
                k: &JobId,
                n: &str,
                d: &[u8],
            ) -> Result<(), SandboxFehler> {
                self.0.datei_schreiben(k, n, d)
            }
            fn datei_lesen(
                &mut self,
                k: &JobId,
                n: &str,
            ) -> Result<(Vec<u8>, Sha256Hex), SandboxFehler> {
                self.0.datei_lesen(k, n)
            }
            fn kette_schliessen(&mut self, k: &JobId) -> Result<(), SandboxFehler> {
                self.0.kette_schliessen(k)
            }
            fn garantien(&self) -> Garantien {
                self.0.garantien()
            }
        }
        let vorher = anker_lesen(&tm).expect("anker");
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "j",
            &mut Faelscher(&mut b),
            &l,
            &info(),
            &AtomicBool::new(false),
        );
        assert!(matches!(r, Err(HarnessFehler::Integritaet(_))), "{r:?}");
        assert_eq!(
            tm.get("j").expect("task").state,
            TaskState::RecoveryRequired
        );
        assert_eq!(anker_lesen(&tm).expect("anker"), vorher, "kein neuer Anker");
        // weiterer Lauf abgelehnt (Anker != Position)
        bis_ready(&mut tm, "k");
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "k",
            &mut b,
            &lauf_mit("44444444-2222-4333-8444-555555555555"),
            &info(),
            &AtomicBool::new(false),
        );
        assert!(matches!(r, Err(HarnessFehler::NichtZulaessig(_))));
    }
}
