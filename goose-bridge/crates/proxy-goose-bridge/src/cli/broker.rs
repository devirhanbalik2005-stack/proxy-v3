//! AP 4.J-a, J-V4 (Plan `ap4/AP4_4J_PLAN.md`, D-J4, ADR-026): Befehle `broker` für den Menschen,
//! der einen im Prüflauf unterbrochenen Workflow wieder lauffähig macht (Teil von E-6).
//!
//! - `broker zeigen`: startet den Broker, gleicht ihn ab (wie jeder Start: Anker, Aufträge nach
//!   einem Neustart nach `RECOVERY_REQUIRED`) und zeigt die Lage, den SHA-256 des Befunds und den
//!   Prüf-Task des offenen Auftrags. Entscheidet nichts.
//! - `broker recover`: in **einem** Prozess mit **einem** Broker: Freigabe an den Befund gebunden
//!   anfordern (System, `proxy_sandbox::abgleich::freigabe_anfordern`, wie E2E-11), Befund zeigen,
//!   Bestätigung des Menschen (`--von`, Pflicht) über die Standardeingabe: die ersten
//!   [`BESTAETIGUNG_ZEICHEN`] Zeichen des SHA-256 des Befunds (oder der ganze), innerhalb der
//!   Frist. Dann
//!   [`crate::wiederaufnahme::broker_recover`]: `recover` (nie eine Wiederholung des Auftrags),
//!   Prüf-Task nach `FAILED`. Jede andere Eingabe zieht die Freigabe zurück; nichts ändert sich.
//!
//! Warum ein Prozess: Jeder Start des Brokers schreibt nach dem Abgleich eine Zeile `oeffnen` ins
//! Journal; der Befund (Journalposition) und damit sein SHA-256 ändern sich mit jedem Prozess, und
//! der Broker nimmt eine Freigabe nur für den aktuellen Befund an. Getrennte Befehle für
//! Anfordern, Freigeben und Ausführen kämen nie zum Ziel; Bindung und Sperre des Event Store
//! (R-2: ein Harness-Prozess) bleiben unverändert.
//!
//! Wurde die Recovery schon ausgeführt und blieb der Prüf-Task offen (Abbruch dazwischen), schließt
//! `broker recover` in der Lage `Bereit` nur den Prüf-Task. Genesis des Journals und Aufheben der
//! Integrität bleiben ohne Befehl (D-J4, E-6). Den Broker startet nur das Programm über
//! [`super::BrokerQuelle::abgleichen`] (G-4).

use std::io::{BufRead, Write};
use std::path::Path;
use std::time::Duration;

use proxy_sandbox::abgleich::{freigabe_anfordern, FreigabeArt, FreigabeInhalt, Lage};
use proxy_tasks::{Principal, TaskManager};
use serde_json::{json, Value};

use super::{
    ausgeben, broker_angaben, mensch, noetig, optionen, vorhandene_db, wert, BrokerQuelle,
};
use crate::arbeitsplan::{self, MAX_GRUND};
use crate::wiederaufnahme::{self, Pruefauftrag};

/// Frist für die Bestätigung ohne `--frist-s` (Gültigkeit der Freigabe), in Sekunden.
pub const STANDARD_FRIST_S: u64 = 600;
/// Längste Frist (eine Stunde).
pub const MAX_FRIST_S: u64 = 3_600;
/// So viele Zeichen des SHA-256 des Befunds tippt der Mensch zur Bestätigung.
pub const BESTAETIGUNG_ZEICHEN: usize = 16;

fn ablage_oeffnen(db: &Path) -> Result<proxy_sandbox::ablage::Ablage, String> {
    proxy_sandbox::ablage::oeffnen(db).map_err(|e| e.to_string())
}

fn broker_pflicht(o: &[(&str, &str)]) -> Result<super::BrokerAngaben, String> {
    broker_angaben(o)?.ok_or_else(|| "--broker and --broker-konfig are required".to_owned())
}

fn lage_name(l: &Lage) -> &'static str {
    match l {
        Lage::Bereit => "bereit",
        Lage::Recovery { .. } => "recovery",
        Lage::OhneJournal { .. } => "ohne_journal",
        Lage::Integritaet { .. } => "integritaet",
    }
}

/// Workflow über dem Prüf-Task (Prüf-Task → Schritt → Workflow), für den nächsten Befehl.
fn workflow_von(tm: &TaskManager, a: &Pruefauftrag) -> Option<String> {
    let eltern = a.eltern.as_deref()?;
    let t = tm.get(eltern).ok()?;
    Some(t.parent_id.unwrap_or(t.id))
}

