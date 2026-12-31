//! Abgleich zwischen Event Store und Broker-Journal (AP 3, S3-1 A–F).
//!
//! Das Harness haelt im Event Store einen **Anker**: die letzte Journalzeile des Brokers, die es
//! geprueft und einem eigenen Ereignis zugeordnet hat (`sandbox.anker`, ohne Aufgabe). Jede neue
//! Journalzeile wird gelesen, gegen die Hash-Kette geprueft und nach der Tabelle in S3-1 E einem
//! Ereignis zugeordnet. Anker, abgeleitete Ereignisse, verbrauchte Freigaben und Uebergaenge nach
//! `RECOVERY_REQUIRED` entstehen in **einer** Transaktion ([`TaskManager::atomic`]).
//!
//! Automatisch erlaubt ist nur das Verankern und das Ueberfuehren nach `RECOVERY_REQUIRED`. Kein
//! Auftrag wird automatisch fortgesetzt oder wiederholt. Passt eine Zeile nicht, meldet das Harness
//! dem Broker den Befund (`integritaet_melden`), und nur eine an den Befund gebundene menschliche
//! Freigabe fuehrt weiter: Genesis (`journal_anlegen`), Aufheben (`integritaet_aufheben`) oder
//! Recovery (`recover`).
//!
//! Grenze: der Broker kann nicht pruefen, ob ein Mensch entschieden hat; er vertraut dem ueber das
//! Token authentisierten Harness. Ein Angreifer mit den Rechten desselben Benutzers liegt
//! ausserhalb des Schutzziels (S-4).

use std::collections::BTreeMap;
use std::time::Duration;

use proxy_tasks::{Approval, ApprovalStatus, Principal, TaskError, TaskManager, TaskState, TaskTx};
use serde_json::{json, Value};

use crate::client::SandboxFehler;
use crate::harness::{HarnessFehler, SandboxDienst};
use crate::journal::{zeilen_pruefen, GepruefteZeile, Zeile};
use crate::protokoll::{
    Anker, Befund, Bindung, Hex32, JobId, JournalPos, Modus, ModusErgebnis, Sha256Hex,
};

/// Systemaufgabe, an der die Freigaben des Brokers haengen (Genesis, Aufheben, Recovery).
pub const BROKER_AUFGABE: &str = "sandbox-broker";

/// Verankerter Stand des Journals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnkerStand {
    pub broker_id: Hex32,
    pub n: u64,
    pub sha256: Sha256Hex,
}

impl AnkerStand {
    pub fn anker(&self) -> Anker {
        Anker {
            broker_id: self.broker_id.clone(),
            n: self.n,
            sha256: self.sha256.clone(),
        }
    }
    pub fn position(&self) -> JournalPos {
        JournalPos {
            n: self.n,
            sha256: self.sha256.clone(),
        }
    }
}

/// Lage nach dem Verbinden oder nach einer Aktion mit Freigabe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lage {
    /// Abgeglichen, Auftraege moeglich.
    Bereit,
    /// Ein Auftrag ist offen; nur `recover` mit Freigabe hilft weiter.
    Recovery {
        job_id: JobId,
        befund: Befund,
        befund_sha256: Sha256Hex,
    },
    /// Der Broker hat kein Journal; nur Genesis mit Freigabe.
    OhneJournal {
        befund: Befund,
        befund_sha256: Sha256Hex,
    },
    /// Journal und Event Store passen nicht zusammen.
    Integritaet {
        grund: String,
        befund: Befund,
        befund_sha256: Sha256Hex,
    },
}

/// Art einer Broker-Freigabe (S3-1 F).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FreigabeArt {
    /// Neues Journal; ein vorhandenes wird archiviert (`neu_beginnen`).
    JournalGenesis,
    /// Aktuellen Stand des Journals uebernehmen (`uebernehmen`).
    IntegritaetAufheben,
    /// Offenen Auftrag als erledigt markieren; er wird nie wiederholt.
    Recover(JobId),
}

impl FreigabeArt {
    fn art(&self) -> &'static str {
        match self {
            FreigabeArt::JournalGenesis => "journal_genesis",
            FreigabeArt::IntegritaetAufheben => "integritaet_aufheben",
            FreigabeArt::Recover(_) => "recover",
        }
    }
    fn aktion(&self) -> &'static str {
        match self {
            FreigabeArt::JournalGenesis => "neu_beginnen",
            FreigabeArt::IntegritaetAufheben => "uebernehmen",
            FreigabeArt::Recover(_) => "recover",
        }
    }
}

/// Inhalt (subject) einer Broker-Freigabe, kanonisches JSON mit sortierten Schluesseln.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreigabeInhalt {
    pub art: String,
    pub aktion: String,
    pub broker_id: String,
    pub befund_sha256: Sha256Hex,
    pub journal_n: u64,
    pub journal_sha256: Sha256Hex,
    pub nonce: Hex32,
    pub gueltig_bis_ms: i64,
    pub job_id: Option<JobId>,
}

impl FreigabeInhalt {
    fn json(&self) -> String {
        let mut v = json!({
            "art": self.art,
            "aktion": self.aktion,
            "broker_id": self.broker_id,
            "befund_sha256": self.befund_sha256.as_str(),
            "journal_n": self.journal_n,
            "journal_sha256": self.journal_sha256.as_str(),
            "nonce": self.nonce.as_str(),
            "gueltig_bis_ms": self.gueltig_bis_ms,
        });
        if let (Some(j), Value::Object(m)) = (&self.job_id, &mut v) {
            m.insert("job_id".into(), json!(j.as_str()));
        }
        // kanonisch unabhaengig von den serde_json-Merkmalen des Builds (ADR-019, Befund)
        proxy_store::canonical_json(&v)
    }

