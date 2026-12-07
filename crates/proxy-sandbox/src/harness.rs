//! Anbindung des Sandbox-Brokers an den Task-Manager (AP 3, Paket 3, Schritt 3.6).
//!
//! Ein Lauf ist nur fuer eine Aufgabe im Zustand `READY` moeglich, und nur mit genau der Freigabe,
//! die der letzte Uebergang nach `READY` verbraucht hat. Jeder Schritt steht als Ereignis
//! `sandbox.*` im Event Store; der Zustand der Aufgabe aendert sich nur ueber die Uebergangstabelle:
//!
//! | Lage | Ereignisse | Zustand danach |
//! |---|---|---|
//! | Auftrag lief bis zum Ende | angefordert, gestartet, beendet | `VALIDATING` |
//! | Abbruch durch das Harness | ... abbruch_angefordert, beendet | `CANCELLED` |
//! | Broker lehnt ab: `BUSY`, `E_RECOVERY` | angefordert, abgelehnt | `BLOCKED` |
//! | Broker lehnt ab: andere Codes | angefordert, abgelehnt | `FAILED` |
//! | Broker verloren, Frist, Protokollfehler | ..., broker_verloren | `RECOVERY_REQUIRED` |
//!
//! Ob das Ergebnis fachlich gut ist (Exit-Code, Grenzen), entscheidet die Validierung danach,
//! nicht dieser Schritt. Ein Auftrag wird nie automatisch wiederholt.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use proxy_tasks::{Principal, TaskError, TaskManager, TaskState, TransitionInput};
use serde_json::{json, Value};

use crate::client::{Ausgabe, Client, SandboxFehler, Transport};
use crate::protokoll::{
    Abbruch, BrokerFehler, Ende, Ergebnis, FehlerCode, Grenzen, JobId, Programmname, StartAuftrag,
    Warten, Zustand, ZustandErgebnis, MAX_WARTEN_MS,
};

/// Was das Harness vom Broker braucht (der echte Client oder eine Attrappe in Tests).
pub trait SandboxDienst {
    fn start(&mut self, a: &StartAuftrag) -> Result<ZustandErgebnis, SandboxFehler>;
    fn wait(&mut self, job: &JobId, timeout_ms: u32) -> Result<ZustandErgebnis, SandboxFehler>;
    fn cancel(&mut self, job: &JobId) -> Result<ZustandErgebnis, SandboxFehler>;
    fn ausgabe(&mut self, job: &JobId) -> Result<Ausgabe, SandboxFehler>;
    fn release(&mut self, job: &JobId) -> Result<ZustandErgebnis, SandboxFehler>;
}

impl<T: Transport> SandboxDienst for Client<T> {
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
}

fn ende_text(e: Ende) -> &'static str {
    match e {
        Ende::Normal => "normal",
        Ende::Wandzeit => "wandzeit",
        Ende::Cpuzeit => "cpuzeit",
        Ende::Abbruch => "abbruch",
        Ende::Fehler => "fehler",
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

fn grenzen_json(g: &Option<Grenzen>) -> Value {
    match g {
        None => Value::Null,
        Some(g) => json!({
            "wandzeit_ms": g.wandzeit_ms, "cpu_ms": g.cpu_ms, "prozesse": g.prozesse,
            "speicher_prozess_mb": g.speicher_prozess_mb, "speicher_job_mb": g.speicher_job_mb,
        }),
    }
}

struct Ablauf<'a> {
    tm: &'a mut TaskManager,
    task: &'a str,
    job: &'a JobId,
}

