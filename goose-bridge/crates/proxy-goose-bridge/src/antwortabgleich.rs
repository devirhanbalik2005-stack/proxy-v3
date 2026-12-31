//! ADR-051: Abgleich der Antwort mit der Frage, für Aufgaben ohne Prüfplan.
//!
//! Eine Codefrage hat nichts zu bauen, also gab es am Ende keine Prüfung. In den Messungen K2 bis K3b
//! hatte das Modell in 15 von 27 falsch beantworteten Läufen alles Fehlende schon in einer
//! Werkzeugantwort gesehen und nannte es nur nicht, etwa die Datei, nach der die Aufgabe ausdrücklich
//! fragte.
//!
//! Will das Modell den Zug einer Aufgabe ohne Prüfplan ([`crate::ohne_pruefplan`]) beenden und hat es
//! keine Datei geändert, legt ihm das Stop-Gate darum **einmal** die Aufgabe noch einmal vor und
//! verlangt, jede Teilfrage mit der Antwort zu vergleichen und die ganze Antwort neu zu schreiben. Der
//! Proxy beurteilt die Antwort nicht. Die Frage belegt nichts, und die Aufgabe bleibt ungeprüft. Sie
//! steht als eigenes Ereignis im Event Store, nicht als Entscheidung des Stop-Gate.
//!
//! Schrieb das Modell zuletzt einen Aufruf nur als Text (MA-07), entfällt sie wie in
//! [`crate::abgleich`].

use proxy_tasks::{Principal, TaskManager};
use serde_json::{json, Value};

use crate::pruefung::TOR_PRAEFIX;

/// Die Frage ist gestellt (`goose`: Sitzung). Höchstens einmal je Aufgabe.
pub const EREIGNIS_ANTWORTABGLEICH: &str = "goose.antwort_abgleich";
/// Höchstens so viele Zeichen der Aufgabe nennt die Frage.
const MAX_AUFTRAG: usize = 4_000;

/// Die Frage an das Modell, wenn sie zu stellen ist; sie ist dann festgehalten.
pub(crate) fn frage(
    tm: &mut TaskManager,
    task: &str,
    goose: &Value,
) -> Result<Option<String>, String> {
    let fehler = |e: proxy_tasks::TaskError| e.to_string();
    if tm.unchecked_start(task).map_err(fehler)?.is_none()
        || crate::aenderungen::etwas_geaendert(tm, task)?
        || !crate::bericht::offenes_ende(tm, task)?.saetze.is_empty()
    {
        return Ok(None);
    }
    let gefragt = tm
        .store()
        .task_events(task)
        .map_err(|e| e.to_string())?
        .iter()
        .any(|e| e.kind == EREIGNIS_ANTWORTABGLEICH);
    if gefragt {
        return Ok(None);
    }
    let Some(auftrag) = crate::arbeitsplan::auftrag(tm, task)? else {
        return Ok(None);
    };
    let ganz = auftrag.text.trim();
    let mut text: String = ganz.chars().take(MAX_AUFTRAG).collect();
    if text.len() < ganz.len() {
        text.push_str(" …");
    }
    tm.record_goose(
        task,
        EREIGNIS_ANTWORTABGLEICH,
        json!({ "goose": goose }),
        &Principal::System,
    )
    .map_err(fehler)?;
    Ok(Some(format!(
        "{TOR_PRAEFIX} Before the task ends, compare your answer with the task. You are asked this \
         only once.\n\nThe task:\n{text}\n\n\
         1. Go through the task sentence by sentence. Does your answer cover each thing it asks for? \
         If it asks for a change to a file, make the change now.\n\
         2. Name every file, function, constant and value exactly as it is written in the project, \
         with its file. Leave out nothing that you found and that the task asks for.\n\
         3. If the task asks for all places, search the whole project once more by the exact name, not \
         only one folder. Look up what you are not sure of; do not guess.\n\
         Then write the complete final answer again, with everything in it. It replaces your earlier \
         answer, so do not only write what is new or that nothing changed."
    )))
}
