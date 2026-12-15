//! AP 4.H (Plan `ap4/AP4_4H_PLAN.md`): Operation `proxy_kontext` (P-B) der Context Engine.
//!
//! **H-V2, Verdichtung erkennen und festhalten:** Nach einer Verdichtung steht im Gespräch eine
//! Zusammenfassung von Goose (Merkmal `compaction_summary`, für das Modell sichtbar). Die
//! Operation schreibt dazu genau ein Ereignis [`EREIGNIS_VERDICHTUNG`] in den Event Store des
//! Task: Sitzung, Kennung der Nachricht, laufende Nummer je Task, SHA-256 und Länge der
//! Zusammenfassung (nie ihr Text), Eingabe-Tokens der letzten Anfrage (soweit bekannt), die
//! geänderten Dateien mit SHA-256 und ihr Dateistand, die letzte Entscheidung des Stop-Gate.
//! Ob eine Zusammenfassung schon festgehalten ist, steht im Event Store (nicht im Speicher), auch
//! über Züge und Neustarts; die Operation selbst verändert das Gespräch in H-V2 nicht.
//!
//! **Geänderte Dateien** ([`geaenderte_dateien`]): die Pfade der Schreibaufrufe dieses Task, die
//! die Richtlinie ganz erlaubt hat (`policy.decision` der Kategorie `write` erlaubt, keine
//! Ablehnung zu demselben Aufruf), im Arbeitsordner. Vor dem Lesen prüft die
//! Bridge jede Datei wie ein lesendes Werkzeug mit der Richtlinie (`read`, Entscheidung im Event
//! Store), folgt keinem Link und öffnet nur normale Dateien ([`proxy_policy::fs::open_regular_file`]).
//! Festgehalten werden nur Pfad und SHA-256, nie Inhalte.

use std::collections::{BTreeSet, HashSet};
use std::io::Read;
use std::sync::Mutex;

use anyhow::Result;
use async_trait::async_trait;
use goose::agents::state_machine::{
    not_applicable, Emitter, GooseEffect, Operation, OperationResult,
};
use goose::conversation::message::Message;
use goose::conversation::Conversation;
use goose::session::Session;
use proxy_index::{Arbeitsordner, Grenzen, IndexFehler};
use proxy_policy::fs::FsCheck;
use proxy_policy::Effect;
use proxy_sandbox::protokoll::Sha256Hex;
use serde_json::{json, Value};

use crate::abbildung::Sitzung;
use crate::pruefung::EREIGNIS_TOR;
use crate::{entscheidung_festhalten, Bridge};

/// Name der Operation (auch Werkzeugname in den Leseentscheidungen der Bridge).
pub const NAME: &str = "proxy_kontext";
/// Ereignis je Verdichtung.
pub const EREIGNIS_VERDICHTUNG: &str = "goose.verdichtung";
/// Höchstens so viele geänderte Dateien je Ereignis (weitere werden nur gezählt).
pub const MAX_DATEIEN: usize = 50;

/// Zustand einer geänderten Datei.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dateizustand {
    /// SHA-256 des Inhalts.
    Hash(String),
    /// Nicht (mehr) vorhanden.
    Fehlt,
    /// Lesen verbietet die Richtlinie (die Datei wird dem Modell nie genannt).
    Verweigert,
    /// Ein Bestandteil ist ein Link oder Reparse Point, oder keine normale Datei.
    KeineDatei,
    /// Größer als die Lesegrenze von `proxy_index`.
    ZuGross,
    /// Außerhalb des Arbeitsordners oder nicht lesbar.
    NichtLesbar,
}

impl Dateizustand {
    pub fn als_str(&self) -> &str {
        match self {
            Dateizustand::Hash(h) => h,
            Dateizustand::Fehlt => "fehlt",
            Dateizustand::Verweigert => "verweigert",
            Dateizustand::KeineDatei => "keine_datei",
            Dateizustand::ZuGross => "zu_gross",
            Dateizustand::NichtLesbar => "nicht_lesbar",
        }
    }
}

/// Eine geänderte Datei (Pfad relativ zum Arbeitsordner, Trenner `/`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Datei {
    pub pfad: String,
    pub zustand: Dateizustand,
}

/// Geänderte Dateien eines Task und wie viele über [`MAX_DATEIEN`] hinaus.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Dateien {
    pub liste: Vec<Datei>,
    pub weitere: usize,
}

impl Dateien {
    /// SHA-256 über die kanonische Form von Pfad und Zustand aller Dateien.
    pub fn dateistand(&self) -> String {
        let liste: Vec<Value> = self
            .liste
            .iter()
            .map(|d| json!([d.pfad, d.zustand.als_str()]))
            .collect();
        let text =
            proxy_store::canonical_json(&json!({ "dateien": liste, "weitere": self.weitere }));
        Sha256Hex::von_bytes(text.as_bytes()).as_str().to_owned()
    }

