//! Ein Kommando in der Projekt-Shell (ADR-048, ADR-049): Task, Ziehung, Lauf im Profil `shell`, Ergebnis.
//!
//! Jedes Kommando ist ein eigener Task unter dem Auftrag (`<auftrag>.shell-<n>`). Er wird aus der Freigabe der
//! Shell gezogen ([`proxy_tasks::shell_access`]) und laeuft genau einmal. Absicht (Kommando, SHA-256 des
//! Skripts, Arbeitskopie) und Uebergang nach `RUNNING` stehen vor dem Start im Event Store; der Abgleich
//! vergleicht damit jede Startzeile im Journal des Brokers. Geht der Broker verloren, steht der Task in
//! `RECOVERY_REQUIRED`, und das Kommando wird nicht wiederholt.
//!
//! Ein Kommando ist nie ein Nachweis. `COMPLETED` heisst hier nur: Es lief und endete mit Exit-Code 0.
//!
//! [`ShellOrt`] liest aus der Broker-Konfiguration, wo die Arbeitskopien liegen und welche Werkzeuge die Shell
//! findet.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use proxy_tasks::{
    CheckStatus, Evidence, Principal, ShellDraw, TaskManager, TaskState, TransitionInput,
};
use serde_json::{json, Value};

use crate::client::Ausgabe;
use crate::garantien::{Garantien, MINDESTGARANTIEN_SHELL};
use crate::harness::{
    auftrag_ausfuehren, grenzen_wert, vorpruefen_mit, warten_text, Ablauf, BrokerInfo,
    HarnessFehler, LaufBericht, SandboxDienst, Startart,
};
use crate::protokoll::{
    Ende, Ergebnis, Grenzen, JobId, Sha256Hex, ShellAuftrag, Warten, MAX_SKRIPT, PROGRAMM_SHELL,
};

/// Zusatz in der Kennung der Tasks fuer Kommandos.
const KIND_PRAEFIX: &str = ".shell-";
/// Nachweis am Task eines Kommandos (nie am Auftrag): SHA-256 der Ausgabe.
const KOMMANDO_NACHWEIS: &str = "kommando";
/// So lange wartet das Harness ueber die Wandzeit des Kommandos hinaus, bevor es selbst abbricht.
const ZUSCHLAG: Duration = Duration::from_secs(20);

/// Ordner der Shell aus der Broker-Konfiguration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellOrt {
    /// `shell.kopie_basis`.
    pub kopie_basis: PathBuf,
    /// `shell.pfade`: Ordner im `PATH` der Shell.
    pub pfade: Vec<PathBuf>,
}

impl ShellOrt {
    /// Liest die Konfiguration, mit der der Broker laeuft (`konfig_sha256` aus `hello`). `None`: ohne Shell.
    pub fn aus_konfig(inhalt: &[u8], konfig_sha256: &str) -> Result<Option<Self>, String> {
        if Sha256Hex::von_bytes(inhalt).as_str() != konfig_sha256 {
            return Err("Broker-Konfiguration seit dem Start des Brokers geaendert".into());
        }
        let text = std::str::from_utf8(inhalt)
            .map_err(|_| "Broker-Konfiguration ist kein UTF-8".to_owned())?;
        let wert = |name: &str| {
            text.lines()
                .filter_map(|z| z.split_once('='))
                .find(|(n, _)| n.trim() == name)
                .map(|(_, w)| w.trim().to_owned())
        };
        let Some(basis) = wert("shell.kopie_basis") else {
            return Ok(None);
        };
        let pfade: Vec<PathBuf> = wert("shell.pfade")
            .unwrap_or_default()
            .split(';')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .collect();
        Ok(Some(ShellOrt {
            kopie_basis: PathBuf::from(basis),
            pfade,
        }))
    }