    /// Liest den Inhalt einer Broker-Freigabe (`subject`); `None`, wenn er nicht dieser Form
    /// entspricht. Nur lesend (AP 4.J-a, J-V4: Anzeige und Prüfung vor der Entscheidung).
    pub fn lesen(subject: &str) -> Option<Self> {
        let v: Value = serde_json::from_str(subject).ok()?;
        let s = |k: &str| v.get(k).and_then(Value::as_str);
        Some(Self {
            art: s("art")?.to_owned(),
            aktion: s("aktion")?.to_owned(),
            broker_id: s("broker_id")?.to_owned(),
            befund_sha256: Sha256Hex::neu(s("befund_sha256")?).ok()?,
            journal_n: v.get("journal_n")?.as_u64()?,
            journal_sha256: Sha256Hex::neu(s("journal_sha256")?).ok()?,
            nonce: Hex32::neu(s("nonce")?).ok()?,
            gueltig_bis_ms: v.get("gueltig_bis_ms")?.as_i64()?,
            job_id: match v.get("job_id") {
                None => None,
                Some(j) => Some(JobId::neu(j.as_str()?).ok()?),
            },
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Stand aus dem Event Store

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Angefordert,
    Gestartet,
    Beendet,
    Freigegeben,
    Erledigt,
    Abgelehnt,
}

#[derive(Debug, Clone)]
struct JobStand {
    task: String,
    approval_id: String,
    programm: String,
    warten: String,
    /// ADR-049: Arbeitskopie und SHA-256 des Skripts, nur im Profil `shell`.
    shell: Option<(String, String)>,
    phase: Phase,
}

#[derive(Debug, Default)]
struct Stand {
    anker: Option<AnkerStand>,
    jobs: BTreeMap<String, JobStand>,
    /// AP 4: GCC-Ketten (kette_id -> Aufgabe, offen). Offen = `kette_begonnen` ohne `kette_beendet`.
    ketten: BTreeMap<String, (String, bool)>,
}

fn wert_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn stand_lesen(conn: &rusqlite::Connection) -> Result<Stand, TaskError> {
    let mut stmt = conn.prepare(
        "SELECT task_id, kind, payload FROM events WHERE kind LIKE 'sandbox.%' ORDER BY seq",
    )?;
    let zeilen = stmt.query_map([], |r| {
        Ok((
            r.get::<_, Option<String>>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut st = Stand::default();
    for z in zeilen {
        let (task, kind, payload) = z?;
        let p: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
        let job = p.get("job_id").and_then(Value::as_str).map(str::to_owned);
        let phase = |st: &mut Stand, ph: Phase| {
            if let Some(j) = job.as_ref().and_then(|j| st.jobs.get_mut(j)) {
                j.phase = ph;
            }
        };
        match kind.as_str() {
            "sandbox.anker" => {
                let a = (|| {
                    Some(AnkerStand {
                        broker_id: Hex32::neu(p.get("broker_id")?.as_str()?).ok()?,
                        n: p.get("n")?.as_u64()?,
                        sha256: Sha256Hex::neu(p.get("sha256")?.as_str()?).ok()?,
                    })
                })();
                st.anker = a;
            }
            "sandbox.angefordert" => {
                if let (Some(j), Some(t)) = (job.clone(), task) {
                    st.jobs.insert(
                        j,
                        JobStand {
                            task: t,
                            approval_id: p.get("approval_id").map(wert_text).unwrap_or_default(),
                            programm: p.get("programm").map(wert_text).unwrap_or_default(),
                            warten: p.get("warten").map(wert_text).unwrap_or_default(),
                            shell: (p.get("profil").and_then(Value::as_str) == Some("shell")).then(
                                || {
                                    let w = |n: &str| p.get(n).map(wert_text).unwrap_or_default();
                                    (w("kopie_id"), w("skript_sha256"))
                                },
                            ),
                            phase: Phase::Angefordert,
                        },
                    );
                }
            }
            "sandbox.gestartet" | "sandbox.start_aus_journal" => phase(&mut st, Phase::Gestartet),
            "sandbox.ende_aus_journal" => phase(&mut st, Phase::Beendet),
            "sandbox.beendet" | "sandbox.release_aus_journal" => phase(&mut st, Phase::Freigegeben),
            "sandbox.abgelehnt" | "sandbox.nicht_gestartet" => phase(&mut st, Phase::Abgelehnt),
            "sandbox.recover" => phase(&mut st, Phase::Erledigt),
            "sandbox.kette_begonnen" => {
                if let (Some(k), Some(t)) = (p.get("kette_id").and_then(Value::as_str), task) {
                    st.ketten.insert(k.to_owned(), (t, true));
                }
            }
            "sandbox.kette_beendet" | "sandbox.kette_abgebrochen" => {
                if let Some(k) = p
                    .get("kette_id")
                    .and_then(Value::as_str)
                    .and_then(|k| st.ketten.get_mut(k))
                {
                    k.1 = false;
                }
            }
            _ => {}
        }
    }
    Ok(st)
}

/// Verankerter Stand laut Event Store.
pub fn anker_lesen(tm: &TaskManager) -> Result<Option<AnkerStand>, TaskError> {
    Ok(stand_lesen(tm.store().conn())?.anker)
}

// ---------------------------------------------------------------------------------------------
// Zuordnung der Zeilen (S3-1 E)

#[derive(Debug)]
enum Effekt {
    Ereignis {
        task: String,
        kind: &'static str,
        payload: Value,
    },
    System {
        kind: &'static str,
        payload: Value,
    },
    Recovery {
        task: String,
        grund: String,
    },
    Verbrauchen(i64),
}

fn broker_freigabe(
    t: &TaskTx<'_, '_>,
    approval_id: &str,
    art: &str,
    nonce: &Hex32,
    befund: &Sha256Hex,
) -> Result<(i64, FreigabeInhalt), String> {
    let aid: i64 = approval_id
        .parse()
        .map_err(|_| format!("Freigabe {approval_id} unbekannt"))?;
    let a = t
        .approval(aid)
        .map_err(|_| format!("Freigabe {aid} unbekannt"))?;
    if a.task_id != BROKER_AUFGABE || a.status != ApprovalStatus::Granted {
        return Err(format!(
            "Freigabe {aid} gehoert nicht dem Broker oder ist nicht erteilt ({})",
            a.status.as_str()
        ));
    }
    let inhalt = FreigabeInhalt::lesen(&a.subject)
        .ok_or_else(|| format!("Freigabe {aid}: Inhalt unlesbar"))?;
    if inhalt.art != art || inhalt.nonce != *nonce || inhalt.befund_sha256 != *befund {
        return Err(format!(
            "Freigabe {aid}: Art, Nonce oder Befund passt nicht zur Zeile"
        ));
    }
    Ok((aid, inhalt))
}

/// Ordnet die Zeilen zu. `laufend`: Auftrag, den das Harness gerade selbst ausfuehrt (seine
/// Zeilen sind erwartet und erzeugen keine abgeleiteten Ereignisse).
fn planen(
    t: &TaskTx<'_, '_>,
    st: &mut Stand,
    zeilen: &[GepruefteZeile],
    laufend: Option<&JobId>,
) -> Result<Vec<Effekt>, String> {
    let mut eff = Vec::new();
    let mut verbraucht: Vec<i64> = Vec::new();
    for z in zeilen {
        let n = z.n;
        match &z.zeile {
            Zeile::Genesis {
                broker_id,
                approval_id,
                nonce,
                befund_sha256,
                vorgaenger_n,
                vorgaenger_sha256,
                ..
            } => {
                let (aid, _) =
                    broker_freigabe(t, approval_id, "journal_genesis", nonce, befund_sha256)?;
                if verbraucht.contains(&aid) {
                    return Err(format!("Freigabe {aid} zweimal im Journal"));
                }
                verbraucht.push(aid);
                eff.push(Effekt::Verbrauchen(aid));
                eff.push(Effekt::System {
                    kind: "sandbox.genesis",
                    payload: json!({
                        "broker_id": broker_id.as_str(), "approval_id": aid,
                        "nonce": nonce.as_str(), "befund_sha256": befund_sha256.as_str(),
                        "vorgaenger_n": vorgaenger_n,
                        "vorgaenger_sha256": vorgaenger_sha256.as_str(), "zeile_n": n,
                    }),
                });
            }
            Zeile::Oeffnen { .. } => {}
            Zeile::Start {
                job_id,
                approval_id,
                programm,
                warten,
                shell,
            } => {
                let warten_text = match warten {
                    crate::protokoll::Warten::Job => "job",
                    crate::protokoll::Warten::Hauptprozess => "hauptprozess",
                };
                let js = st.jobs.get_mut(job_id.as_str()).ok_or_else(|| {
                    format!("Zeile {n}: start {job_id} ohne Absicht im Event Store")
                })?;
                if js.phase != Phase::Angefordert
                    || js.approval_id != *approval_id
                    || js.programm != programm.as_str()
                    || js.warten != warten_text
                    || js.shell
                        != shell
                            .as_ref()
                            .map(|s| (s.kopie_id.to_string(), s.skript_sha256.as_str().to_owned()))
                {
                    return Err(format!(
                        "Zeile {n}: start {job_id} passt nicht zur Absicht (Freigabe, Programm, Profil, Phase)"
                    ));
                }
                js.phase = Phase::Gestartet;
                if laufend != Some(job_id) {
                    eff.push(Effekt::Ereignis {
                        task: js.task.clone(),
                        kind: "sandbox.start_aus_journal",
                        payload: json!({ "job_id": job_id.as_str(), "zeile_n": n }),
                    });
                    eff.push(Effekt::Recovery {
                        task: js.task.clone(),
                        grund: format!(
                            "Start von {job_id} laut Journal bestaetigt, Ergebnis unbekannt; nicht wiederholen"
                        ),
                    });
                }
            }
            Zeile::Ende {
                job_id,
                ende,
                abbruch,
                exit_code,
                ausgabe_sha256,
            } => {
                let js = st
                    .jobs
                    .get_mut(job_id.as_str())
                    .filter(|j| j.phase == Phase::Gestartet)
                    .ok_or_else(|| format!("Zeile {n}: ende {job_id} ohne gestarteten Auftrag"))?;
                js.phase = Phase::Beendet;
                if laufend != Some(job_id) {
                    eff.push(Effekt::Ereignis {
                        task: js.task.clone(),
                        kind: "sandbox.ende_aus_journal",
                        payload: json!({
                            "job_id": job_id.as_str(), "ende": ende, "abbruch": abbruch,
                            "exit_code": exit_code, "ausgabe_sha256": ausgabe_sha256.as_str(),
                            "zeile_n": n,
                        }),
                    });
                    eff.push(Effekt::Recovery {
                        task: js.task.clone(),
                        grund: format!(
                            "{job_id} laut Journal beendet ({ende}), Ausgabe verloren; keine automatische Validierung"
                        ),
                    });
                }
            }
            Zeile::Release { job_id } => {
                let js = st
                    .jobs
                    .get_mut(job_id.as_str())
                    .filter(|j| j.phase == Phase::Beendet)
                    .ok_or_else(|| format!("Zeile {n}: release {job_id} ohne Ende"))?;
                js.phase = Phase::Freigegeben;
                if laufend != Some(job_id) {
                    eff.push(Effekt::Ereignis {
                        task: js.task.clone(),
                        kind: "sandbox.release_aus_journal",
                        payload: json!({ "job_id": job_id.as_str(), "zeile_n": n }),
                    });
                    eff.push(Effekt::Recovery {
                        task: js.task.clone(),
                        grund: format!(
                            "{job_id} laut Journal freigegeben, Ergebnis nicht festgehalten"
                        ),
                    });
                }
            }
            Zeile::Recover {
                job_id,
                grund,
                approval_id,
                nonce,
                befund_sha256,
            } => {
                let (aid, inhalt) =
                    broker_freigabe(t, approval_id, "recover", nonce, befund_sha256)?;
                if inhalt.job_id.as_ref() != Some(job_id) || verbraucht.contains(&aid) {
                    return Err(format!(
                        "Zeile {n}: recover {job_id} passt nicht zur Freigabe"
                    ));
                }
                let js = st
                    .jobs
                    .get_mut(job_id.as_str())
                    .filter(|j| matches!(j.phase, Phase::Gestartet | Phase::Beendet))
                    .ok_or_else(|| format!("Zeile {n}: recover {job_id} ohne offenen Auftrag"))?;
                js.phase = Phase::Erledigt;
                verbraucht.push(aid);
                eff.push(Effekt::Verbrauchen(aid));
                eff.push(Effekt::System {
                    kind: "sandbox.recover",
                    payload: json!({
                        "job_id": job_id.as_str(), "task_id": js.task, "grund": grund,
                        "approval_id": aid, "nonce": nonce.as_str(),
                        "befund_sha256": befund_sha256.as_str(), "zeile_n": n,
                    }),
                });
            }
            Zeile::IntegritaetAufgehoben {
                approval_id,
                nonce,
                befund_sha256,
                anker_n,
                anker_sha256,
            } => {
                let (aid, _) =
                    broker_freigabe(t, approval_id, "integritaet_aufheben", nonce, befund_sha256)?;
                if verbraucht.contains(&aid) {
                    return Err(format!("Freigabe {aid} zweimal im Journal"));
                }
                verbraucht.push(aid);
                eff.push(Effekt::Verbrauchen(aid));
                eff.push(Effekt::System {
                    kind: "sandbox.integritaet_aufgehoben",
                    payload: json!({
                        "approval_id": aid, "nonce": nonce.as_str(),
                        "befund_sha256": befund_sha256.as_str(), "anker_n": anker_n,
                        "anker_sha256": anker_sha256.as_str(), "zeile_n": n,
                    }),
                });
            }
        }
    }
    Ok(eff)
}

/// Offene Auftraege nach einem Neustart des Harness: keiner laeuft mehr in diesem Prozess. Aufgaben
/// in `RUNNING` gehen nach `RECOVERY_REQUIRED` (S1, S5, E3); nie automatisch weiter.
fn aufraeumen(t: &TaskTx<'_, '_>, st: &Stand, eff: &mut Vec<Effekt>) -> Result<(), TaskError> {
    // AP 4 (Luecke S7): eine GCC-Kette, die nach einem Neustart des Harness offen ist, wird nie
    // fortgesetzt, auch wenn gerade kein Auftrag offen ist (Absturz zwischen zwei Schritten).
    for (kette, (task_id, offen)) in &st.ketten {
        if !*offen {
            continue;
        }
        let Some(task) = t.find(task_id)? else {
            continue;
        };
        if task.state.is_final() {
            continue;
        }
        eff.push(Effekt::Ereignis {
            task: task_id.clone(),
            kind: "sandbox.kette_abgebrochen",
            payload: json!({ "kette_id": kette, "grund": "Neustart des Harness" }),
        });
        eff.push(Effekt::Recovery {
            task: task_id.clone(),
            grund: format!(
                "GCC-Kette {kette} offen nach Neustart des Harness; nicht fortsetzen, neuer Lauf braucht eine neue Freigabe"
            ),
        });
    }
    for (job, js) in &st.jobs {
        let offen = matches!(
            js.phase,
            Phase::Angefordert | Phase::Gestartet | Phase::Beendet
        );
        if !offen {
            continue;
        }
        let Some(task) = t.find(&js.task)? else {
            continue;
        };
        if task.state.is_final() {
            continue;
        }
        if js.phase == Phase::Angefordert {
            eff.push(Effekt::Ereignis {
                task: js.task.clone(),
                kind: "sandbox.nicht_gestartet",
                payload: json!({ "job_id": job }),
            });
        }
        let schon = eff
            .iter()
            .any(|e| matches!(e, Effekt::Recovery { task, .. } if *task == js.task));
        if !schon {
            eff.push(Effekt::Recovery {
                task: js.task.clone(),
                grund: match js.phase {
                    Phase::Angefordert => {
                        format!("{job} laut Journal nicht gestartet; neuer Lauf braucht eine neue Freigabe")
                    }
                    _ => format!("{job} offen nach Neustart des Harness; Ergebnis unbekannt"),
                },
            });
        }
    }
    Ok(())
}

fn anwenden(t: &mut TaskTx<'_, '_>, eff: Vec<Effekt>) -> Result<(), TaskError> {
    let sys = Principal::System;
    for e in eff {
        match e {
            Effekt::Ereignis {
                task,
                kind,
                payload,
            } => {
                let final_state = t.find(&task)?.is_none_or(|x| x.state.is_final());
                if final_state {
                    let mut p = payload;
                    if let Value::Object(m) = &mut p {
                        m.insert("task_id".into(), json!(task));
                    }
                    t.record_system(kind, p, &sys)?;
                } else {
                    t.record(&task, kind, payload, &sys)?;
                }
            }
            Effekt::System { kind, payload } => {
                t.record_system(kind, payload, &sys)?;
            }
            Effekt::Recovery { task, grund } => {
                if t.find(&task)?
                    .is_some_and(|x| x.state == TaskState::Running)
                {
                    t.transition(
                        &task,
                        TaskState::RecoveryRequired,
                        proxy_tasks::TransitionInput {
                            reason: grund,
                            ..Default::default()
                        },
                        &sys,
                    )?;
                }
            }
            Effekt::Verbrauchen(aid) => {
                t.consume_approval(aid, BROKER_AUFGABE, &sys)?;
            }
        }
    }
    Ok(())
}

fn anker_schreiben(
    t: &mut TaskTx<'_, '_>,
    broker_id: &Hex32,
    pos: &JournalPos,
    grund: &str,
) -> Result<AnkerStand, TaskError> {
    t.record_system(
        "sandbox.anker",
        json!({ "broker_id": broker_id.as_str(), "n": pos.n, "sha256": pos.sha256.as_str(), "grund": grund }),
        &Principal::System,
    )?;
    Ok(AnkerStand {
        broker_id: broker_id.clone(),
        n: pos.n,
        sha256: pos.sha256.clone(),
    })
}

fn broker_fehler(e: SandboxFehler) -> HarnessFehler {
    HarnessFehler::Broker(e)
}

/// Liest die Zeilen `basis.n + 1 ..= Position`, ordnet sie zu und verankert die Position.
/// `zusatz` laeuft in derselben Transaktion (Ereignisse und Uebergaenge des Harness selbst).
/// `Ok(Err(text))`: eine Zeile passt nicht; nichts wurde geschrieben.
/// Was verankert wird (siehe [`verankern`]).
pub(crate) struct Verankerung<'a> {
    /// Verankerte Position, ab der gelesen wird.
    pub basis: &'a JournalPos,
    pub broker_id: &'a Hex32,
    /// Auftrag, den das Harness gerade selbst ausfuehrt.
    pub laufend: Option<&'a JobId>,
    /// Nach einem Neustart: offene Auftraege nach `RECOVERY_REQUIRED`.
    pub neustart: bool,
    /// Anlass (steht im Ereignis `sandbox.anker`).
    pub grund: &'a str,
}

pub(crate) fn verankern(
    tm: &mut TaskManager,
    dienst: &mut dyn SandboxDienst,
    v: Verankerung<'_>,
    zusatz: impl FnOnce(&mut TaskTx<'_, '_>) -> Result<(), TaskError>,
) -> Result<Result<AnkerStand, String>, HarnessFehler> {
    let Verankerung {
        basis,
        broker_id,
        laufend,
        neustart,
        grund,
    } = v;
    let ziel = dienst
        .position()
        .ok_or_else(|| HarnessFehler::NichtZulaessig("keine Journal-Position bekannt".into()))?;
    let texte = if ziel.n > basis.n {
        dienst
            .journal_zeilen(basis.n + 1, ziel.n)
            .map_err(broker_fehler)?
    } else {
        Vec::new()
    };
    let zeilen = match zeilen_pruefen(basis, &texte, &ziel) {
        Ok(z) => z,
        Err(text) => return Ok(Err(text)),
    };
    let r = tm.atomic(|t| {
        let mut st = stand_lesen(t.sql())?;
        let mut eff = match planen(t, &mut st, &zeilen, laufend) {
            Ok(e) => e,
            Err(text) => return Ok(Err(text)),
        };
        if neustart {
            aufraeumen(t, &st, &mut eff)?;
        }
        anwenden(t, eff)?;
        zusatz(t)?;
        let a = anker_schreiben(t, broker_id, &ziel, grund)?;
        Ok(Ok(a))
    })?;
    Ok(r)
}

fn befund_pruefen(
    befund: &Befund,
    sha: &Sha256Hex,
    pos: Option<&JournalPos>,
) -> Result<(), HarnessFehler> {
    if befund.sha256() != *sha {
        return Err(HarnessFehler::Protokoll(
            "befund_sha256 passt nicht zum Befund".into(),
        ));
    }
    if let Some(p) = pos {
        if p.n != befund.journal_n || p.sha256 != befund.journal_sha256 {
            return Err(HarnessFehler::Protokoll(
                "Befund und Journal-Position der Antwort widersprechen sich".into(),
            ));
        }
    }
    Ok(())
}

/// Hält einen Integritaetsbefund des Harness fest; Aufgaben in `RUNNING` gehen nach
/// `RECOVERY_REQUIRED` (S3-1 D).
fn integritaet_festhalten(
    tm: &mut TaskManager,
    grund: &str,
    befund: Option<(&Befund, &Sha256Hex)>,
) -> Result<(), HarnessFehler> {
    tm.atomic(|t| {
        let st = stand_lesen(t.sql())?;
        let mut eff = Vec::new();
        aufraeumen(t, &st, &mut eff)?;
        for e in eff.iter_mut() {
            if let Effekt::Recovery { grund: g, .. } = e {
                *g = format!("Integritaet des Broker-Journals: {grund}");
            }
        }
        anwenden(t, eff)?;
        t.record_system(
            "sandbox.integritaet",
            json!({
                "grund": grund,
                "befund": befund.map(|b| b.0),
                "befund_sha256": befund.map(|b| b.1.as_str()),
            }),
            &Principal::System,
        )?;
        Ok(())
    })?;
    Ok(())
}

fn lage_aus(m: &ModusErgebnis) -> Result<Lage, HarnessFehler> {
    Ok(match m.modus {
        Modus::Bereit => Lage::Bereit,
        Modus::Recovery => Lage::Recovery {
            job_id: m
                .offener_job
                .clone()
                .ok_or_else(|| HarnessFehler::Protokoll("recovery ohne Auftrag".into()))?,
            befund: m.befund.clone(),
            befund_sha256: m.befund_sha256.clone(),
        },
        Modus::OhneJournal => Lage::OhneJournal {
            befund: m.befund.clone(),
            befund_sha256: m.befund_sha256.clone(),
        },
        Modus::Integritaet => Lage::Integritaet {
            grund: m.befund.grund.clone(),
            befund: m.befund.clone(),
            befund_sha256: m.befund_sha256.clone(),
        },
        Modus::Abgleich => {
            return Err(HarnessFehler::Protokoll("Broker bleibt im Abgleich".into()))
        }
    })
}

/// Abgleich mit einem Broker im Modus `abgleich` (oder einem schon abgeglichenen Broker nach
/// einem Verbindungsverlust): Zeilen zuordnen, verankern, `abgleich_ende`, `oeffnen` verankern.
fn abgleich_fuehren(
    tm: &mut TaskManager,
    dienst: &mut dyn SandboxDienst,
    m: &ModusErgebnis,
    basis: &JournalPos,
    neustart: bool,
) -> Result<Lage, HarnessFehler> {
    let broker_id = m
        .broker_id()
        .ok_or_else(|| HarnessFehler::Protokoll("Broker ohne broker_id im Abgleich".into()))?;
    let v = Verankerung {
        basis,
        broker_id: &broker_id,
        laufend: None,
        neustart,
        grund: "abgleich",
    };
    let anker = match verankern(tm, dienst, v, |_| Ok(()))? {
        Ok(a) => a,
        Err(text) => return integritaet_nach_abweichung(tm, dienst, m, &text),
    };
    if m.modus != Modus::Abgleich {
        return lage_aus(m);
    }
    let e = dienst
        .abgleich_ende(&anker.position())
        .map_err(broker_fehler)?;
    befund_pruefen(&e.befund, &e.befund_sha256, dienst.position().as_ref())?;
    let basis = anker.position();
    let v = Verankerung {
        basis: &basis,
        broker_id: &broker_id,
        laufend: None,
        neustart: false,
        grund: "oeffnen",
    };
    match verankern(tm, dienst, v, |_| Ok(()))? {
        Ok(_) => lage_aus(&e),
        Err(text) => {
            integritaet_festhalten(tm, &text, Some((&e.befund, &e.befund_sha256)))?;
            Err(HarnessFehler::Integritaet(text))
        }
    }
}

fn integritaet_nach_abweichung(
    tm: &mut TaskManager,
    dienst: &mut dyn SandboxDienst,
    m: &ModusErgebnis,
    text: &str,
) -> Result<Lage, HarnessFehler> {
    if m.modus == Modus::Abgleich {
        let r = dienst
            .integritaet_melden(&m.befund_sha256)
            .map_err(broker_fehler)?;
        befund_pruefen(&r.befund, &r.befund_sha256, dienst.position().as_ref())?;
        integritaet_festhalten(tm, text, Some((&r.befund, &r.befund_sha256)))?;
        return Ok(Lage::Integritaet {
            grund: text.to_owned(),
            befund: r.befund,
            befund_sha256: r.befund_sha256,
        });
    }
    // Abgeglichener Broker: er nimmt keinen Befund mehr an. Das Harness haelt ihn fest und
    // verankert nicht weiter; jeder weitere Lauf wird abgelehnt (Anker != Position).
    integritaet_festhalten(tm, text, Some((&m.befund, &m.befund_sha256)))?;
    Ok(Lage::Integritaet {
        grund: text.to_owned(),
        befund: m.befund.clone(),
        befund_sha256: m.befund_sha256.clone(),
    })
}

/// Verbindet das Harness mit einem frisch gestarteten (oder neu verbundenen) Broker: `hello` mit
/// Anker, Abgleich der unbestaetigten Zeilen, `abgleich_ende`. Nach einem Neustart des Harness
/// laeuft kein Auftrag mehr: Aufgaben in `RUNNING` gehen nach `RECOVERY_REQUIRED`.
pub fn verbinden(
    tm: &mut TaskManager,
    dienst: &mut dyn SandboxDienst,
    token_hex: &str,
) -> Result<Lage, HarnessFehler> {
    let anker = anker_lesen(tm)?;
    let h = dienst
        .hello(token_hex, anker.as_ref().map(AnkerStand::anker).as_ref())
        .map_err(broker_fehler)?;
    befund_pruefen(&h.befund, &h.befund_sha256, dienst.position().as_ref())?;
    let m = h.modus_ergebnis();
    match m.modus {
        Modus::OhneJournal => Ok(lage_aus(&m)?),
        Modus::Integritaet => {
            integritaet_festhalten(tm, &m.befund.grund, Some((&m.befund, &m.befund_sha256)))?;
            lage_aus(&m)
        }
        Modus::Abgleich | Modus::Bereit | Modus::Recovery => {
            let broker_id = m.broker_id().ok_or_else(|| {
                HarnessFehler::Protokoll("Broker mit Journal ohne broker_id".into())
            })?;
            let basis = match &anker {
                Some(a) if a.broker_id == broker_id => a.position(),
                Some(_) => {
                    return integritaet_nach_abweichung(
                        tm,
                        dienst,
                        &m,
                        "broker_id weicht vom Anker ab",
                    )
                }
                None => JournalPos::leer(),
            };
            abgleich_fuehren(tm, dienst, &m, &basis, true)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Freigaben

/// Fordert eine an den Befund gebundene Broker-Freigabe an. Entscheiden darf nur ein Mensch
/// ([`TaskManager::decide`] mit `Principal::User`).
pub fn freigabe_anfordern(
    tm: &mut TaskManager,
    befund: &Befund,
    befund_sha256: &Sha256Hex,
    art: FreigabeArt,
    gueltig: Duration,
) -> Result<Approval, HarnessFehler> {
    befund_pruefen(befund, befund_sha256, None)?;
    if let FreigabeArt::Recover(j) = &art {
        if befund.offener_job != j.as_str() {
            return Err(HarnessFehler::NichtZulaessig(
                "Recovery nur fuer den offenen Auftrag des Befunds".into(),
            ));
        }
    }
    let nonce = Hex32::zufaellig().map_err(|e| HarnessFehler::NichtZulaessig(e.to_string()))?;
    let gueltig_ms = i64::try_from(gueltig.as_millis()).unwrap_or(i64::MAX);
    let sys = Principal::System;
    Ok(tm.atomic(|t| {
        if t.find(BROKER_AUFGABE)?.is_none() {
            t.create(
                BROKER_AUFGABE,
                "Sandbox-Broker (Journal, Integritaet, Recovery)",
                &sys,
            )?;
        }
        let inhalt = FreigabeInhalt {
            art: art.art().into(),
            aktion: art.aktion().into(),
            broker_id: befund.broker_id.clone(),
            befund_sha256: befund_sha256.clone(),
            journal_n: befund.journal_n,
            journal_sha256: befund.journal_sha256.clone(),
            nonce: nonce.clone(),
            gueltig_bis_ms: t.now_ms().saturating_add(gueltig_ms),
            job_id: match &art {
                FreigabeArt::Recover(j) => Some(j.clone()),
                _ => None,
            },
        };
        t.request_approval(BROKER_AUFGABE, &inhalt.json(), &sys)
    })?)
}

fn freigabe_holen(
    tm: &mut TaskManager,
    approval_id: i64,
    art: &str,
) -> Result<(Bindung, FreigabeInhalt), HarnessFehler> {
    let (a, jetzt) = tm.atomic(|t| Ok((t.approval(approval_id)?, t.now_ms())))?;
    if a.task_id != BROKER_AUFGABE || a.status != ApprovalStatus::Granted {
        return Err(HarnessFehler::Freigabe(format!(
            "Freigabe {approval_id} ist keine erteilte Broker-Freigabe ({})",
            a.status.as_str()
        )));
    }
    let inhalt = FreigabeInhalt::lesen(&a.subject)
        .ok_or_else(|| HarnessFehler::Freigabe("Inhalt der Freigabe unlesbar".into()))?;
    if inhalt.art != art {
        return Err(HarnessFehler::Freigabe(format!(
            "Freigabe {approval_id} ist {}, nicht {art}",
            inhalt.art
        )));
    }
    if jetzt > inhalt.gueltig_bis_ms {
        return Err(HarnessFehler::Freigabe(format!(
            "Freigabe {approval_id} ist abgelaufen"
        )));
    }
    Ok((
        Bindung {
            approval_id: approval_id.to_string(),
            nonce: inhalt.nonce.clone(),
            befund_sha256: inhalt.befund_sha256.clone(),
        },
        inhalt,
    ))
}

/// Genesis mit Freigabe (S3-1 A): neues Journal, Genesis-Zeile verankern, Abgleich beenden.
pub fn journal_anlegen(
    tm: &mut TaskManager,
    dienst: &mut dyn SandboxDienst,
    approval_id: i64,
) -> Result<Lage, HarnessFehler> {
    let (b, _) = freigabe_holen(tm, approval_id, "journal_genesis")?;
    let m = dienst.journal_anlegen(&b).map_err(broker_fehler)?;
    befund_pruefen(&m.befund, &m.befund_sha256, dienst.position().as_ref())?;
    abgleich_fuehren(tm, dienst, &m, &JournalPos::leer(), false)
}

/// Integritaet aufheben (`uebernehmen`): der Stand, an den die Freigabe gebunden ist, wird Basis;
/// die Aufhebungszeile wird zugeordnet und verankert, danach Abgleich wie nach einem Start.
pub fn integritaet_aufheben(
    tm: &mut TaskManager,
    dienst: &mut dyn SandboxDienst,
    approval_id: i64,
) -> Result<Lage, HarnessFehler> {
    let (b, inhalt) = freigabe_holen(tm, approval_id, "integritaet_aufheben")?;
    let m = dienst.integritaet_aufheben(&b).map_err(broker_fehler)?;
    befund_pruefen(&m.befund, &m.befund_sha256, dienst.position().as_ref())?;
    let basis = JournalPos {
        n: inhalt.journal_n,
        sha256: inhalt.journal_sha256,
    };
    abgleich_fuehren(tm, dienst, &m, &basis, false)
}

/// Recovery des offenen Auftrags mit Freigabe (S3-1 D, F). Der Auftrag wird nie wiederholt.
pub fn recover(
    tm: &mut TaskManager,
    dienst: &mut dyn SandboxDienst,
    approval_id: i64,
    grund: &str,
) -> Result<Lage, HarnessFehler> {
    let (b, inhalt) = freigabe_holen(tm, approval_id, "recover")?;
    let job = inhalt
        .job_id
        .ok_or_else(|| HarnessFehler::Freigabe("Recovery-Freigabe ohne Auftrag".into()))?;
    let anker = anker_lesen(tm)?
        .ok_or_else(|| HarnessFehler::NichtZulaessig("kein Anker: zuerst verbinden".into()))?;
    dienst.recover(&job, grund, &b).map_err(broker_fehler)?;
    let basis = anker.position();
    let v = Verankerung {
        basis: &basis,
        broker_id: &anker.broker_id,
        laufend: None,
        neustart: false,
        grund: "recover",
    };
    match verankern(tm, dienst, v, |_| Ok(()))? {
        Ok(_) => Ok(Lage::Bereit),
        Err(text) => {
            integritaet_festhalten(tm, &text, None)?;
            Err(HarnessFehler::Integritaet(text))
        }
    }
}

#[cfg(test)]
mod tests {
    //! Crash-Matrix aus S3-1 (Abschnitt 5) gegen das Broker-Modell. Nachweis fuer die Logik des
    //! Harness, nicht fuer den echten Broker (siehe `testbroker`).
    use super::*;
    use crate::harness::tests::{
        anker_ist_position, arten, bereiter_broker, bis_ready, info, lauf_mit, manager, mensch, JOB,
    };
    use crate::harness::{im_sandbox_ausfuehren, HarnessFehler};
    use crate::protokoll::StartAuftrag;
    use crate::testbroker::{TestBroker, TOKEN};
    use std::sync::atomic::AtomicBool;

    const STUNDE: Duration = Duration::from_secs(3600);

    fn neustart(b: &TestBroker) -> TestBroker {
        TestBroker::neu(Some(b.zeilen.clone()))
    }

    fn erteilen(tm: &mut TaskManager, befund: &Befund, sha: &Sha256Hex, art: FreigabeArt) -> i64 {
        let a = freigabe_anfordern(tm, befund, sha, art, STUNDE).expect("anfordern");
        tm.decide(a.id, true, &mensch()).expect("grant");
        a.id
    }

    fn status(tm: &TaskManager, aid: i64) -> ApprovalStatus {
        tm.approval(aid).expect("approval").status
    }

    fn system_arten(tm: &TaskManager) -> Vec<String> {
        tm.store()
            .events()
            .expect("events")
            .into_iter()
            .filter(|e| e.task_id.is_none())
            .map(|e| e.kind)
            .collect()
    }

    fn integritaet(l: &Lage) -> &str {
        match l {
            Lage::Integritaet { grund, .. } => grund,
            andere => panic!("Integritaet erwartet, nicht {andere:?}"),
        }
    }

    #[test]
    fn genesis_nur_mit_freigabe_und_nur_einmal() {
        let (_d, mut tm) = manager();
        let mut b = TestBroker::neu(None);
        let Lage::OhneJournal {
            befund,
            befund_sha256,
        } = verbinden(&mut tm, &mut b, TOKEN).expect("v")
        else {
            panic!("ohne Journal");
        };
        // ohne Entscheidung keine Genesis
        let a = freigabe_anfordern(
            &mut tm,
            &befund,
            &befund_sha256,
            FreigabeArt::JournalGenesis,
            STUNDE,
        )
        .expect("anfordern");
        assert!(matches!(
            journal_anlegen(&mut tm, &mut b, a.id),
            Err(HarnessFehler::Freigabe(_))
        ));
        assert!(b.zeilen.is_empty());
        // ein Agent darf nicht entscheiden
        assert!(tm
            .decide(a.id, true, &Principal::Agent("coder".into()))
            .is_err());
        tm.decide(a.id, true, &mensch()).expect("grant");
        assert_eq!(
            journal_anlegen(&mut tm, &mut b, a.id).expect("genesis"),
            Lage::Bereit
        );
        assert_eq!(status(&tm, a.id), ApprovalStatus::Consumed);
        assert!(anker_ist_position(&tm, &b));
        assert_eq!(b.zeilen.len(), 2, "genesis, oeffnen");
        // zweite Verwendung scheitert im Harness
        assert!(matches!(
            journal_anlegen(&mut tm, &mut b, a.id),
            Err(HarnessFehler::Freigabe(_))
        ));
        // falsche Art
        assert!(matches!(
            crate::abgleich::recover(&mut tm, &mut b, a.id, "x"),
            Err(HarnessFehler::Freigabe(_))
        ));
        assert!(system_arten(&tm).contains(&"sandbox.genesis".to_string()));
        assert!(tm.projection_matches_events().expect("rebuild"));
    }

    #[test]
    fn g1_freigabe_erteilt_absturz_vor_journal_anlegen() {
        let (_d, mut tm) = manager();
        let mut b = TestBroker::neu(None);
        let Lage::OhneJournal {
            befund,
            befund_sha256,
        } = verbinden(&mut tm, &mut b, TOKEN).expect("v")
        else {
            panic!()
        };
        let aid = erteilen(
            &mut tm,
            &befund,
            &befund_sha256,
            FreigabeArt::JournalGenesis,
        );
        // Broker neu: derselbe Befund, die Freigabe ist noch gueltig
        let mut b = TestBroker::neu(None);
        assert!(matches!(
            verbinden(&mut tm, &mut b, TOKEN).expect("v"),
            Lage::OhneJournal { .. }
        ));
        assert_eq!(
            journal_anlegen(&mut tm, &mut b, aid).expect("genesis"),
            Lage::Bereit
        );
    }

    #[test]
    fn g2_genesis_geschrieben_absturz_vor_anker() {
        let (_d, mut tm) = manager();
        let mut b = TestBroker::neu(None);
        let Lage::OhneJournal {
            befund,
            befund_sha256,
        } = verbinden(&mut tm, &mut b, TOKEN).expect("v")
        else {
            panic!()
        };
        let aid = erteilen(
            &mut tm,
            &befund,
            &befund_sha256,
            FreigabeArt::JournalGenesis,
        );
        let inhalt = FreigabeInhalt::lesen(&tm.approval(aid).expect("a").subject).expect("inhalt");
        // Broker schreibt Genesis, das Harness stuerzt vor dem Commit ab
        b.journal_anlegen(&Bindung {
            approval_id: aid.to_string(),
            nonce: inhalt.nonce,
            befund_sha256: inhalt.befund_sha256,
        })
        .expect("genesis");
        assert_eq!(status(&tm, aid), ApprovalStatus::Granted);
        let mut b = neustart(&b);
        assert_eq!(verbinden(&mut tm, &mut b, TOKEN).expect("v"), Lage::Bereit);
        assert_eq!(status(&tm, aid), ApprovalStatus::Consumed);
        assert!(anker_ist_position(&tm, &b));
    }

    #[test]
    fn g3_genesis_ohne_passende_freigabe_ist_integritaet() {
        let (_d, mut tm) = manager();
        // Journal eines anderen Harness (Event Store leer): Genesis-Freigabe unbekannt (auch X4)
        let (_d2, mut fremd) = manager();
        let b = bereiter_broker(&mut fremd);
        let mut b = neustart(&b);
        let l = verbinden(&mut tm, &mut b, TOKEN).expect("v");
        assert!(integritaet(&l).contains("Freigabe"), "{l:?}");
        assert!(system_arten(&tm).contains(&"sandbox.integritaet".to_string()));
        assert_eq!(anker_lesen(&tm).expect("a"), None);
        // der Broker nimmt keinen Auftrag an
        bis_ready(&mut tm, "t");
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "t",
            &mut b,
            &lauf_mit(JOB),
            &info(),
            &AtomicBool::new(false),
        );
        assert!(matches!(r, Err(HarnessFehler::NichtZulaessig(_))));
    }

    #[test]
    fn s1_absicht_ohne_start_zeile() {
        let (_d, mut tm) = manager();
        let b = bereiter_broker(&mut tm);
        let approval = bis_ready(&mut tm, "s1");
        // Absicht und RUNNING committet, Absturz vor dem Start
        tm.atomic(|t| {
            t.record(
                "s1",
                "sandbox.angefordert",
                json!({"job_id": JOB, "approval_id": approval.to_string(),
                "programm": "hallo", "warten": "hauptprozess"}),
                &Principal::System,
            )?;
            t.transition(
                "s1",
                TaskState::Running,
                proxy_tasks::TransitionInput {
                    reason: "x".into(),
                    ..Default::default()
                },
                &Principal::System,
            )?;
            Ok(())
        })
        .expect("absicht");
        let mut b = neustart(&b);
        assert_eq!(verbinden(&mut tm, &mut b, TOKEN).expect("v"), Lage::Bereit);
        assert_eq!(tm.get("s1").expect("t").state, TaskState::RecoveryRequired);
        assert!(arten(&tm, "s1").contains(&"sandbox.nicht_gestartet".to_string()));
        assert!(anker_ist_position(&tm, &b));
    }

    /// Absturz nach `phase` (Broker hat geschrieben, Antwort verloren), Neustart von Broker und
    /// Harness-Verbindung. Ergebnis: Lage und Arten des Tasks.
    fn absturz_nach(phase: &'static str) -> (tempfile::TempDir, TaskManager, TestBroker, Lage) {
        let (d, mut tm) = manager();
        let mut b = bereiter_broker(&mut tm);
        bis_ready(&mut tm, "x");
        b.verloren_nach = Some(phase);
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "x",
            &mut b,
            &lauf_mit(JOB),
            &info(),
            &AtomicBool::new(false),
        );
        assert!(matches!(r, Err(HarnessFehler::BrokerVerloren(_))));
        let mut b = neustart(&b);
        let l = verbinden(&mut tm, &mut b, TOKEN).expect("verbinden");
        assert_eq!(tm.get("x").expect("t").state, TaskState::RecoveryRequired);
        assert!(anker_ist_position(&tm, &b), "{phase}: alles verankert");
        (d, tm, b, l)
    }

    #[test]
    fn s2_bis_s4_start_bestaetigt_ergebnis_unbekannt() {
        let (_d, mut tm, mut b, l) = absturz_nach("start");
        assert!(arten(&tm, "x").contains(&"sandbox.start_aus_journal".to_string()));
        let Lage::Recovery {
            job_id,
            befund,
            befund_sha256,
        } = l
        else {
            panic!("recovery erwartet: {l:?}")
        };
        assert_eq!(job_id.as_str(), JOB);
        // kein Start in recovery
        bis_ready(&mut tm, "y");
        let r = im_sandbox_ausfuehren(
            &mut tm,
            "y",
            &mut b,
            &lauf_mit("55555555-2222-4333-8444-555555555555"),
            &info(),
            &AtomicBool::new(false),
        );
        assert!(
            matches!(
                r,
                Err(HarnessFehler::Abgelehnt {
                    endzustand: TaskState::Blocked,
                    ..
                })
            ),
            "{r:?}"
        );
        // Recovery nur mit Freigabe fuer genau diesen Auftrag
        let falsch = JobId::neu("66666666-2222-4333-8444-555555555555").expect("id");
        assert!(freigabe_anfordern(
            &mut tm,
            &befund,
            &befund_sha256,
            FreigabeArt::Recover(falsch),
            STUNDE
        )
        .is_err());
        let aid = erteilen(
            &mut tm,
            &befund,
            &befund_sha256,
            FreigabeArt::Recover(job_id),
        );
        assert_eq!(
            crate::abgleich::recover(&mut tm, &mut b, aid, "Absturz geprueft").expect("recover"),
            Lage::Bereit
        );
        assert_eq!(status(&tm, aid), ApprovalStatus::Consumed);
        assert!(anker_ist_position(&tm, &b));
        // Replay derselben Freigabe scheitert
        assert!(crate::abgleich::recover(&mut tm, &mut b, aid, "nochmal").is_err());
        assert!(tm.projection_matches_events().expect("rebuild"));
    }

    #[test]
    fn e1_ende_unbestaetigt() {
        let (_d, tm, _b, l) = absturz_nach("wait");
        let a = arten(&tm, "x");
        assert!(a.contains(&"sandbox.ende_aus_journal".to_string()), "{a:?}");
        assert!(matches!(l, Lage::Recovery { .. }));
    }

    #[test]
    fn r1_release_unbestaetigt() {
        let (_d, tm, _b, l) = absturz_nach("release");
        let a = arten(&tm, "x");
        assert!(
            a.contains(&"sandbox.release_aus_journal".to_string()),
            "{a:?}"
        );
        assert_eq!(l, Lage::Bereit);
    }

    #[test]
    fn v1_recover_geschrieben_absturz_vor_anker() {
        let (_d, mut tm, mut b, l) = absturz_nach("start");
        let Lage::Recovery {
            job_id,
            befund,
            befund_sha256,
        } = l
        else {
            panic!()
        };
        let aid = erteilen(
            &mut tm,
            &befund,
            &befund_sha256,
            FreigabeArt::Recover(job_id),
        );
        b.verloren_nach = Some("recover");
        assert!(crate::abgleich::recover(&mut tm, &mut b, aid, "x").is_err());
        assert_eq!(status(&tm, aid), ApprovalStatus::Granted);
        let mut b = neustart(&b);
        assert_eq!(verbinden(&mut tm, &mut b, TOKEN).expect("v"), Lage::Bereit);
        assert_eq!(status(&tm, aid), ApprovalStatus::Consumed);
        assert!(system_arten(&tm).contains(&"sandbox.recover".to_string()));
    }

    #[test]
    fn x1_bis_x3_manipulation_ist_integritaet() {
        // X1 Journal geloescht
        let (_d, mut tm) = manager();
        let _ = bereiter_broker(&mut tm);
        let mut b = TestBroker::neu(None);
        assert_eq!(
            integritaet(&verbinden(&mut tm, &mut b, TOKEN).expect("v")),
            "journal_fehlt"
        );
        // X2 gekuerzt
        let (_d, mut tm) = manager();
        let b0 = bereiter_broker(&mut tm);
        let mut z = b0.zeilen.clone();
        z.pop();
        let mut b = TestBroker::neu(Some(z));
        assert_eq!(
            integritaet(&verbinden(&mut tm, &mut b, TOKEN).expect("v")),
            "journal_kuerzer_als_anker"
        );
        // X3 neu geschrieben (gleiche Laenge, anderer Inhalt der letzten Zeile)
        let (_d, mut tm) = manager();
        let b0 = bereiter_broker(&mut tm);
        let mut z = b0.zeilen.clone();
        let letzte = z.pop().expect("zeile");
        z.push(letzte.replace("0.4.0", "0.4.1"));
        let mut b = TestBroker::neu(Some(z));
        assert_eq!(
            integritaet(&verbinden(&mut tm, &mut b, TOKEN).expect("v")),
            "hash_abweichend"
        );
        // gefaelschte, aber verkettete start-Zeile ohne Absicht
        let (_d, mut tm) = manager();
        let mut b0 = bereiter_broker(&mut tm);
        let s = StartAuftrag {
            job_id: JobId::neu(JOB).expect("id"),
            approval_id: "999".into(),
            programm: crate::protokoll::Programmname::neu("hallo").expect("p"),
            argv: vec![],
            grenzen: None,
            warten: crate::protokoll::Warten::Job,
            kette_id: None,
        };
        crate::harness::SandboxDienst::start(&mut b0, &s).expect("start am Harness vorbei");
        let mut b = neustart(&b0);
        let l = verbinden(&mut tm, &mut b, TOKEN).expect("v");
        assert!(integritaet(&l).contains("ohne Absicht"), "{l:?}");
    }

    #[test]
    fn integritaet_aufheben_und_neu_beginnen() {
        // uebernehmen
        let (_d, mut tm) = manager();
        let b0 = bereiter_broker(&mut tm);
        let mut z = b0.zeilen.clone();
        z.pop();
        let mut b = TestBroker::neu(Some(z));
        let Lage::Integritaet {
            befund,
            befund_sha256,
            ..
        } = verbinden(&mut tm, &mut b, TOKEN).expect("v")
        else {
            panic!()
        };
        let aid = erteilen(
            &mut tm,
            &befund,
            &befund_sha256,
            FreigabeArt::IntegritaetAufheben,
        );
        assert_eq!(
            integritaet_aufheben(&mut tm, &mut b, aid).expect("aufheben"),
            Lage::Bereit
        );
        assert_eq!(status(&tm, aid), ApprovalStatus::Consumed);
        assert!(anker_ist_position(&tm, &b));
        assert!(system_arten(&tm).contains(&"sandbox.integritaet_aufgehoben".to_string()));
        // danach laeuft ein Auftrag wieder
        bis_ready(&mut tm, "n");
        im_sandbox_ausfuehren(
            &mut tm,
            "n",
            &mut b,
            &lauf_mit(JOB),
            &info(),
            &AtomicBool::new(false),
        )
        .expect("lauf");

        // neu beginnen: altes Journal wird archiviert, nie geloescht
        let (_d, mut tm) = manager();
        let b0 = bereiter_broker(&mut tm);
        let alt = b0.zeilen.clone();
        let mut z = alt.clone();
        z.pop();
        let mut b = TestBroker::neu(Some(z));
        let Lage::Integritaet {
            befund,
            befund_sha256,
            ..
        } = verbinden(&mut tm, &mut b, TOKEN).expect("v")
        else {
            panic!()
        };
        let aid = erteilen(
            &mut tm,
            &befund,
            &befund_sha256,
            FreigabeArt::JournalGenesis,
        );
        assert_eq!(
            journal_anlegen(&mut tm, &mut b, aid).expect("neu"),
            Lage::Bereit
        );
        assert_eq!(b.archiv.len(), 1);
        assert!(anker_ist_position(&tm, &b));
        assert_ne!(
            anker_lesen(&tm).expect("a").expect("a").broker_id.as_str(),
            befund.broker_id
        );
    }

    #[test]
    fn f5_migration_psb1_journal() {
        // Kopie eines psb/1-Journals (Testdaten): Integritaet journal_v1, Neubeginn mit Freigabe
        let v1 = vec![
            r#"{"n":1,"vor":"0000000000000000000000000000000000000000000000000000000000000000","zeit":"2026-12-01T10:00:00.000Z","art":"oeffnen","konfig_sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855","broker":"0.3.0"}"#.to_string(),
        ];
        let (_d, mut tm) = manager();
        let mut b = TestBroker::neu(Some(v1.clone()));
        let l = verbinden(&mut tm, &mut b, TOKEN).expect("v");
        assert_eq!(integritaet(&l), "journal_v1");
        let Lage::Integritaet {
            befund,
            befund_sha256,
            ..
        } = l
        else {
            panic!()
        };
        // Aufheben (uebernehmen) ist fuer psb/1 nicht moeglich
        let a = erteilen(
            &mut tm,
            &befund,
            &befund_sha256,
            FreigabeArt::IntegritaetAufheben,
        );
        assert!(integritaet_aufheben(&mut tm, &mut b, a).is_err());
        let aid = erteilen(
            &mut tm,
            &befund,
            &befund_sha256,
            FreigabeArt::JournalGenesis,
        );
        assert_eq!(
            journal_anlegen(&mut tm, &mut b, aid).expect("migration"),
            Lage::Bereit
        );
        assert_eq!(b.archiv, vec![v1], "altes Journal unveraendert archiviert");
        let g = &b.zeilen[0];
        assert!(g.contains("\"vorgaenger_n\":1"), "{g}");
    }

    #[test]
    fn abgelaufene_freigabe() {
        let (_d, mut tm) = manager();
        let mut b = TestBroker::neu(None);
        let Lage::OhneJournal {
            befund,
            befund_sha256,
        } = verbinden(&mut tm, &mut b, TOKEN).expect("v")
        else {
            panic!()
        };
        let a = freigabe_anfordern(
            &mut tm,
            &befund,
            &befund_sha256,
            FreigabeArt::JournalGenesis,
            Duration::ZERO,
        )
        .expect("anfordern");
        tm.decide(a.id, true, &mensch()).expect("grant");
        std::thread::sleep(Duration::from_millis(5));
        assert!(matches!(
            journal_anlegen(&mut tm, &mut b, a.id),
            Err(HarnessFehler::Freigabe(_))
        ));
        assert!(b.zeilen.is_empty());
    }
}