    fn als_json(&self) -> Value {
        Value::Array(
            self.liste
                .iter()
                .map(|d| json!({ "pfad": d.pfad, "zustand": d.zustand.als_str() }))
                .collect(),
        )
    }
}

/// Die letzte für das Modell sichtbare Zusammenfassung von Goose.
pub fn letzte_zusammenfassung(conversation: &Conversation) -> Option<&Message> {
    conversation
        .messages()
        .iter()
        .rev()
        .find(|m| m.is_compaction_summary() && m.is_agent_visible())
}

/// Kennung einer Zusammenfassung: ihre Nachrichten-ID, sonst SHA-256 über Zeitpunkt und Text.
pub fn kennung(m: &Message) -> String {
    match &m.id {
        Some(id) if !id.is_empty() => id.clone(),
        _ => {
            let text = format!("{}\n{}", m.created, m.as_concat_text());
            format!("sha256:{}", Sha256Hex::von_bytes(text.as_bytes()).as_str())
        }
    }
}

/// Die Operation (siehe Modul).
pub struct KontextOperation<F: FsCheck> {
    bridge: Bridge<F>,
    /// Schon festgehaltene Kennungen (nur Abkürzung; maßgeblich ist der Event Store).
    gesehen: Mutex<HashSet<String>>,
}

impl<F: FsCheck> KontextOperation<F> {
    pub fn new(bridge: Bridge<F>) -> Self {
        KontextOperation {
            bridge,
            gesehen: Mutex::new(HashSet::new()),
        }
    }
}

fn store_fehler(e: impl std::fmt::Display) -> String {
    format!("event store: {e}")
}

/// Ereignisse `art` des Task als (Folge, Inhalt).
fn ereignisse<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    task_id: &str,
    art: &str,
) -> Result<Vec<(i64, Value)>, String> {
    bridge
        .mit_ablage(|a| {
            a.tm()
                .store()
                .task_events(task_id)
                .map_err(store_fehler)
                .map(|l| {
                    l.into_iter()
                        .filter(|e| e.kind == art)
                        .filter_map(|e| e.payload_value().ok().map(|p| (e.seq, p)))
                        .collect()
                })
        })
        .ok_or("event store not available")?
}

/// Pfade der Schreibaufrufe des Task, die die Richtlinie ganz erlaubt hat (absolut, wie die
/// Richtlinie sie sah): erlaubte Entscheidung der Kategorie `write` und keine Ablehnung zu
/// demselben Aufruf (`goose.tool_request_id`, etwa für das Werkzeug selbst, Kategorie `mcp`).
fn geschriebene_pfade<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    task_id: &str,
) -> Result<BTreeSet<String>, String> {
    let alle = ereignisse(bridge, task_id, "policy.decision")?;
    let abgelehnt: HashSet<&str> = alle
        .iter()
        .filter(|(_, p)| p["decision"]["effect"] != "allow")
        .filter_map(|(_, p)| p["goose"]["tool_request_id"].as_str())
        .collect();
    Ok(alle
        .iter()
        .filter(|(_, p)| p["action"]["category"] == "write" && p["decision"]["effect"] == "allow")
        .filter(|(_, p)| {
            p["goose"]["tool_request_id"]
                .as_str()
                .is_some_and(|id| !abgelehnt.contains(id))
        })
        .filter_map(|(_, p)| p["action"]["path"].as_str().map(str::to_owned))
        .collect())
}

fn task_zustand<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    task_id: &str,
) -> Result<String, String> {
    bridge
        .mit_ablage(|a| {
            a.tm()
                .get(task_id)
                .map(|t| t.state.as_str().to_owned())
                .map_err(store_fehler)
        })
        .ok_or("event store not available")?
}

/// Liest eine Datei, die die Richtlinie erlaubt hat, und gibt ihren Zustand zurück.
fn hash_von(ao: &Arbeitsordner, p: &proxy_index::ModellPfad) -> Dateizustand {
    let md = match ao.ohne_links(p) {
        Ok(md) => md,
        Err(IndexFehler::Fehlt { .. }) => return Dateizustand::Fehlt,
        Err(IndexFehler::Link { .. }) => return Dateizustand::KeineDatei,
        Err(_) => return Dateizustand::NichtLesbar,
    };
    if !md.is_file() {
        return Dateizustand::KeineDatei;
    }
    if ao.wie_auf_platte(p).is_err() {
        return Dateizustand::NichtLesbar;
    }
    let max = Grenzen::default().max_datei_bytes;
    let datei = match proxy_policy::fs::open_regular_file(&p.absolut) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Dateizustand::Fehlt,
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => return Dateizustand::KeineDatei,
        Err(_) => return Dateizustand::NichtLesbar,
    };
    let mut daten = Vec::new();
    if datei.take(max + 1).read_to_end(&mut daten).is_err() {
        return Dateizustand::NichtLesbar;
    }
    if daten.len() as u64 > max {
        return Dateizustand::ZuGross;
    }
    Dateizustand::Hash(Sha256Hex::von_bytes(&daten).as_str().to_owned())
}

