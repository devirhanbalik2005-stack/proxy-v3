//! AP 4.K-a, K-V3 (F-K3, ADR-028): Aufgabe ohne Prüfplan.
//!
//! Manche Aufgaben ändern Dateien, die kein Prüfplan bauen kann (Dokumente, `meson.build`, Skripte).
//! Ein Mensch startet sie, indem er genau ihren Auftrag freigibt ([`freigeben`]): Gegenstand der
//! Freigabe `ohne-pruefplan:<SHA-256 des Auftrags>`. Nur für Aufgaben aus `aufgabe anlegen`, ohne
//! Eltern-Aufgabe, Arbeitsplan und Prüfplan (Wächter im Kern, `proxy_tasks::unchecked`).
//!
//! Die Richtlinie gilt unverändert; das Ergebnis bleibt sichtbar ungeprüft: [`beenden`] schließt die
//! Aufgabe mit `NOT_VERIFIED`, und der Kern lässt `COMPLETED` nur zu, wenn ein später freigegebener
//! Prüfplan bestanden ist. Ob eine Aufgabe so gestartet wurde, steht in ihren Ereignissen.

use proxy_tasks::{
    CheckStatus, Evidence, Principal, TaskManager, TaskState, TransitionInput, UncheckedStart,
    CHECK_PLAN_EVIDENCE, UNCHECKED_SUBJECT_PREFIX,
};

use crate::arbeitsplan;

fn fehler(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Der Mensch `von` gibt den Auftrag von `task_id` mit genau dem Hash `sha256` ohne Prüfplan frei;
/// danach ist die Aufgabe `RUNNING`. Eine Transaktion: bei jeder Ablehnung bleibt alles, wie es war.
/// Gibt die Id der (verbrauchten) Freigabe zurück.
pub fn freigeben(
    tm: &mut TaskManager,
    task_id: &str,
    sha256: &str,
    von: &str,
) -> Result<i64, String> {
    let task = tm.get(task_id).map_err(fehler)?;
    let Some(auftrag) = arbeitsplan::auftrag(tm, task_id)? else {
        return Err(format!(
            "task {task_id} has no assignment: only a task from `proxy-goose aufgabe anlegen` can \
             run without a check plan"
        ));
    };
    if auftrag.sha256 != sha256 {
        return Err(format!(
            "--sha256 {sha256} is not the assignment of task {task_id} ({}); review it with \
             `proxy-goose aufgabe zeigen`",
            auftrag.sha256
        ));
    }
    if !matches!(
        task.state,
        TaskState::Created | TaskState::Analyzing | TaskState::Planning
    ) {
        return Err(format!(
            "task {task_id} is {}; a start without a check plan needs CREATED, ANALYZING or \
             PLANNING",
            task.state.as_str()
        ));
    }
    let grund = "proxy-goose aufgabe freigeben --ohne-pruefplan";
    let ein = |approval_id: Option<i64>| TransitionInput {
        reason: grund.to_owned(),
        approval_id,
        ..Default::default()
    };
    let sys = Principal::System;
    tm.atomic(|t| {
        arbeitsplan::nach_planung(t, task_id, grund)?;
        t.transition(task_id, TaskState::AwaitingApproval, ein(None), &sys)?;
        let a = t.request_unchecked_start(task_id, sha256, &sys)?;
        t.decide(a.id, true, &Principal::User(von.to_owned()))?;
        t.transition(task_id, TaskState::Ready, ein(Some(a.id)), &sys)?;
        t.transition(task_id, TaskState::Running, ein(None), &sys)?;
        Ok(a.id)
    })
    .map_err(fehler)
}

/// Der Mensch `von` beendet eine so gestartete Aufgabe (`RUNNING` oder `VALIDATING`) mit
/// `NOT_VERIFIED`; der Nachweis nennt den nicht ausgeführten Prüfplan. Gibt den Start zurück.
pub fn beenden(
    tm: &mut TaskManager,
    task_id: &str,
    von: &str,
    grund: &str,
) -> Result<UncheckedStart, String> {
    let task = tm.get(task_id).map_err(fehler)?;
    let Some(start) = tm.unchecked_start(task_id).map_err(fehler)? else {
        return Err(format!(
            "task {task_id} was not started with `proxy-goose aufgabe freigeben --ohne-pruefplan`"
        ));
    };
    if !matches!(task.state, TaskState::Running | TaskState::Validating) {
        return Err(format!(
            "task {task_id} is {}; only a running task can be ended",
            task.state.as_str()
        ));
    }
    let mensch = Principal::User(von.to_owned());
    tm.atomic(|t| {
        if task.state == TaskState::Running {
            let ein = TransitionInput {
                reason: grund.to_owned(),
                ..Default::default()
            };
            t.transition(task_id, TaskState::Validating, ein, &mensch)?;
        }
        let ein = TransitionInput {
            reason: grund.to_owned(),
            evidence: vec![Evidence {
                check: CHECK_PLAN_EVIDENCE.to_owned(),
                status: CheckStatus::NotExecuted,
                reference: format!("{UNCHECKED_SUBJECT_PREFIX}{}", start.assignment_sha256),
            }],
            ..Default::default()
        };
        t.transition(task_id, TaskState::NotVerified, ein, &mensch)
    })
    .map_err(fehler)?;
    Ok(start)
}
