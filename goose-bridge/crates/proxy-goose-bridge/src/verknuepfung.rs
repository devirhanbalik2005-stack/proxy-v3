//! G-3: Verknüpfung Goose-Sitzung ↔ Task im Event Store.
//!
//! Keine zweite Sitzungsdatenbank: Goose behält seine Sitzungen, der Proxy
//! hält nur fest, welche `session_id` zu welchem Task gehört. Quelle der
//! Wahrheit sind die Ereignisse `goose.sitzung_angemeldet` und
//! `goose.sitzung_abgemeldet` in der Hash-Kette; die Tabelle
//! `goose_sitzungen` ist ihre Projektion und wird in derselben Transaktion
//! geschrieben ([`pruefen`] baut sie aus den Ereignissen nach).
//!
//! Regeln: eine Sitzung gehört genau einem Task; ein Task kann mehrere
//! Sitzungen haben (Stränge). Eine abgemeldete `session_id` wird nicht wieder
//! vergeben.

use std::collections::BTreeMap;
use std::path::PathBuf;

use proxy_tasks::{Principal, TaskError, TaskManager};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use crate::abbildung::Sitzung;

/// Komponente in `component_versions`.
pub const KOMPONENTE: &str = "proxy-goose-bridge";

const MIGRATIONEN: &[&str] = &["CREATE TABLE goose_sitzungen (
    session_id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL,
    rolle TEXT NOT NULL,
    projekt TEXT,
    arbeitsordner TEXT NOT NULL,
    angemeldet_seq INTEGER NOT NULL,
    abgemeldet_seq INTEGER
);
CREATE INDEX goose_sitzungen_task ON goose_sitzungen(task_id);"];

pub const ANGEMELDET: &str = "goose.sitzung_angemeldet";
pub const ABGEMELDET: &str = "goose.sitzung_abgemeldet";

/// Fehler der Verknüpfung.
#[derive(Debug, thiserror::Error)]
pub enum VerknuepfungsFehler {
    #[error("Sitzung {session_id} gehört schon zu Task {task_id}")]
    SchonVerknuepft { session_id: String, task_id: String },
    #[error("Sitzung {0} war schon abgemeldet und wird nicht wieder vergeben")]
    Abgemeldet(String),
    #[error("Sitzung {0} ist nicht angemeldet")]
    NichtAngemeldet(String),
    #[error("ungültige Angabe: {0}")]
    Ungueltig(String),
    #[error(transparent)]
    Task(#[from] TaskError),
}

/// Eine Zeile der Verknüpfung.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verknuepfung {
    pub session_id: String,
    pub sitzung: Sitzung,
    pub aktiv: bool,
}

/// Legt die Tabelle an (einmal je Event Store).
pub fn einrichten(tm: &mut TaskManager) -> Result<(), VerknuepfungsFehler> {
    tm.migrate_component(KOMPONENTE, MIGRATIONEN)?;
    Ok(())
}

fn gueltige_id(session_id: &str) -> Result<(), VerknuepfungsFehler> {
    let ok = !session_id.is_empty()
        && session_id.len() <= 128
        && session_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'));
    if ok {
        Ok(())
    } else {
        Err(VerknuepfungsFehler::Ungueltig(format!(
            "session_id {session_id:?}"
        )))
    }
}

/// Meldet eine Sitzung für einen Task an. Gleiche Anmeldung noch einmal: ohne Wirkung.
pub fn anmelden(
    tm: &mut TaskManager,
    session_id: &str,
    sitzung: &Sitzung,
) -> Result<(), VerknuepfungsFehler> {
    anmelden_mit(tm, session_id, sitzung, |_| Ok(()))
}

/// Wie [`anmelden`]; `zusatz` läuft in derselben Transaktion (AP 4.I-b, I-V11: Ereignis
/// `goose.strang` mit der Verknüpfung, SW-7). Gleiche Anmeldung noch einmal: ohne Wirkung, auch
/// ohne `zusatz`.
pub(crate) fn anmelden_mit(
    tm: &mut TaskManager,
    session_id: &str,
    sitzung: &Sitzung,
    zusatz: impl FnOnce(&mut proxy_tasks::TaskTx<'_, '_>) -> Result<(), TaskError>,
) -> Result<(), VerknuepfungsFehler> {
    gueltige_id(session_id)?;
    let ordner = sitzung
        .arbeitsordner
        .to_str()
        .ok_or_else(|| VerknuepfungsFehler::Ungueltig("Arbeitsordner ist kein Unicode".into()))?
        .to_owned();
    let vorhanden = lesen(tm, Some(session_id))?.pop();
    if let Some(v) = vorhanden {
        if !v.aktiv {
            return Err(VerknuepfungsFehler::Abgemeldet(session_id.to_owned()));
        }
        if v.sitzung == *sitzung {
            return Ok(());
        }
        return Err(VerknuepfungsFehler::SchonVerknuepft {
            session_id: session_id.to_owned(),
            task_id: v.sitzung.task_id,
        });
    }
    tm.atomic(|t| {
        let ev = t.record_goose(
            &sitzung.task_id,
            ANGEMELDET,
            json!({
                "session_id": session_id,
                "rolle": sitzung.rolle,
                "projekt": sitzung.projekt,
                "arbeitsordner": ordner,
            }),
            &Principal::System,
        )?;
        t.sql().execute(
            "INSERT INTO goose_sitzungen(session_id, task_id, rolle, projekt, arbeitsordner, angemeldet_seq)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![session_id, sitzung.task_id, sitzung.rolle, sitzung.projekt, ordner, ev.seq],
        )?;
        zusatz(t)
    })?;
    Ok(())
}