    /// SHA-256 ueber Name und Inhalt aller Programme (`.exe`), die direkt in [`Self::pfade`] liegen. Aendert
    /// sich eines, passt die Freigabe der Shell nicht mehr.
    pub fn werkzeuge_sha256(&self) -> Result<Sha256Hex, String> {
        let mut zeilen = Vec::new();
        for ordner in &self.pfade {
            let lesen = std::fs::read_dir(ordner).map_err(|e| format!("{ordner:?}: {e}"))?;
            for e in lesen {
                let e = e.map_err(|e| format!("{ordner:?}: {e}"))?;
                let pfad = e.path();
                let programm = pfad
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("exe"));
                if programm && pfad.is_file() {
                    zeilen.push(format!("{}\t{}\n", pfad.display(), datei_sha256(&pfad)?));
                }
            }
        }
        zeilen.sort();
        Ok(Sha256Hex::von_bytes(zeilen.concat().as_bytes()))
    }
}

fn datei_sha256(pfad: &Path) -> Result<String, String> {
    use sha2::Digest;
    let mut f = std::fs::File::open(pfad).map_err(|e| format!("{pfad:?}: {e}"))?;
    let mut h = sha2::Sha256::new();
    std::io::copy(&mut f, &mut h).map_err(|e| format!("{pfad:?}: {e}"))?;
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Was laufen soll.
#[derive(Debug, Clone)]
pub struct Kommando<'a> {
    /// Text des Modells oder des Pruefplans, fuer Protokoll und Bericht.
    pub text: &'a str,
    /// Vollstaendiges Skript (Vorspann und Kommando).
    pub skript: Vec<u8>,
    pub kopie_id: JobId,
    pub wandzeit: Duration,
}

/// Ein beendetes Kommando.
#[derive(Debug, Clone)]
pub struct Kommandolauf {
    pub task: String,
    pub ziehung: ShellDraw,
    pub ergebnis: Ergebnis,
    pub ausgabe: Ausgabe,
}

/// Kein Ergebnis. `gezogen`: Der Aufruf zaehlt trotzdem.
#[derive(Debug, Clone)]
pub struct KommandoFehler {
    pub grund: String,
    pub gezogen: bool,
    /// Der Task steht in `RECOVERY_REQUIRED`: Was lief, ist ungewiss.
    pub ungewiss: bool,
}

impl KommandoFehler {
    fn vorher(grund: impl Into<String>) -> Self {
        Self {
            grund: grund.into(),
            gezogen: false,
            ungewiss: false,
        }
    }
}

impl std::fmt::Display for KommandoFehler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.grund)
    }
}

/// Ging das Kommando von selbst und mit Exit-Code 0 zu Ende?
pub fn gelungen(e: &Ergebnis) -> bool {
    e.ende == Ende::Normal && e.exit_code == 0
}

