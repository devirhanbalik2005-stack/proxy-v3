//! ADR-049: `proxy-goose shell` und `uebernahme`: was ein Mensch zur Projekt-Shell eines Auftrags
//! entscheidet.
//!
//! `shell vorlegen` fragt den Broker nach seiner Shell und legt die Angabe dazu vor ([`crate::shell::angabe`]);
//! `uebernahme zeigen` nennt die Liste, die der Ablauf vor der Übernahme vorgelegt hat, mit jedem
//! Unterschied. Entschieden wird jeweils genau eine Fassung, benannt mit ihrem ganzen SHA-256. Nichts davon
//! startet ein Programm oder schreibt ins Projekt.

use std::io::Write;

use proxy_sandbox::protokoll::Sha256Hex;
use proxy_tasks::check_plan::MAX_CHECK_PLAN_VALIDITY_MS;
use proxy_tasks::shell_access::MAX_SHELL_CALLS;
use proxy_tasks::{Approval, ApprovalStatus, Principal, ShellGrant, TaskManager};
use serde_json::{json, Value};

use super::{ausgeben, broker_angaben, lesend, mensch, noetig, optionen, vorhandene_db, wert};
use super::{BrokerQuelle, Optionen};
use crate::shellkopie;

fn als_json(wf: &str, g: &ShellGrant) -> Value {
    json!({
        "task_id": wf,
        "sha256": g.sha256,
        "status": g.status.as_str(),
        "angabe": g.statement,
        "verbraucht": g.used,
    })
}

fn freigabe(tm: &TaskManager, wf: &str) -> Result<ShellGrant, String> {
    tm.shell_grant(wf)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Für {wf} wurde keine Projekt-Shell vorgelegt."))
}

/// `shell vorlegen --db --task --broker --broker-konfig`: Angabe zur Shell für das Projekt des Auftrags,
/// [`MAX_SHELL_CALLS`] Kommandos und 24 Stunden.
pub(super) fn vorlegen(
    args: &[String],
    out: &mut dyn Write,
    quelle: &dyn BrokerQuelle,
) -> Result<i32, String> {
    let o = optionen(args, &["db", "task", "broker", "broker-konfig"])?;
    let db = vorhandene_db(&o)?;
    let wf = noetig(&o, "task")?;
    let broker = broker_angaben(&o)?.ok_or("--broker und --broker-konfig sind nötig.")?;
    let mut ablage = super::aufgaben::ablage_oeffnen(&db)?;
    let tm = ablage.tm();
    let projekt = crate::projekt::ausgangslage(tm, wf)?
        .map(|a| a.projekt)
        .ok_or_else(|| format!("Der Auftrag {wf} nennt kein Projekt."))?;
    if projekt.arbeitsbereich.is_none() {
        return Err(format!(
            "Der Auftrag {wf} entstand ohne Arbeitsordner. Eine Projekt-Shell gibt es nur mit einem."
        ));
    }
    let mut zugang = quelle.starten(&broker, tm)?;
    let shell = zugang
        .shell()
        .map_err(|g| format!("Der Broker bietet keine Projekt-Shell: {g}"))?;
    let konfig = zugang.verbinden(tm)?.info.konfig_sha256;
    drop(zugang);
    let angabe = crate::shell::angabe(
        wf,
        &projekt.ordner,
        MAX_SHELL_CALLS,
        tm.store().now_ms() + MAX_CHECK_PLAN_VALIDITY_MS,
        &konfig,
        &shell,
    )?;
    tm.present_shell(wf, &angabe, &Principal::System)
        .map_err(|e| e.to_string())?;
    ausgeben(out, &als_json(wf, &freigabe(tm, wf)?))?;
    Ok(0)
}

/// `shell zeigen --db --task`: die letzte Angabe und ihr Stand; nur lesen.
pub(super) fn zeigen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task"])?;
    let wf = noetig(&o, "task")?;
    let g = freigabe(&lesend(&vorhandene_db(&o)?)?, wf)?;
    ausgeben(out, &als_json(wf, &g))?;
    Ok(0)
}