/// Meldet eine aktive Sitzung ab.
pub fn abmelden(tm: &mut TaskManager, session_id: &str) -> Result<(), VerknuepfungsFehler> {
    let Some(v) = lesen(tm, Some(session_id))?.pop().filter(|v| v.aktiv) else {
        return Err(VerknuepfungsFehler::NichtAngemeldet(session_id.to_owned()));
    };
    tm.atomic(|t| {
        let ev = t.record_goose(
            &v.sitzung.task_id,
            ABGEMELDET,
            json!({ "session_id": session_id }),
            &Principal::System,
        )?;
        t.sql().execute(
            "UPDATE goose_sitzungen SET abgemeldet_seq = ?2 WHERE session_id = ?1",
            params![session_id, ev.seq],
        )?;
        Ok(())
    })?;
    Ok(())
}

/// Ob [`einrichten`] in diesem Event Store schon lief.
fn eingerichtet(tm: &TaskManager) -> Result<bool, VerknuepfungsFehler> {
    let n: i64 = tm
        .store()
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'goose_sitzungen'",
            [],
            |r| r.get(0),
        )
        .map_err(TaskError::from)?;
    Ok(n == 1)
}

/// Alle Verknüpfungen (oder die einer Sitzung), nach `session_id` sortiert.
/// Ohne Tabelle (nie eingerichtet): keine. So legen lesende Befehle nichts an.
pub fn lesen(
    tm: &TaskManager,
    session_id: Option<&str>,
) -> Result<Vec<Verknuepfung>, VerknuepfungsFehler> {
    if !eingerichtet(tm)? {
        return Ok(Vec::new());
    }
    let conn = tm.store().conn();
    let zeile = |r: &rusqlite::Row<'_>| -> rusqlite::Result<Verknuepfung> {
        Ok(Verknuepfung {
            session_id: r.get(0)?,
            sitzung: Sitzung {
                task_id: r.get(1)?,
                rolle: r.get(2)?,
                projekt: r.get(3)?,
                arbeitsordner: PathBuf::from(r.get::<_, String>(4)?),
            },
            aktiv: r.get::<_, Option<i64>>(5)?.is_none(),
        })
    };
    let sql = "SELECT session_id, task_id, rolle, projekt, arbeitsordner, abgemeldet_seq
               FROM goose_sitzungen";
    let mut ergebnis = match session_id {
        Some(id) => conn
            .query_row(&format!("{sql} WHERE session_id = ?1"), [id], zeile)
            .optional()
            .map_err(TaskError::from)?
            .into_iter()
            .collect(),
        None => {
            let mut stmt = conn.prepare(sql).map_err(TaskError::from)?;
            let zeilen = stmt
                .query_map([], zeile)
                .and_then(|z| z.collect::<rusqlite::Result<Vec<_>>>())
                .map_err(TaskError::from)?;
            zeilen
        }
    };
    ergebnis.sort_by(|a: &Verknuepfung, b| a.session_id.cmp(&b.session_id));
    Ok(ergebnis)
}

/// Baut die Verknüpfung aus den Ereignissen nach und vergleicht sie mit der Tabelle.
pub fn pruefen(tm: &TaskManager) -> Result<bool, VerknuepfungsFehler> {
    let mut nachgebaut: BTreeMap<String, Verknuepfung> = BTreeMap::new();
    for e in tm.store().events().map_err(TaskError::from)? {
        if e.kind != ANGEMELDET && e.kind != ABGEMELDET {
            continue;
        }
        let p: Value = serde_json::from_str(&e.payload)
            .map_err(|f| VerknuepfungsFehler::Ungueltig(format!("Ereignis {}: {f}", e.seq)))?;
        let id = p["session_id"].as_str().unwrap_or_default().to_owned();
        if e.kind == ANGEMELDET {
            nachgebaut.insert(
                id.clone(),
                Verknuepfung {
                    session_id: id,
                    sitzung: Sitzung {
                        task_id: e.task_id.clone().unwrap_or_default(),
                        rolle: p["rolle"].as_str().unwrap_or_default().to_owned(),
                        projekt: p["projekt"].as_str().map(str::to_owned),
                        arbeitsordner: PathBuf::from(
                            p["arbeitsordner"].as_str().unwrap_or_default(),
                        ),
                    },
                    aktiv: true,
                },
            );
        } else if let Some(v) = nachgebaut.get_mut(&id) {
            v.aktiv = false;
        } else {
            return Ok(false);
        }
    }
    let tabelle = lesen(tm, None)?;
    Ok(tabelle.into_iter().eq(nachgebaut.into_values()))
}