/// Fuehrt ein Kommando des Modells fuer den Auftrag `haupt` aus. `konfig_sha256` und Werkzeuge der Freigabe
/// prueft der Aufrufer unmittelbar davor.
pub fn ausfuehren(
    tm: &mut TaskManager,
    haupt: &str,
    k: &Kommando<'_>,
    dienst: &mut dyn SandboxDienst,
    broker: &BrokerInfo,
    abbruch: &AtomicBool,
) -> Result<Kommandolauf, KommandoFehler> {
    let sys = Principal::System;
    let fehler = |e: &dyn std::fmt::Display| KommandoFehler::vorher(e.to_string());
    if k.skript.is_empty() || k.skript.len() > MAX_SKRIPT || k.skript.contains(&0) {
        return Err(KommandoFehler::vorher(format!(
            "das Skript muss 1 bis {MAX_SKRIPT} Bytes ohne Nullbyte haben"
        )));
    }
    let kind = kennung(tm, haupt).map_err(KommandoFehler::vorher)?;
    // Alles bis READY in einer Transaktion: Eine abgelehnte Ziehung hinterlaesst nichts
    let ziehung = tm
        .atomic(|t| {
            t.create_child(&kind, "Kommando in der Projekt-Shell", haupt, &sys)?;
            for z in [
                TaskState::Analyzing,
                TaskState::Planning,
                TaskState::AwaitingApproval,
            ] {
                t.transition(&kind, z, grund("Kommando in der Projekt-Shell"), &sys)?;
            }
            Ok(t.draw_shell(&kind, "Kommando in der Projekt-Shell", &sys)?
                .1)
        })
        .map_err(|e| fehler(&e))?;
    match lauf(tm, &kind, k, dienst, broker, abbruch) {
        Ok(b) => {
            if b.endzustand == TaskState::Validating {
                abschliessen(tm, &kind, &b).map_err(|e| KommandoFehler {
                    grund: e.to_string(),
                    gezogen: true,
                    ungewiss: false,
                })?;
            }
            Ok(Kommandolauf {
                task: kind,
                ziehung,
                ergebnis: b.ergebnis,
                ausgabe: b.ausgabe,
            })
        }
        Err(e) => {
            let text = e.to_string();
            let stand = tm.get(&kind).map(|t| t.state);
            if matches!(stand, Ok(TaskState::Ready)) {
                let _ = tm.transition(&kind, TaskState::Cancelled, grund(text.clone()), &sys);
            }
            Err(KommandoFehler {
                ungewiss: !matches!(
                    stand,
                    Ok(TaskState::Ready | TaskState::Failed | TaskState::Blocked)
                ),
                grund: text,
                gezogen: true,
            })
        }
    }
}

fn abschliessen(
    tm: &mut TaskManager,
    kind: &str,
    b: &LaufBericht,
) -> Result<(), proxy_tasks::TaskError> {
    let e = &b.ergebnis;
    let (ziel, evidence) = if gelungen(e) {
        (
            TaskState::Completed,
            vec![Evidence {
                check: KOMMANDO_NACHWEIS.into(),
                status: CheckStatus::Passed,
                reference: e.ausgabe_sha256.as_str().into(),
            }],
        )
    } else {
        (TaskState::Failed, Vec::new())
    };
    tm.transition(
        kind,
        ziel,
        TransitionInput {
            reason: format!("Kommando beendet: {:?}, Exit {}", e.ende, e.exit_code),
            evidence,
            ..Default::default()
        },
        &Principal::System,
    )?;
    Ok(())
}

fn grund(text: impl Into<String>) -> TransitionInput {
    TransitionInput {
        reason: text.into(),
        ..Default::default()
    }
}

/// Naechste freie Kennung `<haupt>.shell-<n>`.
fn kennung(tm: &TaskManager, haupt: &str) -> Result<String, String> {
    let n = kommandos(tm, haupt)?.len() + 1;
    let id = format!("{haupt}{KIND_PRAEFIX}{n}");
    if id.len() > 128 {
        return Err(format!("Task-Kennung {haupt} zu lang fuer Kommandos"));
    }
    Ok(id)
}

/// Die Tasks der Kommandos von `haupt`, aeltester zuerst.
pub fn kommandos(tm: &TaskManager, haupt: &str) -> Result<Vec<proxy_tasks::Task>, String> {
    let mut v: Vec<(u32, proxy_tasks::Task)> = tm
        .list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|t| t.parent_id.as_deref() == Some(haupt))
        .filter_map(|t| {
            let n = t.id.strip_prefix(haupt)?.strip_prefix(KIND_PRAEFIX)?;
            Some((n.parse().ok()?, t))
        })
        .collect();
    v.sort_by_key(|(n, _)| *n);
    Ok(v.into_iter().map(|(_, t)| t).collect())
}