/// Prüfauftrag mit Workflow und den laufenden Schritten des Workflow (der Event Store hält nicht
/// fest, welcher Schritt einen Prüflauf verlangt hat; mit K = 1 läuft genau einer).
fn auftrag_json(tm: &TaskManager, a: Option<&Pruefauftrag>) -> Value {
    match a {
        None => Value::Null,
        Some(a) => {
            let mut v = a.als_json();
            let wf = workflow_von(tm, a);
            let laufend: Vec<String> = wf
                .as_deref()
                .and_then(|wf| arbeitsplan::schritt_tasks(tm, wf).ok())
                .map(|m| {
                    m.into_values()
                        .filter(|t| t.state == proxy_tasks::TaskState::Running)
                        .map(|t| t.id)
                        .collect()
                })
                .unwrap_or_default();
            v["workflow"] = json!(wf);
            v["schritte_laufend"] = json!(laufend);
            v
        }
    }
}

/// `broker zeigen --db --broker --broker-konfig`
pub(super) fn zeigen(
    args: &[String],
    out: &mut dyn Write,
    quelle: &dyn BrokerQuelle,
) -> Result<i32, String> {
    let o = optionen(args, &["db", "broker", "broker-konfig"])?;
    let db = vorhandene_db(&o)?;
    let angaben = broker_pflicht(&o)?;
    let mut ablage = ablage_oeffnen(&db)?;
    let tm = ablage.tm();
    let broker = quelle.abgleichen(&angaben, tm)?;
    let lage = broker.lage().clone();
    drop(broker);
    let mut v = json!({ "lage": lage_name(&lage) });
    match &lage {
        Lage::Bereit => {
            v["naechster_schritt"] = json!("nothing to recover; continue with proxy-goose schritt");
        }
        Lage::Recovery {
            job_id,
            befund_sha256,
            ..
        } => {
            let a = wiederaufnahme::pruefauftrag(tm, job_id.as_str())?;
            v["job_id"] = json!(job_id.as_str());
            v["befund_sha256"] = json!(befund_sha256.as_str());
            v["pruefauftrag"] = auftrag_json(tm, a.as_ref());
            v["naechster_schritt"] = json!(
                "proxy-goose broker recover --von <name> --grund <text> (a human confirms the \
                 finding it shows)"
            );
        }
        Lage::OhneJournal { befund_sha256, .. } => {
            v["befund_sha256"] = json!(befund_sha256.as_str());
            v["naechster_schritt"] =
                json!("the broker has no journal; journal genesis has no command yet (E-6)");
        }
        Lage::Integritaet {
            grund,
            befund_sha256,
            ..
        } => {
            v["grund"] = json!(grund);
            v["befund_sha256"] = json!(befund_sha256.as_str());
            v["naechster_schritt"] = json!(
                "journal and event store do not match; lifting the integrity state has no \
                 command yet (E-6)"
            );
        }
    }
    ausgeben(out, &v)?;
    Ok(0)
}

/// Nach einer Recovery offen gebliebene Prüf-Tasks schließen (Abbruch zwischen `recover` und dem
/// Schließen): je Ereignis `sandbox.recover`, dessen Prüf-Task noch `RECOVERY_REQUIRED` ist.
fn nachholen(tm: &mut TaskManager) -> Result<Vec<Pruefauftrag>, String> {
    let mut aus = Vec::new();
    for id in wiederaufnahme::recovery_freigaben(tm)? {
        let (a, geschlossen) = wiederaufnahme::pruef_task_schliessen(tm, id)?;
        if geschlossen {
            aus.push(a);
        }
    }
    Ok(aus)
}