impl Ablauf<'_> {
    fn ereignis(&mut self, art: &str, mut p: Value) -> Result<(), HarnessFehler> {
        if let Value::Object(m) = &mut p {
            m.insert("job_id".into(), json!(self.job.as_str()));
        }
        self.tm
            .record(self.task, &format!("sandbox.{art}"), p, &Principal::System)?;
        Ok(())
    }

    fn nach(&mut self, to: TaskState, grund: String) -> Result<(), HarnessFehler> {
        self.tm.transition(
            self.task,
            to,
            TransitionInput {
                reason: grund,
                ..Default::default()
            },
            &Principal::System,
        )?;
        Ok(())
    }

    /// Broker verloren: Ereignis, RECOVERY_REQUIRED, Fehler.
    fn verloren(&mut self, phase: &str, e: &SandboxFehler) -> HarnessFehler {
        let text = e.to_string();
        let r = self
            .ereignis("broker_verloren", json!({ "phase": phase, "fehler": text }))
            .and_then(|()| {
                self.nach(
                    TaskState::RecoveryRequired,
                    format!(
                        "Sandbox-Broker verloren ({phase}); Auftrag {} nicht wiederholen",
                        self.job
                    ),
                )
            });
        match r {
            Ok(()) => HarnessFehler::BrokerVerloren(text),
            Err(f) => f,
        }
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
    let auftrag = StartAuftrag {
        job_id: lauf.job_id.clone(),
        approval_id: approval.to_string(),
        programm: lauf.programm.clone(),
        argv: lauf.argv.clone(),
        grenzen: lauf.grenzen.clone(),
        warten: lauf.warten,
    };
    let mut ab = Ablauf {
        tm,
        task: task_id,
        job: &lauf.job_id,
    };
    ab.ereignis(
        "angefordert",
        json!({
            "approval_id": approval,
            "programm": lauf.programm.as_str(),
            "argv": lauf.argv,
            "grenzen": grenzen_json(&lauf.grenzen),
            "warten": match lauf.warten { Warten::Hauptprozess => "hauptprozess", Warten::Job => "job" },
            "broker": broker.version,
            "konfig_sha256": broker.konfig_sha256,
        }),
    )?;
    ab.nach(
        TaskState::Running,
        format!("Sandbox-Lauf {} gestartet", lauf.job_id),
    )?;

    // Start
    match dienst.start(&auftrag) {
        Ok(r) if r.zustand == Zustand::Laeuft => ab.ereignis("gestartet", json!({}))?,
        Ok(r) => {
            let e = SandboxFehler::Lokal(format!("Start meldet {:?}", r.zustand));
            return Err(ab.verloren("start", &e));
        }
        Err(SandboxFehler::Broker(f)) if !f.code.trennt() => {
            let ziel = if matches!(f.code, FehlerCode::Busy | FehlerCode::Recovery) {
                TaskState::Blocked
            } else {
                TaskState::Failed
            };
            ab.ereignis(
                "abgelehnt",
                json!({ "code": format!("{:?}", f.code), "detail": f.detail, "win32": f.win32 }),
            )?;
            ab.nach(ziel, format!("Broker lehnt den Start ab: {:?}", f.code))?;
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
        let frist_um = beginn.elapsed() >= lauf.max_dauer;
        if !abgebrochen && (abbruch.load(Ordering::SeqCst) || frist_um) {
            abgebrochen = true;
            let grund = if frist_um { "harness_frist" } else { "harness" };
            ab.ereignis("abbruch_angefordert", json!({ "grund": grund }))?;
            if let Err(e) = dienst.cancel(&lauf.job_id) {
                // E_STATE: der Auftrag ist gerade von selbst zu Ende gegangen
                if e.broker_code() != Some(FehlerCode::State) {
                    return Err(ab.verloren("cancel", &e));
                }
            }
        }
        match dienst.wait(&lauf.job_id, MAX_WARTEN_MS.min(5000)) {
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
    let ausgabe = match dienst.ausgabe(&lauf.job_id) {
        Ok(a) => a,
        Err(e) => return Err(ab.verloren("output", &e)),
    };
    if let Err(e) = dienst.release(&lauf.job_id) {
        return Err(ab.verloren("release", &e));
    }
    ab.ereignis(
        "beendet",
        json!({
            "ende": ende_text(ergebnis.ende),
            "abbruch": abbruch_text(ergebnis.abbruch),
            "exit_code": ergebnis.exit_code,
            "wall_ms": ergebnis.wall_ms,
            "user_ms": ergebnis.user_ms,
            "kernel_ms": ergebnis.kernel_ms,
            "prozesse_gesamt": ergebnis.prozesse_gesamt,
            "cpu_grenze": ergebnis.cpu_grenze,
            "prozess_grenze": ergebnis.prozess_grenze,
            "speicher_grenze": ergebnis.speicher_grenze,
            "alle_beendet": ergebnis.alle_beendet,
            "ausgabe_erzeugt": ergebnis.ausgabe_erzeugt,
            "ausgabe_gespeichert": ergebnis.ausgabe_gespeichert,
            "ausgabe_gekuerzt": ergebnis.ausgabe_gekuerzt,
            "ausgabe_sha256": ergebnis.ausgabe_sha256.as_str(),
        }),
    )?;
    let endzustand = if abgebrochen {
        TaskState::Cancelled
    } else {
        TaskState::Validating
    };
    ab.nach(
        endzustand,
        format!(
            "Sandbox-Lauf {} beendet: {} (Exit 0x{:08X})",
            lauf.job_id,
            ende_text(ergebnis.ende),
            ergebnis.exit_code
        ),
    )?;
    Ok(LaufBericht {
        job_id: lauf.job_id.clone(),
        ergebnis,
        ausgabe,
        endzustand,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protokoll::Sha256Hex;
    use proxy_store::Store;
    use std::collections::VecDeque;

    const JOB: &str = "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f";

    fn manager() -> (tempfile::TempDir, TaskManager) {
        let d = tempfile::tempdir().expect("tempdir");
        let s = Store::open(&d.path().join("t.db")).expect("store");
        (d, TaskManager::new(s).expect("tm"))
    }

    fn bis_ready(m: &mut TaskManager, id: &str) -> i64 {
        let sys = Principal::System;
        m.create(id, "lauf", None, &[], &sys).expect("create");
        for s in [
            TaskState::Analyzing,
            TaskState::Planning,
            TaskState::AwaitingApproval,
        ] {
            m.transition(
                id,
                s,
                TransitionInput {
                    reason: "t".into(),
                    ..Default::default()
                },
                &sys,
            )
            .expect("transition");
        }
        let a = m.request_approval(id, "lauf", &sys).expect("request");
        m.decide(a.id, true, &Principal::User("mensch".into()))
            .expect("grant");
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

    fn ergebnis(ende: Ende) -> Ergebnis {
        Ergebnis {
            ende,
            abbruch: if ende == Ende::Abbruch {
                Abbruch::Auftrag
            } else {
                Abbruch::Keiner
            },
            exit_code: 0,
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
            ausgabe_erzeugt: 5,
            ausgabe_gespeichert: 5,
            ausgabe_gekuerzt: false,
            ausgabe_sha256: Sha256Hex::von_bytes(b"Hallo"),
        }
    }

    #[derive(Default)]
    struct Attrappe {
        start: Option<Result<Zustand, SandboxFehler>>,
        waits: VecDeque<Result<Option<Ende>, SandboxFehler>>,
        gesehene_approval: Option<String>,
        abgebrochen: bool,
        freigegeben: bool,
    }

    fn zustand(z: Zustand, e: Option<Ergebnis>) -> ZustandErgebnis {
        ZustandErgebnis {
            job_id: JobId::neu(JOB).expect("ok"),
            zustand: z,
            ergebnis: e,
        }
    }

    impl SandboxDienst for Attrappe {
        fn start(&mut self, a: &StartAuftrag) -> Result<ZustandErgebnis, SandboxFehler> {
            self.gesehene_approval = Some(a.approval_id.clone());
            match self.start.take().unwrap_or(Ok(Zustand::Laeuft)) {
                Ok(z) => Ok(zustand(z, None)),
                Err(e) => Err(e),
            }
        }
        fn wait(&mut self, _: &JobId, _: u32) -> Result<ZustandErgebnis, SandboxFehler> {
            match self.waits.pop_front().unwrap_or(Ok(None)) {
                Ok(Some(e)) => Ok(zustand(Zustand::Beendet, Some(ergebnis(e)))),
                Ok(None) if self.abgebrochen => {
                    Ok(zustand(Zustand::Beendet, Some(ergebnis(Ende::Abbruch))))
                }
                Ok(None) => Ok(zustand(Zustand::Laeuft, None)),
                Err(e) => Err(e),
            }
        }
        fn cancel(&mut self, _: &JobId) -> Result<ZustandErgebnis, SandboxFehler> {
            self.abgebrochen = true;
            Ok(zustand(Zustand::BrichtAb, None))
        }
        fn ausgabe(&mut self, _: &JobId) -> Result<Ausgabe, SandboxFehler> {
            Ok(Ausgabe {
                daten: b"Hallo".to_vec(),
                gekuerzt: false,
                sha256: Sha256Hex::von_bytes(b"Hallo"),
            })
        }
        fn release(&mut self, _: &JobId) -> Result<ZustandErgebnis, SandboxFehler> {
            self.freigegeben = true;
            Ok(zustand(Zustand::Freigegeben, None))
        }
    }

    fn lauf() -> Lauf {
        Lauf {
            job_id: JobId::neu(JOB).expect("ok"),
            programm: Programmname::neu("hallo").expect("ok"),
            argv: vec!["echo".into(), "Hallo".into()],
            grenzen: None,
            warten: Warten::Hauptprozess,
            max_dauer: Duration::from_secs(60),
        }
    }

    fn info() -> BrokerInfo {
        BrokerInfo {
            version: "0.3.0".into(),
            konfig_sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
                .into(),
        }
    }

    fn arten(tm: &TaskManager, id: &str) -> Vec<String> {
        tm.store()
            .task_events(id)
            .expect("events")
            .into_iter()
            .map(|e| e.kind)
            .filter(|k| k.starts_with("sandbox."))
            .collect()
    }

    #[test]
    fn normaler_lauf_endet_in_validating() {
        let (_d, mut tm) = manager();
        let approval = bis_ready(&mut tm, "a");
        let mut d = Attrappe::default();
        d.waits.push_back(Ok(None));
        d.waits.push_back(Ok(Some(Ende::Normal)));
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "a",
            &mut d,
            &lauf(),
            &info(),
            &AtomicBool::new(false),
        )
        .expect("lauf");
        assert_eq!(r.endzustand, TaskState::Validating);
        assert_eq!(r.ausgabe.daten, b"Hallo");
        assert_eq!(d.gesehene_approval, Some(approval.to_string()));
        assert!(d.freigegeben);
        assert_eq!(tm.get("a").expect("task").state, TaskState::Validating);
        assert_eq!(
            arten(&tm, "a"),
            [
                "sandbox.angefordert",
                "sandbox.gestartet",
                "sandbox.beendet"
            ]
        );
        assert!(tm.projection_matches_events().expect("rebuild"));
        assert!(tm.store().verify_chain().is_ok());
    }

    #[test]
    fn nur_aus_ready_und_nur_einmal() {
        let (_d, mut tm) = manager();
        tm.create("b", "x", None, &[], &Principal::System)
            .expect("create");
        let mut d = Attrappe::default();
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "b",
            &mut d,
            &lauf(),
            &info(),
            &AtomicBool::new(false),
        );
        assert!(matches!(r, Err(HarnessFehler::NichtZulaessig(_))));
        assert!(arten(&tm, "b").is_empty());
        // nach einem Lauf ist die Aufgabe nicht mehr READY: kein zweiter Lauf mit derselben Freigabe
        bis_ready(&mut tm, "c");
        let mut d = Attrappe::default();
        d.waits.push_back(Ok(Some(Ende::Normal)));
        im_sandbox_ausfuehren(
            &mut tm,
            "c",
            &mut d,
            &lauf(),
            &info(),
            &AtomicBool::new(false),
        )
        .expect("erster Lauf");
        let mut d = Attrappe::default();
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "c",
            &mut d,
            &lauf(),
            &info(),
            &AtomicBool::new(false),
        );
        assert!(matches!(r, Err(HarnessFehler::NichtZulaessig(_))));
        assert!(d.gesehene_approval.is_none());
    }

    #[test]
    fn busy_blockiert_andere_ablehnung_scheitert() {
        for (code, ziel) in [
            (FehlerCode::Busy, TaskState::Blocked),
            (FehlerCode::Recovery, TaskState::Blocked),
            (FehlerCode::Path, TaskState::Failed),
            (FehlerCode::Limit, TaskState::Failed),
            (FehlerCode::Duplicate, TaskState::Failed),
        ] {
            let (_d, mut tm) = manager();
            bis_ready(&mut tm, "d");
            let mut d = Attrappe {
                start: Some(Err(SandboxFehler::Broker(BrokerFehler {
                    code,
                    detail: "x".into(),
                    win32: 0,
                }))),
                ..Default::default()
            };
            let r = im_sandbox_ausfuehren(
                &mut tm,
                "d",
                &mut d,
                &lauf(),
                &info(),
                &AtomicBool::new(false),
            );
            assert!(
                matches!(r, Err(HarnessFehler::Abgelehnt { endzustand, .. }) if endzustand == ziel)
            );
            assert_eq!(tm.get("d").expect("task").state, ziel, "{code:?}");
            assert_eq!(
                arten(&tm, "d"),
                ["sandbox.angefordert", "sandbox.abgelehnt"]
            );
        }
    }

    #[test]
    fn broker_verloren_fuehrt_zu_recovery() {
        for phase in ["start", "wait"] {
            let (_d, mut tm) = manager();
            bis_ready(&mut tm, "e");
            let mut d = Attrappe::default();
            if phase == "start" {
                d.start = Some(Err(SandboxFehler::Frist));
            } else {
                d.waits
                    .push_back(Err(SandboxFehler::BrokerVerloren("Pipe zu".into())));
            }
            let r = im_sandbox_ausfuehren(
                &mut tm,
                "e",
                &mut d,
                &lauf(),
                &info(),
                &AtomicBool::new(false),
            );
            assert!(matches!(r, Err(HarnessFehler::BrokerVerloren(_))));
            assert_eq!(
                tm.get("e").expect("task").state,
                TaskState::RecoveryRequired
            );
            assert_eq!(
                arten(&tm, "e").last().map(String::as_str),
                Some("sandbox.broker_verloren")
            );
            assert!(!d.freigegeben);
        }
    }

    #[test]
    fn abbruch_durch_harness() {
        let (_d, mut tm) = manager();
        bis_ready(&mut tm, "f");
        let mut d = Attrappe::default();
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "f",
            &mut d,
            &lauf(),
            &info(),
            &AtomicBool::new(true),
        )
        .expect("lauf");
        assert_eq!(r.endzustand, TaskState::Cancelled);
        assert_eq!(r.ergebnis.ende, Ende::Abbruch);
        assert_eq!(
            arten(&tm, "f"),
            [
                "sandbox.angefordert",
                "sandbox.gestartet",
                "sandbox.abbruch_angefordert",
                "sandbox.beendet"
            ]
        );
    }

    #[test]
    fn frist_des_harness_bricht_ab() {
        let (_d, mut tm) = manager();
        bis_ready(&mut tm, "g");
        let mut d = Attrappe::default();
        let mut l = lauf();
        l.max_dauer = Duration::ZERO;
        let r = im_sandbox_ausfuehren(&mut tm, "g", &mut d, &l, &info(), &AtomicBool::new(false))
            .expect("lauf");
        assert_eq!(r.endzustand, TaskState::Cancelled);
        let ev = tm.store().task_events("g").expect("events");
        assert!(ev.iter().any(
            |e| e.kind == "sandbox.abbruch_angefordert" && e.payload.contains("harness_frist")
        ));
    }
}