/// Ein Lauf im Profil `shell` fuer einen Task in `READY`: ueber eine Ziehung aus der Freigabe der Shell oder,
/// fuer ein Pruefkommando, aus der des Pruefplans (die Bindung an den Plan prueft dann der Aufrufer).
/// Endet in `VALIDATING` oder, nach einem Abbruch, in `CANCELLED`.
pub(crate) fn lauf(
    tm: &mut TaskManager,
    task: &str,
    k: &Kommando<'_>,
    dienst: &mut dyn SandboxDienst,
    broker: &BrokerInfo,
    abbruch: &AtomicBool,
) -> Result<LaufBericht, HarnessFehler> {
    let gezogen =
        tm.ready_shell_draw(task)?.is_some() || tm.ready_draw(task)?.is_some_and(|d| !d.start);
    if !gezogen {
        return Err(HarnessFehler::NichtZulaessig(
            "ein Kommando laeuft nur aus einer Ziehung".into(),
        ));
    }
    let g: Garantien = dienst.garantien_shell();
    let (approval, anker) = vorpruefen_mit(tm, task, dienst, &g, MINDESTGARANTIEN_SHELL)?;
    let job_id = JobId::zufaellig().map_err(|e| HarnessFehler::NichtZulaessig(e.to_string()))?;
    let grenzen = Some(Grenzen {
        wandzeit_ms: Some(u32::try_from(k.wandzeit.as_millis()).unwrap_or(u32::MAX)),
        ..Default::default()
    });
    let auftrag = ShellAuftrag {
        job_id: job_id.clone(),
        approval_id: approval.to_string(),
        kopie_id: k.kopie_id.clone(),
        skript: k.skript.clone(),
        grenzen: grenzen.clone(),
        warten: Warten::Hauptprozess,
    };
    let absicht: Value = json!({
        "job_id": job_id.as_str(),
        "approval_id": approval.to_string(),
        "programm": PROGRAMM_SHELL,
        "profil": "shell",
        "kopie_id": k.kopie_id.as_str(),
        "skript_sha256": Sha256Hex::von_bytes(&k.skript).as_str(),
        "kommando": k.text,
        "grenzen": grenzen_wert(&grenzen),
        "warten": warten_text(auftrag.warten),
        "broker": broker.version,
        "konfig_sha256": broker.konfig_sha256,
        "garantien": g.nachweis(MINDESTGARANTIEN_SHELL),
    });
    tm.atomic(|t| {
        t.record(task, "sandbox.angefordert", absicht, &Principal::System)?;
        t.transition(
            task,
            TaskState::Running,
            grund(format!("Kommando {job_id} gestartet")),
            &Principal::System,
        )?;
        Ok(())
    })?;
    let mut ab = Ablauf {
        tm,
        task,
        job: job_id.clone(),
        anker,
    };
    let (ergebnis, ausgabe, abgebrochen) = auftrag_ausfuehren(
        &mut ab,
        dienst,
        Startart::Shell(&auftrag),
        k.wandzeit + ZUSCHLAG,
        abbruch,
        &|_, _| Vec::new(),
        &|e, _, abgebrochen| {
            let ziel = if abgebrochen {
                TaskState::Cancelled
            } else {
                TaskState::Validating
            };
            let text = format!("Kommando beendet: {:?}, Exit {}", e.ende, e.exit_code);
            (Some((ziel, text)), Vec::new())
        },
    )?;
    Ok(LaufBericht {
        job_id,
        ergebnis,
        ausgabe,
        endzustand: if abgebrochen {
            TaskState::Cancelled
        } else {
            TaskState::Validating
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abgleich::{verbinden, Lage};
    use crate::harness::tests::{anker_ist_position, bereiter_broker, bis_ready, info, manager};
    use crate::testbroker::{TestBroker, KONFIG, TOKEN};

    const KOPIE: &str = "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f";

    /// Laufender Auftrag `a` mit freigegebener Shell und ein Broker, dessen Shell `modell` ist.
    fn lage(aufrufe: u32) -> (tempfile::TempDir, TaskManager, TestBroker) {
        let (d, mut tm) = manager();
        let mut b = bereiter_broker(&mut tm);
        b.shell = Some(Box::new(|a| {
            let t = String::from_utf8_lossy(&a.skript).into_owned();
            (u32::from(t.contains("exit 3")) * 3, t.into_bytes())
        }));
        bis_ready(&mut tm, "a");
        tm.transition("a", TaskState::Running, grund("t"), &Principal::System)
            .expect("running");
        let angabe = json!({ "auftrag": "a", "projekt": "E:\\p", "max_aufrufe": aufrufe,
            "gueltig_bis_ms": tm.store().now_ms() + 60_000, "konfig_sha256": KONFIG });
        let f = tm
            .present_shell("a", &angabe, &Principal::System)
            .expect("vorlegen");
        tm.decide(f.id, true, &Principal::User("mensch".into()))
            .expect("ja");
        (d, tm, b)
    }

    fn kommando(text: &str) -> Kommando<'_> {
        Kommando {
            text,
            skript: text.as_bytes().to_vec(),
            kopie_id: JobId::neu(KOPIE).expect("id"),
            wandzeit: Duration::from_secs(60),
        }
    }

    fn los(
        tm: &mut TaskManager,
        b: &mut TestBroker,
        text: &str,
    ) -> Result<Kommandolauf, KommandoFehler> {
        let nie = AtomicBool::new(false);
        ausfuehren(tm, "a", &kommando(text), b, &info(), &nie)
    }

    #[test]
    fn kommandos_laufen_und_stehen_im_event_store() {
        let (_d, mut tm, mut b) = lage(3);
        let l = los(&mut tm, &mut b, "echo eins").expect("lauf");
        assert!(gelungen(&l.ergebnis));
        assert_eq!((l.task.as_str(), l.ziehung.k), ("a.shell-1", 1));
        assert_eq!(tm.get("a.shell-1").expect("t").state, TaskState::Completed);
        // ein Exit-Code ungleich 0 ist ein Ergebnis, kein Fehler des Werkzeugs
        let l = los(&mut tm, &mut b, "exit 3").expect("lauf");
        assert_eq!(l.ergebnis.exit_code, 3);
        assert_eq!(tm.get("a.shell-2").expect("t").state, TaskState::Failed);
        let ev = tm.store().task_events("a.shell-1").expect("ereignisse");
        let ab = ev
            .iter()
            .find(|e| e.kind == "sandbox.angefordert")
            .and_then(|e| e.payload_value().ok())
            .expect("Absicht");
        assert_eq!(ab["kommando"], "echo eins");
        assert_eq!(ab["kopie_id"], KOPIE);
        assert!(anker_ist_position(&tm, &b));
        assert_eq!(kommandos(&tm, "a").expect("liste").len(), 2);
        // Kontingent: der vierte Aufruf hinterlaesst nichts
        los(&mut tm, &mut b, "echo drei").expect("lauf");
        let f = los(&mut tm, &mut b, "echo vier").expect_err("verbraucht");
        assert!(!f.gezogen && f.grund.contains("all 3 commands"), "{f:?}");
        assert_eq!(kommandos(&tm, "a").expect("liste").len(), 3);
        assert_eq!(b.shell_auftraege.len(), 3);
        assert!(tm.projection_matches_events().expect("rebuild"));
    }

    #[test]
    fn ohne_ziehung_laeuft_nichts() {
        let (_d, mut tm, mut b) = lage(3);
        bis_ready(&mut tm, "x");
        let nie = AtomicBool::new(false);
        let r = lauf(&mut tm, "x", &kommando("echo"), &mut b, &info(), &nie);
        assert!(matches!(r, Err(HarnessFehler::NichtZulaessig(_))), "{r:?}");
        assert!(b.shell_auftraege.is_empty());
        for falsch in ["", "a\0b"] {
            assert!(los(&mut tm, &mut b, falsch).is_err());
        }
    }

    #[test]
    fn verlorener_broker_wird_nicht_wiederholt() {
        let (_d, mut tm, mut b) = lage(3);
        b.verloren_bei_start = Some(1);
        let f = los(&mut tm, &mut b, "echo eins").expect_err("verloren");
        assert!(f.gezogen && f.ungewiss, "{f:?}");
        assert_eq!(
            tm.get("a.shell-1").expect("t").state,
            TaskState::RecoveryRequired
        );
        // Neuer Broker aus demselben Journal: die Startzeile passt zur Absicht, der Auftrag ist offen
        let mut neu = TestBroker::neu(Some(b.zeilen.clone()));
        let l = verbinden(&mut tm, &mut neu, TOKEN).expect("verbinden");
        assert!(matches!(l, Lage::Recovery { .. }), "{l:?}");
    }

    #[test]
    fn startzeile_mit_anderem_skript_oder_anderer_kopie_faellt_auf() {
        for (alt, neu) in [
            (KOPIE, "00000000-4d5a-4b6c-9e7f-0a1b2c3d4e5f"),
            ("\"approval_id\":\"3\"", "\"approval_id\":\"9\""),
        ] {
            let (_d, mut tm, mut b) = lage(3);
            b.verloren_bei_start = Some(1);
            los(&mut tm, &mut b, "echo eins").expect_err("verloren");
            let mut z = b.zeilen.clone();
            let letzte = z.last_mut().expect("start");
            assert!(letzte.contains(alt), "{letzte}");
            *letzte = letzte.replace(alt, neu);
            let l = verbinden(&mut tm, &mut TestBroker::neu(Some(z)), TOKEN).expect("verbinden");
            assert!(
                matches!(&l, Lage::Integritaet { grund, .. } if grund.contains("passt nicht")),
                "{l:?}"
            );
        }
        // Profil shell, aber die Absicht nennt ein gewoehnliches Programm
        let (_d, mut tm, mut b) = lage(3);
        b.verloren_bei_start = Some(1);
        los(&mut tm, &mut b, "echo eins").expect_err("verloren");
        let mut z = b.zeilen.clone();
        let mut v: serde_json::Map<String, Value> =
            serde_json::from_str(z.last().expect("start")).expect("json");
        for k in ["profil", "kopie_id", "skript_sha256"] {
            v.remove(k);
        }
        *z.last_mut().expect("start") = Value::Object(v).to_string();
        let l = verbinden(&mut tm, &mut TestBroker::neu(Some(z)), TOKEN).expect("verbinden");
        assert!(matches!(l, Lage::Integritaet { .. }), "{l:?}");
    }

    #[test]
    fn ort_aus_der_konfiguration() {
        let k = b"# x\nshell.kopie_basis = C:\\k\r\nshell.pfade = C:\\a;C:\\b\\bin\r\n";
        let h = Sha256Hex::von_bytes(k);
        let o = ShellOrt::aus_konfig(k, h.as_str())
            .expect("lesbar")
            .expect("shell");
        assert_eq!(o.kopie_basis, PathBuf::from("C:\\k"));
        assert_eq!(o.pfade.len(), 2);
        assert!(ShellOrt::aus_konfig(b"x", h.as_str()).is_err());
        let ohne = b"arbeit_basis = C:\\a\n";
        let h = Sha256Hex::von_bytes(ohne);
        assert_eq!(ShellOrt::aus_konfig(ohne, h.as_str()), Ok(None));
    }

    #[test]
    fn werkzeuge_aendern_den_hash() {
        let d = tempfile::tempdir().expect("tempdir");
        let o = ShellOrt {
            kopie_basis: d.path().into(),
            pfade: vec![d.path().into()],
        };
        std::fs::write(d.path().join("gcc.exe"), "1").expect("schreiben");
        let a = o.werkzeuge_sha256().expect("hash");
        std::fs::write(d.path().join("liesmich.txt"), "1").expect("schreiben");
        assert_eq!(o.werkzeuge_sha256().expect("hash"), a);
        std::fs::write(d.path().join("gcc.exe"), "2").expect("schreiben");
        assert_ne!(o.werkzeuge_sha256().expect("hash"), a);
    }
}