/// `broker recover --db --von --grund --broker --broker-konfig [--frist-s]` (siehe Modul).
pub(super) fn recover(
    args: &[String],
    eingabe: Option<&mut dyn BufRead>,
    out: &mut dyn Write,
    err: &mut dyn Write,
    quelle: &dyn BrokerQuelle,
) -> Result<i32, String> {
    let o = optionen(
        args,
        &["db", "von", "grund", "broker", "broker-konfig", "frist-s"],
    )?;
    let db = vorhandene_db(&o)?;
    // KJ-4.3: `--von` ist Pflicht (kein Name aus der Umgebung)
    let von = mensch(Some(noetig(&o, "von")?))?;
    let grund = arbeitsplan::text_lesen(noetig(&o, "grund")?, MAX_GRUND, "--grund")?;
    let angaben = broker_pflicht(&o)?;
    let frist = match wert(&o, "frist-s") {
        None => STANDARD_FRIST_S,
        Some(t) => t
            .parse::<u64>()
            .ok()
            .filter(|s| (1..=MAX_FRIST_S).contains(s))
            .ok_or_else(|| format!("--frist-s {t:?}: 1 to {MAX_FRIST_S} seconds"))?,
    };
    let eingabe =
        eingabe.ok_or("broker recover needs the confirmation of a human on standard input")?;
    let mut ablage = ablage_oeffnen(&db)?;
    let tm = ablage.tm();
    let mut broker = quelle.abgleichen(&angaben, tm)?;
    let (job_id, befund, befund_sha256) = match broker.lage().clone() {
        Lage::Recovery {
            job_id,
            befund,
            befund_sha256,
        } => (job_id, befund, befund_sha256),
        Lage::Bereit => {
            drop(broker);
            let nachgeholt = nachholen(tm)?;
            if nachgeholt.is_empty() {
                return Err("the sandbox broker has no open job; nothing to recover".into());
            }
            ausgeben(
                out,
                &json!({
                    "lage": "bereit",
                    "nachgeholt": nachgeholt.iter().map(|a| auftrag_json(tm, Some(a)))
                        .collect::<Vec<_>>(),
                }),
            )?;
            return Ok(0);
        }
        andere => {
            return Err(format!(
                "the sandbox broker is in state {}; recover only helps with an open job",
                lage_name(&andere)
            ))
        }
    };
    let auftrag = wiederaufnahme::pruefauftrag(tm, job_id.as_str())?;
    let a = freigabe_anfordern(
        tm,
        &befund,
        &befund_sha256,
        FreigabeArt::Recover(job_id.clone()),
        Duration::from_secs(frist),
    )
    .map_err(|e| e.to_string())?;
    let gueltig_bis = FreigabeInhalt::lesen(&a.subject)
        .map(|i| i.gueltig_bis_ms)
        .ok_or("the new approval has no readable content")?;
    let sha = befund_sha256.as_str();
    let teil = &sha[..BESTAETIGUNG_ZEICHEN];
    let pruef = auftrag
        .as_ref()
        .map(|p| {
            format!(
                "check task {} (workflow {}), state {}",
                p.pruef_task,
                workflow_von(tm, p).unwrap_or_default(),
                p.zustand.as_str()
            )
        })
        .unwrap_or_else(|| "no task in the event store requested it".into());
    writeln!(
        err,
        "open job of the sandbox broker: {}\n{pruef}\nfinding sha256: {sha}\napproval {}: the \
         broker marks the job as done, it is never run again; the check task becomes FAILED.\n\
         To approve as {von}, type the first {BESTAETIGUNG_ZEICHEN} characters of the finding \
         sha256 ({frist} s); anything else cancels:",
        job_id.as_str(),
        a.id
    )
    .map_err(|e| e.to_string())?;
    err.flush().map_err(|e| e.to_string())?;
    let mut zeile = String::new();
    eingabe
        .read_line(&mut zeile)
        .map_err(|e| format!("standard input: {e}"))?;
    let abbrechen = |tm: &mut TaskManager, warum: &str| -> Result<i32, String> {
        tm.cancel_approval(a.id, &Principal::System)
            .map_err(|e| e.to_string())?;
        Err(format!(
            "{warum}; approval {} withdrawn, nothing recovered",
            a.id
        ))
    };
    let antwort = zeile.trim();
    if antwort != teil && antwort != sha {
        return abbrechen(tm, "the confirmation does not match the finding");
    }
    if tm.store().now_ms() > gueltig_bis {
        return abbrechen(tm, "the time for the confirmation has passed");
    }
    tm.decide(a.id, true, &Principal::User(von.clone()))
        .map_err(|e| e.to_string())?;
    let nachher = wiederaufnahme::broker_recover(tm, broker.dienst(), a.id, &grund)?;
    drop(broker);
    let wf = workflow_von(tm, &nachher);
    ausgeben(
        out,
        &json!({
            "approval_id": a.id,
            "von": von,
            "job_id": job_id.as_str(),
            "befund_sha256": sha,
            "lage": "bereit",
            "pruefauftrag": auftrag_json(tm, Some(&nachher)),
            "naechster_schritt": match wf {
                Some(wf) => format!(
                    "proxy-goose schritt --task {wf} (the step continues in its session; a new \
                     check run needs a new draw)"
                ),
                None => "the broker is ready".to_owned(),
            },
        }),
    )?;
    Ok(0)
}