/// Geänderte Dateien des Task der Sitzung (siehe Modul). Jede Leseentscheidung steht im Event
/// Store (Werkzeug [`NAME`]).
pub fn geaenderte_dateien<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    sitzung: &Sitzung,
) -> Result<Dateien, String> {
    let pfade = geschriebene_pfade(bridge, &sitzung.task_id)?;
    let ordner = sitzung
        .arbeitsordner
        .to_str()
        .ok_or("the working directory is not valid Unicode")?;
    let ao = Arbeitsordner::neu(ordner).map_err(|e| e.to_string())?;
    let zustand = task_zustand(bridge, &sitzung.task_id)?;
    let goose = json!({ "session_id": session_id, "werkzeug": NAME });
    let mut dateien = Dateien::default();
    for pfad in pfade {
        if dateien.liste.len() >= MAX_DATEIEN {
            dateien.weitere += 1;
            continue;
        }
        let Ok(p) = ao.aufloesen(&pfad) else {
            dateien.liste.push(Datei {
                pfad,
                zustand: Dateizustand::NichtLesbar,
            });
            continue;
        };
        let (aktion, d) = bridge.lesen_entscheiden(sitzung, &zustand, NAME, &p.absolut);
        bridge
            .mit_ablage(|a| {
                entscheidung_festhalten(a.tm(), &sitzung.task_id, &aktion, &d, &goose, &p.relativ)
            })
            .ok_or("event store not available")??;
        let z = if d.effect == Effect::Allow {
            hash_von(&ao, &p)
        } else {
            Dateizustand::Verweigert
        };
        dateien.liste.push(Datei {
            pfad: p.relativ,
            zustand: z,
        });
    }
    Ok(dateien)
}

/// H-V2: hält die Zusammenfassung `z` der Sitzung fest, wenn sie noch nicht im Event Store steht.
/// Gibt das neue Ereignis zurück (oder `None`, wenn es sie schon gab).
pub fn verdichtung_festhalten<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    sitzung: &Sitzung,
    z: &Message,
    eingabe_tokens: Option<i64>,
) -> Result<Option<Value>, String> {
    let schon = ereignisse(bridge, &sitzung.task_id, EREIGNIS_VERDICHTUNG)?;
    let k = kennung(z);
    if schon
        .iter()
        .any(|(_, p)| p["nachricht"] == k.as_str() && p["session_id"] == session_id)
    {
        return Ok(None);
    }
    let dateien = geaenderte_dateien(bridge, session_id, sitzung)?;
    let tor = ereignisse(bridge, &sitzung.task_id, EREIGNIS_TOR)?
        .pop()
        .map(|(folge, p)| json!({ "folge": folge, "ergebnis": p["ergebnis"] }));
    let text = z.as_concat_text();
    let payload = json!({
        "session_id": session_id,
        "nachricht": k,
        "nr": schon.len() + 1,
        "zusammenfassung": {
            "sha256": Sha256Hex::von_bytes(text.as_bytes()).as_str(),
            "zeichen": text.chars().count(),
        },
        "eingabe_tokens_letzte_anfrage": eingabe_tokens,
        "dateien": dateien.als_json(),
        "weitere_dateien": dateien.weitere,
        "dateistand": dateien.dateistand(),
        "stop_gate": tor,
    });
    bridge
        .mit_ablage(|a| {
            a.tm()
                .record_goose(
                    &sitzung.task_id,
                    EREIGNIS_VERDICHTUNG,
                    payload.clone(),
                    &proxy_tasks::Principal::System,
                )
                .map(|_| ())
                .map_err(store_fehler)
        })
        .ok_or("event store not available")??;
    Ok(Some(payload))
}

#[async_trait]
impl<F: FsCheck + Send + Sync + 'static> Operation<Session, GooseEffect> for KontextOperation<F> {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(
        &self,
        session: &Session,
        conversation: &Conversation,
        _emit: &Emitter,
    ) -> Result<OperationResult<GooseEffect>> {
        let Some(z) = letzte_zusammenfassung(conversation) else {
            return not_applicable();
        };
        let k = kennung(z);
        if self.gesehen.lock().map(|g| g.contains(&k)).unwrap_or(false) {
            return not_applicable();
        }
        // Ohne verknüpften Task nichts festzuhalten
        let Some(sitzung) = self.bridge.innen.sitzung(&session.id) else {
            return not_applicable();
        };
        let bridge = self.bridge.clone();
        let id = session.id.clone();
        let z = z.clone();
        let tokens = session.usage.input_tokens;
        // Event Store und Dateien blockieren: eigener Thread
        tokio::task::spawn_blocking(move || {
            verdichtung_festhalten(&bridge, &id, &sitzung, &z, tokens)
        })
        .await
        .map_err(|e| anyhow::anyhow!("proxy context stopped: {e}"))?
        .map_err(|e| anyhow::anyhow!("compaction not recorded (fail closed): {e}"))?;
        if let Ok(mut g) = self.gesehen.lock() {
            g.insert(k);
        }
        not_applicable()
    }
}
