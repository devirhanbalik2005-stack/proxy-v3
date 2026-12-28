//! AP 4.K-a, K-V3 (ADR-028): Kennzahlen einer Aufgabe aus dem Event Store, nur lesen.
//!
//! Summiert über die Aufgabe und alle ihre Unteraufgaben (Schritte, Prüf-Tasks). Gezählt wird, was in
//! den Ereignissen steht; fehlt eine Angabe (etwa Tokens, die der Server nicht gemeldet hat), wird das
//! Fehlen gezählt und **nie** ein Wert geschätzt. Ein Zug ohne Ende (`zuege.ohne_ende`) heißt: Das
//! Programm wurde beendet; ein dabei laufender Modellaufruf steht in keinem Ereignis.

use std::collections::{BTreeMap, BTreeSet};

use proxy_tasks::{Task, TaskManager, TaskState};
use serde_json::{json, Value};

use crate::kontext::EREIGNIS_VERDICHTUNG;
use crate::modell::EREIGNIS_AUFRUF;
use crate::pruefung::EREIGNIS_TOR;
use crate::zug::EREIGNIS_ZUG;

fn fehler(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Summen über Modellaufrufe.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Aufrufe {
    /// Aufrufe, die an einen Server gingen.
    pub gesamt: u64,
    /// Aufrufe je Ergebnis (`ok`, `fehler`, `abgebrochen`).
    pub je_ergebnis: BTreeMap<String, u64>,
    /// Wartete vergeblich auf einen Slot: kein Aufruf, nicht in `gesamt`.
    pub ohne_slot: u64,
    pub eingabe_tokens: u64,
    pub ausgabe_tokens: u64,
    /// Aufrufe, für die der Server keine Eingabe- bzw. Ausgabetokens gemeldet hat.
    pub ohne_eingabe_tokens: u64,
    pub ohne_ausgabe_tokens: u64,
    pub modellzeit_ms: u64,
    /// Aufrufe ohne Dauer.
    pub ohne_dauer: u64,
}

impl Aufrufe {
    fn dazu(&mut self, p: &Value) {
        let ergebnis = p["ergebnis"].as_str().unwrap_or("unbekannt");
        if ergebnis == "kein_slot" {
            self.ohne_slot += 1;
            return;
        }
        self.gesamt += 1;
        *self.je_ergebnis.entry(ergebnis.to_owned()).or_default() += 1;
        for (feld, summe, ohne) in [
            (
                "eingabe_tokens",
                &mut self.eingabe_tokens,
                &mut self.ohne_eingabe_tokens,
            ),
            (
                "ausgabe_tokens",
                &mut self.ausgabe_tokens,
                &mut self.ohne_ausgabe_tokens,
            ),
            ("dauer_ms", &mut self.modellzeit_ms, &mut self.ohne_dauer),
        ] {
            match p[feld].as_u64() {
                Some(n) => *summe = summe.saturating_add(n),
                None => *ohne += 1,
            }
        }
    }

    fn als_json(&self) -> Value {
        json!({
            "gesamt": self.gesamt,
            "je_ergebnis": self.je_ergebnis,
            "ohne_slot": self.ohne_slot,
            "eingabe_tokens": self.eingabe_tokens,
            "ausgabe_tokens": self.ausgabe_tokens,
            "ohne_eingabe_tokens": self.ohne_eingabe_tokens,
            "ohne_ausgabe_tokens": self.ohne_ausgabe_tokens,
            "modellzeit_ms": self.modellzeit_ms,
            "ohne_dauer": self.ohne_dauer,
        })
    }
}

/// Die Aufgabe `task_id` und alle Unteraufgaben, Eltern vor Kindern, Geschwister nach Id.
fn mit_unteraufgaben(tm: &TaskManager, task_id: &str) -> Result<Vec<Task>, String> {
    let alle = tm.list().map_err(fehler)?;
    let mut aus = vec![tm.get(task_id).map_err(fehler)?];
    let mut gesehen: BTreeSet<String> = [task_id.to_owned()].into();
    let mut i = 0;
    while i < aus.len() {
        let eltern = aus[i].id.clone();
        for t in &alle {
            if t.parent_id.as_deref() == Some(eltern.as_str()) && gesehen.insert(t.id.clone()) {
                aus.push(t.clone());
            }
        }
        i += 1;
    }
    Ok(aus)
}

/// Kennzahlen von `task_id` als JSON (`proxy-goose kennzahlen`).
pub fn kennzahlen(tm: &TaskManager, task_id: &str) -> Result<Value, String> {
    let tasks = mit_unteraufgaben(tm, task_id)?;
    let mut summe = Aufrufe::default();
    let mut je_server: BTreeMap<(String, String), Aufrufe> = BTreeMap::new();
    let mut je_task = Vec::new();
    let (mut laeufe, mut laeufe_je_zustand) = (0u64, BTreeMap::<&str, u64>::new());
    let (mut testlaeufe, mut offene_laeufe, mut starts) = (0u64, 0u64, 0u64);
    let mut verdichtungen = 0u64;
    let (mut zuege, mut enden) = (0u64, BTreeMap::<String, u64>::new());
    let (mut tore, mut letztes_tor) = (0u64, None::<(i64, Value)>);
    let (mut beginn, mut ende) = (None::<i64>, None::<i64>);
    for t in &tasks {
        let mut eigen = Aufrufe::default();
        let mut pruef_task = false;
        for e in tm.store().task_events(&t.id).map_err(fehler)? {
            beginn = Some(beginn.map_or(e.ts_ms, |b| b.min(e.ts_ms)));
            ende = Some(ende.map_or(e.ts_ms, |b| b.max(e.ts_ms)));
            let kind = e.kind.as_str();
            let p = || e.payload_value().map_err(fehler);
            if kind == EREIGNIS_AUFRUF {
                let p = p()?;
                eigen.dazu(&p);
                summe.dazu(&p);
                let name = |f: &str| p[f].as_str().unwrap_or("unbekannt").to_owned();
                je_server
                    .entry((name("profil"), name("server")))
                    .or_default()
                    .dazu(&p);
            } else if kind == "approval.drawn" {
                pruef_task = true;
                // ADR-043: Programmstarts mit eigener Zählung sind keine Prüfläufe
                if proxy_tasks::is_start_draw(&p()?) {
                    starts += 1;
                } else {
                    laeufe += 1;
                    *laeufe_je_zustand.entry(t.state.as_str()).or_default() += 1;
                }
            } else if kind == "approval.test_drawn" {
                pruef_task = true;
                testlaeufe += 1;
            } else if kind == EREIGNIS_VERDICHTUNG {
                verdichtungen += 1;
            } else if kind == EREIGNIS_ZUG {
                let p = p()?;
                match p["phase"].as_str() {
                    Some("beginn") => zuege += 1,
                    Some("ende") => {
                        let a = p["ausgang"].as_str().unwrap_or("unbekannt").to_owned();
                        *enden.entry(a).or_default() += 1;
                    }
                    _ => {}
                }
            } else if kind == EREIGNIS_TOR {
                tore += 1;
                if letztes_tor.as_ref().is_none_or(|(folge, _)| *folge < e.seq) {
                    letztes_tor = Some((e.seq, p()?["ergebnis"].clone()));
                }
            }
        }
        if pruef_task && !t.state.is_final() {
            offene_laeufe += 1;
        }
        if !pruef_task {
            je_task.push(json!({
                "task_id": t.id,
                "zustand": t.state.as_str(),
                "modellaufrufe": eigen.gesamt,
                "eingabe_tokens": eigen.eingabe_tokens,
                "ausgabe_tokens": eigen.ausgabe_tokens,
                "modellzeit_ms": eigen.modellzeit_ms,
            }));
        }
    }
    let haupt = &tasks[0];
    let ohne_plan = tm.unchecked_start(task_id).map_err(fehler)?.is_some();
    let beendet: u64 = enden.values().sum();
    Ok(json!({
        "task_id": task_id,
        "zustand": haupt.state.as_str(),
        // Ausgang: nur ein Abschluss des Kerns gilt als bestanden (F-E4)
        "ausgang": match haupt.state {
            TaskState::Completed | TaskState::CompletedWithWarnings => "abgeschlossen",
            TaskState::NotVerified => "ungeprueft",
            TaskState::Failed => "gescheitert",
            TaskState::Cancelled => "abgebrochen",
            _ => "offen",
        },
        "ohne_pruefplan": ohne_plan,
        "aufgaben": je_task,
        "modellaufrufe": summe.als_json(),
        "je_server": je_server
            .iter()
            .map(|((profil, server), a)| {
                let mut v = a.als_json();
                v["profil"] = json!(profil);
                v["server"] = json!(server);
                v
            })
            .collect::<Vec<_>>(),
        "prueflaeufe": {
            "gezogen": laeufe,
            "je_zustand": laeufe_je_zustand,
            "testlaeufe": testlaeufe,
            "starts": starts,
            // gezogen und nicht beendet: läuft gerade, oder das Programm endete mitten darin
            "offen": offene_laeufe,
        },
        "stop_gate": {
            "entscheidungen": tore,
            "letzte": letztes_tor.map(|(_, e)| e),
        },
        "verdichtungen": verdichtungen,
        "zuege": {
            "begonnen": zuege,
            "je_ausgang": enden,
            "ohne_ende": zuege.saturating_sub(beendet),
        },
        "erstes_ereignis_ms": beginn,
        "letztes_ereignis_ms": ende,
    }))
}
