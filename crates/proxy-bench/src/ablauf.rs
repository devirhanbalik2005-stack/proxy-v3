//! Ablaufdaten einer Aufgabe für den Ablauf in der Wegwerf-Umgebung (Shell, ohne TOML-Parser).
//!
//! Ein Wert je Zeile, `schluessel=wert`; Schritte als `schritt=<name>␟<exit>␟<arg0>␟<arg1>…`,
//! Antworten (Gruppe D) als `antwort=<frage>␟<teil1>␟<teil2>…`, mit U+001F als Trenner. Leere Werte bedeuten „nicht gesetzt“. Das Paket muss vorher mit
//! [`crate::paket::pruefen`] fehlerfrei geprüft sein (keine Zeilenumbrüche, kein U+001F).

use crate::paket::{Paket, PruefArt};

pub const TRENNER: char = '\u{1f}';

/// Ablaufdaten der Aufgabe `id`; `None`, wenn es sie nicht gibt.
pub fn text(paket: &Paket, id: &str) -> Option<String> {
    let a = paket.aufgaben.get(id)?;
    let pr = paket.pruefungen.get(id)?;
    let repo = paket.datei.repos.iter().find(|r| r.id == a.repo)?;
    let g = paket.grenzen(a);
    let opt = |o: &Option<String>| o.clone().unwrap_or_default();
    let mut z = vec![
        format!("id={id}"),
        format!("gruppe={}", a.gruppe.buchstabe()),
        format!("repo_id={}", repo.id),
        format!("repo_url={}", repo.url),
        format!("repo_commit={}", repo.commit),
        format!("wanduhr_s={}", g.wanduhr_s),
        format!("max_turns={}", g.max_turns),
        format!("max_tokens={}", g.max_tokens),
        format!(
            "art={}",
            match pr.art {
                PruefArt::Befehle => "befehle",
                PruefArt::Antwortschluessel => "antwortschluessel",
            }
        ),
        format!("referenz={}", opt(&pr.referenz)),
        format!("vorbereitung={}", opt(&pr.vorbereitung)),
        format!("mutation={}", opt(&pr.mutation)),
        format!(
            "abbruch_nach_schritt={}",
            pr.abbruch_nach_schritt
                .map(|n| n.to_string())
                .unwrap_or_default()
        ),
    ];
    for s in &pr.schritte {
        let mut teile = vec![s.name.clone(), s.erwartet_exit.to_string()];
        teile.extend(s.befehl.iter().cloned());
        z.push(format!("schritt={}", teile.join(&TRENNER.to_string())));
    }
    for a in &pr.antworten {
        let mut teile = vec![a.frage.clone()];
        teile.extend(a.muss_enthalten.iter().cloned());
        z.push(format!("antwort={}", teile.join(&TRENNER.to_string())));
    }
    Some(z.join("\n") + "\n")
}