/// SHA-256 und Name des Menschen zu einer Entscheidung.
fn wer_und_was<'a>(o: &Optionen<'a>) -> Result<(&'a str, String), String> {
    let sha = noetig(o, "sha256")?;
    Sha256Hex::neu(sha).map_err(|_| format!("--sha256 {sha:?}: 64 lowercase hex digits"))?;
    Ok((sha, mensch(wert(o, "von"))?))
}

fn offen(status: ApprovalStatus) -> Result<(), String> {
    match status {
        ApprovalStatus::Pending => Ok(()),
        s => Err(format!("Darüber ist schon entschieden ({}).", s.as_str())),
    }
}

/// `shell freigeben|ablehnen --db --task --sha256 [--von]`.
pub(super) fn entscheiden(args: &[String], frei: bool, out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task", "sha256", "von"])?;
    let wf = noetig(&o, "task")?;
    let (sha, von) = wer_und_was(&o)?;
    let mut ablage = super::aufgaben::ablage_oeffnen(&vorhandene_db(&o)?)?;
    let tm = ablage.tm();
    let g = freigabe(tm, wf)?;
    if g.sha256 != sha {
        return Err(format!(
            "Die zuletzt vorgelegte Angabe zur Shell von {wf} hat den SHA-256 {}.",
            g.sha256
        ));
    }
    offen(g.status)?;
    tm.decide(g.approval_id, frei, &Principal::User(von))
        .map_err(|e| e.to_string())?;
    ausgeben(out, &als_json(wf, &freigabe(tm, wf)?))?;
    Ok(0)
}

/// Die zuletzt vorgelegte Liste mit ihrem SHA-256.
fn liste(tm: &TaskManager, wf: &str) -> Result<(Value, String, Approval), String> {
    let (l, a) = tm
        .latest_takeover(wf)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Zu {wf} gibt es keine Übernahme, die eine Zustimmung braucht."))?;
    let sha = proxy_tasks::takeover_sha256(wf, &l);
    Ok((l, sha, a))
}

/// `uebernahme zeigen --db --task`: jede Datei mit ihrem Unterschied; nur lesen. `Err`: Die Liste passt
/// nicht mehr zu Projekt und Arbeitskopie.
pub(super) fn uebernahme_zeigen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task"])?;
    let wf = noetig(&o, "task")?;
    let tm = lesend(&vorhandene_db(&o)?)?;
    let (l, sha, a) = liste(&tm, wf)?;
    let st = shellkopie::stand(&tm, wf)?
        .filter(|s| !s.entfernt)
        .ok_or_else(|| format!("Die Arbeitskopie von {wf} gibt es nicht mehr."))?;
    let mut dateien = Vec::new();
    for d in l.as_array().into_iter().flatten() {
        let mut d = d.clone();
        d["unterschied"] = json!(shellkopie::unterschied(&st, &d)?);
        dateien.push(d);
    }
    ausgeben(
        out,
        &json!({ "task_id": wf, "sha256": sha, "status": a.status.as_str(), "dateien": dateien }),
    )?;
    Ok(0)
}

/// `uebernahme freigeben|ablehnen --db --task --sha256 [--von]`: nur über die zuletzt vorgelegte Liste.
pub(super) fn uebernahme_entscheiden(
    args: &[String],
    frei: bool,
    out: &mut dyn Write,
) -> Result<i32, String> {
    let o = optionen(args, &["db", "task", "sha256", "von"])?;
    let wf = noetig(&o, "task")?;
    let (sha, von) = wer_und_was(&o)?;
    let mut ablage = super::aufgaben::ablage_oeffnen(&vorhandene_db(&o)?)?;
    let tm = ablage.tm();
    let (_, neu, a) = liste(tm, wf)?;
    if neu != sha {
        return Err(format!(
            "Die zuletzt vorgelegte Liste von {wf} hat den SHA-256 {neu}."
        ));
    }
    offen(a.status)?;
    tm.decide(a.id, frei, &Principal::User(von))
        .map_err(|e| e.to_string())?;
    let status = liste(tm, wf)?.2.status;
    ausgeben(
        out,
        &json!({ "task_id": wf, "sha256": sha, "status": status.as_str() }),
    )?;
    Ok(0)
}
