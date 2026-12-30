//! T-1b Schritt 2 (ADR-047): was ein bestandener Prüflauf für Rust belegt, und was nicht.
//!
//! Die Rust-Kette übersetzt nur ([`proxy_sandbox::rustkette`]); Tests und Clippy laufen nicht. Diese
//! Lücke steht darum an jeder Stelle, an der ein Ergebnis steht: in der Antwort an das Modell, als
//! Warnung des Stop-Gate (der Task endet damit höchstens mit `COMPLETED_WITH_WARNINGS`) und im
//! Bericht, der nie „fertig“ schreibt. Dazu nennt sie jedes Paket, das nicht geprüft werden konnte, und
//! geänderte Dateien, die kein Aufruf von `rustc` gelesen hat.

use std::collections::BTreeSet;

use proxy_sandbox::prueflauf;
use proxy_sandbox::pruefplan::Pruefplan;
use proxy_sandbox::rustkette::{stand_lesen, RustStand, Stand};
use proxy_tasks::TaskManager;

use crate::pruefung::aufzaehlung;

/// Hat der Plan ein Rezept für Rust?
pub(crate) fn im_plan(plan: &Pruefplan) -> bool {
    plan.rezepte.iter().any(|r| r.sprache.rust().is_some())
}

/// Hat der zuletzt vorgelegte Prüfplan von `haupt` ein Rezept für Rust?
pub(crate) fn nur_uebersetzt(tm: &TaskManager, haupt: &str) -> Result<bool, String> {
    Ok(match tm.check_plan(haupt).map_err(|e| e.to_string())? {
        Some(_) => im_plan(&prueflauf::vorgelegter_plan(tm, haupt)?.0),
        None => false,
    })
}

/// Zusatz für das Modell nach dem Lauf `kind`: was er nicht geprüft hat.
pub(crate) fn hinweis(tm: &TaskManager, kind: &str) -> String {
    let Some(st) = stand_lesen(tm, kind) else {
        return String::new();
    };
    if st.pakete.iter().any(|p| p.stand == Stand::Fehler) {
        let offen: Vec<&str> = st
            .pakete
            .iter()
            .filter(|p| p.stand == Stand::NichtGeprueft)
            .map(|p| p.name.as_str())
            .collect();
        return if offen.is_empty() {
            String::new()
        } else {
            format!("\nNot compiled in this run: {}.", aufzaehlung(&offen))
        };
    }
    if st.uebersetzt() == 0 {
        return "\nThat is not an error in the code: the sandbox cannot check these packages."
            .into();
    }
    let mut t = String::from(
        "\nThe code was only compiled: no test ran and Clippy did not run. Say so in your answer, and \
         do not claim that tests pass.",
    );
    let ungeprueft = st.ungeprueft();
    if !ungeprueft.is_empty() {
        t.push_str(&format!(" Not checked: {}.", ungeprueft.join("; ")));
    }
    if !st.nicht_uebersetzt.is_empty() {
        t.push_str(&format!(
            " No `mod` line includes these files, so they were not compiled: {}.",
            aufzaehlung(&st.nicht_uebersetzt)
        ));
    }
    t
}

/// Warnungen des Stop-Gate zu den Rust-Läufen unter `nachweise` (`<prüf-task>:<dateistand>`); leer ohne
/// solche. `geaendert`: vom Modell geänderte Dateien.
pub(crate) fn warnungen(
    tm: &TaskManager,
    haupt: &str,
    nachweise: &[String],
    geaendert: &BTreeSet<String>,
) -> Result<Vec<String>, String> {
    let mut aus = Vec::new();
    for l in prueflauf::kettenlaeufe(tm, haupt)? {
        let belegt = nachweise
            .iter()
            .any(|n| n.split_once(':').is_some_and(|(k, _)| k == l.task.id));
        let Some(st) = belegt.then(|| stand_lesen(tm, &l.task.id)).flatten() else {
            continue;
        };
        aus.push(format!(
            "recipe '{}' was only compiled ({} of {} packages); tests and Clippy did not run",
            l.rezept,
            st.uebersetzt(),
            st.pakete.len()
        ));
        let ungeprueft = st.ungeprueft();
        if !ungeprueft.is_empty() {
            aus.push(format!("not checked: {}", ungeprueft.join("; ")));
        }
        let offen = ungedeckt(&st, geaendert);
        if !offen.is_empty() {
            aus.push(format!(
                "changed files that were not compiled: {}",
                aufzaehlung(&offen)
            ));
        }
    }
    Ok(aus)
}

/// Dateien unter `geaendert`, die der Lauf nicht übersetzt hat.
pub(crate) fn ungedeckt<'a>(st: &RustStand, geaendert: &'a BTreeSet<String>) -> Vec<&'a String> {
    geaendert
        .iter()
        .filter(|d| !st.deckt(d, cfg!(windows)))
        .collect()
}
