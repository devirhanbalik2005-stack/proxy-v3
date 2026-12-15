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
//!
//! **H-V4, Schicht nach der Verdichtung neu laden (IK-1c, D-H3):** Nach einer Verdichtung stellt
//! Goose die letzte für das Modell sichtbare Benutzer-Nachricht neu, im Proxy oft die Diagnose des
//! Stop-Gate; der Auftrag stand dann nur noch in der Zusammenfassung des Modells (R-H1, belegt
//! mit KF-4.1). Läuft ein Zug ([`Bridge::kontext_zug`]), hängt die Operation deshalb nach jeder
//! Verdichtung vor der nächsten Inferenz genau eine Nachricht nur für das Modell an, gebaut mit
//! [`proxy_context`]: Auftrag des Zuges, Plan (leer bis AP 4.I), geänderte Dateien mit SHA-256
//! (verbotene werden nicht genannt) und die letzte fehlgeschlagene Prüfung des Stop-Gate (nur wenn
//! seine letzte Entscheidung `FAIL` war). Ereignis [`EREIGNIS_KONTEXT`] mit Schichten, Größen und
//! Hashes, ohne Inhalt. Die Nachricht trägt die Kennung der Zusammenfassung als Notiz; so wird
//! sie je Verdichtung nur einmal angehängt, auch nach einem Neustart. Stellt Goose bei der nächsten
//! Verdichtung eine frühere Schicht als letzte Aufgabe neu, blendet die Operation diese Kopie für
//! das Modell aus, damit genau eine Schicht gilt. Keine Freigabe, kein Zustandswechsel.
//!
//! **H-V5, Schutz gegen wiederholte Verdichtung (IK-1d, D-H6):** Folgen
//! [`MAX_VERDICHTUNGEN_OHNE_NACHWEIS`] Verdichtungen des Task aufeinander, ohne dass sich dazwischen
//! der Dateistand oder die letzte Entscheidung des Stop-Gate geändert hat, endet der Task mit
//! `NOT_VERIFIED`, Grund [`GRUND_ERSCHOEPFT`], Nachweis mit den Folgenummern dieser Ereignisse
//! [`EREIGNIS_VERDICHTUNG`]; der Zug endet. Der Zähler steht nur im Event Store (übersteht einen
//! Neustart). Das Ende nutzt dieselbe Funktion wie das Stop-Gate (Ereignis `goose.stop_gate`,
//! Übergänge über `VALIDATING` in einer Transaktion); ist der Task nicht mehr `RUNNING`, geschieht
//! nichts.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use anyhow::Result;
use async_trait::async_trait;
use goose::agents::state_machine::{
    applied, not_applicable, yielded_with, ConversationEffect, Emitter, GooseEffect, Operation,
    OperationResult,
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
/// Ereignis je eingespielter Schicht (H-V4).
pub const EREIGNIS_KONTEXT: &str = "goose.kontext";
/// Schlüssel der Notiz an der Schicht-Nachricht: Kennung der Zusammenfassung.
pub const NOTIZ_SCHICHT: &str = "schicht";
/// IK-1d (H-V5, D-H6): so viele Verdichtungen eines Task in Folge ohne neuen Nachweis beenden ihn.
pub const MAX_VERDICHTUNGEN_OHNE_NACHWEIS: usize = 3;
/// Grund des Endes nach [`MAX_VERDICHTUNGEN_OHNE_NACHWEIS`] Verdichtungen.
pub const GRUND_ERSCHOEPFT: &str = "kontext_erschoepft";
/// Name der Prüfung im Nachweis des Endes.
pub const NACHWEIS_KONTEXT: &str = "kontext";

/// Angaben eines laufenden Zuges für die Schicht (H-V4).
#[derive(Debug, Clone)]
pub(crate) struct Zugdaten {
    nr: u64,
    auftrag: String,
    budget: proxy_context::Budget,
}

/// Laufende Züge je Sitzung (Teil des gemeinsamen Zustands der Bridge).
pub(crate) type Zuege = Mutex<HashMap<String, Zugdaten>>;

static ZUG_NR: AtomicU64 = AtomicU64::new(1);

/// Gilt, solange ein Zug läuft ([`Bridge::kontext_zug`]); danach spielt die Operation keine
/// Schicht mehr ein (sie hält Verdichtungen weiter fest).
pub struct KontextZug<F: FsCheck> {
    bridge: Bridge<F>,
    session_id: String,
    nr: u64,
}

impl<F: FsCheck> Drop for KontextZug<F> {
    fn drop(&mut self) {
        if let Ok(mut z) = self.bridge.innen.zuege.lock() {
            if z.get(&self.session_id).is_some_and(|d| d.nr == self.nr) {
                z.remove(&self.session_id);
            }
        }
    }
}

impl<F: FsCheck + Send + Sync + 'static> Bridge<F> {
    /// H-V4: meldet einen Zug der Sitzung an: `auftrag` und das Budget der Schichten aus dem
    /// Kontext des Servers (`kontext_tokens`). Ein zu kleiner Kontext ist ein Fehler (kein Zug,
    /// statt eines Überlaufs, `proxy_context::Fehler`).
    pub fn kontext_zug(
        &self,
        session_id: &str,
        auftrag: &str,
        kontext_tokens: usize,
    ) -> Result<KontextZug<F>, String> {
        let budget =
            proxy_context::Budget::fuer_kontext(kontext_tokens).map_err(|e| e.to_string())?;
        let nr = ZUG_NR.fetch_add(1, Ordering::Relaxed);
        self.innen
            .zuege
            .lock()
            .map_err(|_| "proxy context not available".to_owned())?
            .insert(
                session_id.to_owned(),
                Zugdaten {
                    nr,
                    auftrag: auftrag.to_owned(),
                    budget,
                },
            );
        Ok(KontextZug {
            bridge: self.clone(),
            session_id: session_id.to_owned(),
            nr,
        })
    }
}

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
    /// Angabe für das Modell (H-V4); `None` für [`Dateizustand::Verweigert`]: eine Datei, deren
    /// Lesen die Richtlinie verbietet, wird dem Modell nicht genannt.
    pub fn fuer_modell(&self) -> Option<String> {
        Some(match self {
            Dateizustand::Hash(h) => format!("sha256:{h}"),
            Dateizustand::Fehlt => "missing (deleted or moved)".to_owned(),
            Dateizustand::Verweigert => return None,
            Dateizustand::KeineDatei => {
                "not a regular file (link or special file, not read)".to_owned()
            }
            Dateizustand::ZuGross => "too large to hash".to_owned(),
            Dateizustand::NichtLesbar => "not readable".to_owned(),
        })
    }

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

/// Das Ereignis [`EREIGNIS_VERDICHTUNG`] zur Zusammenfassung `k` der Sitzung, wenn es schon im
/// Event Store steht, und die Zahl aller Verdichtungen des Task.
fn verdichtung_von<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    sitzung: &Sitzung,
    k: &str,
) -> Result<(Option<Value>, usize), String> {
    let schon = ereignisse(bridge, &sitzung.task_id, EREIGNIS_VERDICHTUNG)?;
    let n = schon.len();
    Ok((
        schon
            .into_iter()
            .map(|(_, p)| p)
            .find(|p| p["nachricht"] == k && p["session_id"] == session_id),
        n,
    ))
}

fn aufzeichnen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    task_id: &str,
    art: &str,
    payload: &Value,
) -> Result<(), String> {
    bridge
        .mit_ablage(|a| {
            a.tm()
                .record_goose(
                    task_id,
                    art,
                    payload.clone(),
                    &proxy_tasks::Principal::System,
                )
                .map(|_| ())
                .map_err(store_fehler)
        })
        .ok_or("event store not available")?
}

fn verdichtung_aufzeichnen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    sitzung: &Sitzung,
    z: &Message,
    eingabe_tokens: Option<i64>,
    nr: usize,
    dateien: &Dateien,
) -> Result<Value, String> {
    let tor = ereignisse(bridge, &sitzung.task_id, EREIGNIS_TOR)?
        .pop()
        .map(|(folge, p)| json!({ "folge": folge, "ergebnis": p["ergebnis"] }));
    let text = z.as_concat_text();
    let payload = json!({
        "session_id": session_id,
        "nachricht": kennung(z),
        "nr": nr,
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
    aufzeichnen(bridge, &sitzung.task_id, EREIGNIS_VERDICHTUNG, &payload)?;
    Ok(payload)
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
    let (schon, n) = verdichtung_von(bridge, session_id, sitzung, &kennung(z))?;
    if schon.is_some() {
        return Ok(None);
    }
    let dateien = geaenderte_dateien(bridge, session_id, sitzung)?;
    verdichtung_aufzeichnen(
        bridge,
        session_id,
        sitzung,
        z,
        eingabe_tokens,
        n + 1,
        &dateien,
    )
    .map(Some)
}

/// Die letzte fehlgeschlagene Prüfung des Stop-Gate als Zeilen (Feld `diagnosen`), nur wenn seine
/// letzte Entscheidung `FAIL` war; sonst leer.
pub fn letzte_diagnose<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    task_id: &str,
) -> Result<Vec<String>, String> {
    Ok(ereignisse(bridge, task_id, EREIGNIS_TOR)?
        .pop()
        .filter(|(_, p)| p["ergebnis"] == "FAIL")
        .and_then(|(_, p)| p["diagnosen"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect())
}

/// H-V4: die Eingabe der Schicht.
fn eingabe(auftrag: &str, dateien: &Dateien, diagnose: Vec<String>) -> proxy_context::Eingabe {
    let mut liste: Vec<proxy_context::Datei> = dateien
        .liste
        .iter()
        .filter_map(|d| {
            d.zustand.fuer_modell().map(|zustand| proxy_context::Datei {
                pfad: d.pfad.clone(),
                zustand,
            })
        })
        .collect();
    if dateien.weitere > 0 {
        liste.push(proxy_context::Datei {
            pfad: format!("({} more changed files)", dateien.weitere),
            zustand: "not listed".to_owned(),
        });
    }
    proxy_context::Eingabe {
        auftrag: auftrag.to_owned(),
        plan: None,
        dateien: liste,
        diagnosen: if diagnose.is_empty() {
            Vec::new()
        } else {
            vec![diagnose.join("\n")]
        },
        ..proxy_context::Eingabe::default()
    }
}

/// Folgenummern der letzten Verdichtungen des Task, zwischen denen sich weder der Dateistand noch
/// die letzte Entscheidung des Stop-Gate geändert hat (älteste zuerst; die letzte Verdichtung zählt
/// immer mit).
pub fn ohne_neuen_nachweis(verdichtungen: &[(i64, Value)]) -> Vec<i64> {
    let stand = |p: &Value| (p["dateistand"].clone(), p["stop_gate"]["folge"].clone());
    let mut folge: Vec<i64> = Vec::new();
    let mut vorige: Option<(Value, Value)> = None;
    for (seq, p) in verdichtungen.iter().rev() {
        let s = stand(p);
        if vorige.as_ref().is_some_and(|v| *v != s) {
            break;
        }
        folge.push(*seq);
        vorige = Some(s);
    }
    folge.reverse();
    folge
}

/// H-V5: beendet den Task nach [`MAX_VERDICHTUNGEN_OHNE_NACHWEIS`] Verdichtungen in Folge ohne neuen
/// Nachweis. Gibt den Hinweis für das Ende des Zuges zurück, sonst `None` (auch, wenn der Task
/// nicht mehr `RUNNING` ist).
fn schutz<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    sitzung: &Sitzung,
) -> Result<Option<String>, String> {
    let folge = ohne_neuen_nachweis(&ereignisse(bridge, &sitzung.task_id, EREIGNIS_VERDICHTUNG)?);
    if folge.len() < MAX_VERDICHTUNGEN_OHNE_NACHWEIS
        || task_zustand(bridge, &sitzung.task_id)? != "RUNNING"
    {
        return Ok(None);
    }
    let n = folge.len();
    let beleg = proxy_tasks::Evidence {
        check: NACHWEIS_KONTEXT.to_owned(),
        status: proxy_tasks::CheckStatus::NotExecuted,
        reference: format!(
            "{EREIGNIS_VERDICHTUNG}:{}",
            folge
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
    };
    let goose = json!({ "session_id": session_id, "werkzeug": NAME });
    let warum = format!(
        "Context Engine: {GRUND_ERSCHOEPFT} ({n} compactions in a row without a new file state or \
         check result)"
    );
    bridge
        .mit_ablage(|a| {
            crate::pruefung::nicht_verifiziert(
                a.tm(),
                &sitzung.task_id,
                &goose,
                GRUND_ERSCHOEPFT,
                &warum,
                beleg,
            )
        })
        .ok_or("event store not available")??;
    Ok(Some(format!(
        "Proxy context: the task ends as NOT VERIFIED: the context was compacted {n} times in a \
         row without a new file state or check result ({GRUND_ERSCHOEPFT})."
    )))
}

/// Ergebnis nach einer Verdichtung.
enum Nach {
    /// Nichts für das Gespräch.
    Nichts,
    /// H-V4: Text der Schicht.
    Schicht(String),
    /// H-V5: der Task endete; Hinweis an den Benutzer.
    Erschoepft(String),
}

/// Nach einer Verdichtung (blockierend): H-V2 festhalten, wenn noch nicht geschehen; H-V5 prüfen;
/// mit Zug (H-V4) die Schicht bauen und [`EREIGNIS_KONTEXT`] festhalten.
fn nach_verdichtung<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    sitzung: &Sitzung,
    z: &Message,
    eingabe_tokens: Option<i64>,
    zug: Option<&Zugdaten>,
) -> Result<Nach, String> {
    let k = kennung(z);
    let (schon, n) = verdichtung_von(bridge, session_id, sitzung, &k)?;
    // Einmal lesen: dieselben Dateien für Ereignis und Schicht (jede Leseprüfung im Event Store);
    // ohne Zug nur, wenn die Verdichtung noch festzuhalten ist
    let dateien = if schon.is_none() || zug.is_some() {
        Some(geaenderte_dateien(bridge, session_id, sitzung)?)
    } else {
        None
    };
    let v = match (schon, &dateien) {
        (Some(v), _) => v,
        (None, Some(d)) => {
            verdichtung_aufzeichnen(bridge, session_id, sitzung, z, eingabe_tokens, n + 1, d)?
        }
        (None, None) => return Err("changed files not read".into()),
    };
    if let Some(hinweis) = schutz(bridge, session_id, sitzung)? {
        return Ok(Nach::Erschoepft(hinweis));
    }
    let (Some(zug), Some(dateien)) = (zug, dateien) else {
        return Ok(Nach::Nichts);
    };
    let e = eingabe(
        &zug.auftrag,
        &dateien,
        letzte_diagnose(bridge, &sitzung.task_id)?,
    );
    let Some(kontext) = proxy_context::zusammenstellen(&e, &zug.budget) else {
        return Ok(Nach::Nichts);
    };
    let schichten: Vec<Value> = kontext
        .schichten
        .iter()
        .map(|s| {
            json!({ "art": s.art.name(), "zeichen": s.zeichen, "budget": s.budget,
                    "sha256": s.sha256, "zeilen": s.zeilen, "zeilen_ganz": s.zeilen_ganz,
                    "gekuerzt": s.gekuerzt })
        })
        .collect();
    let payload = json!({
        "session_id": session_id,
        "anlass": "verdichtung",
        "nachricht": k,
        "verdichtung_nr": v["nr"],
        "zeichen": kontext.zeichen(),
        "budget": zug.budget.gesamt(),
        "sha256": kontext.sha256(),
        "schichten": schichten,
    });
    aufzeichnen(bridge, &sitzung.task_id, EREIGNIS_KONTEXT, &payload)?;
    Ok(Nach::Schicht(kontext.text))
}

/// Ist `m` eine frühere Schicht der Operation (etwa von Goose nach einer Verdichtung neu gestellt)?
fn fruehere_schicht(m: &Message) -> bool {
    m.is_agent_visible()
        && m.role == rmcp::model::Role::User
        && m.as_concat_text().starts_with(proxy_context::BEGINN)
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
        emit: &Emitter,
    ) -> Result<OperationResult<GooseEffect>> {
        let Some(z) = letzte_zusammenfassung(conversation) else {
            return not_applicable();
        };
        let k = kennung(z);
        let zug = self
            .bridge
            .innen
            .zuege
            .lock()
            .ok()
            .and_then(|m| m.get(&session.id).cloned());
        let nachrichten = conversation.messages();
        let ab = nachrichten
            .iter()
            .rposition(|m| std::ptr::eq(m, z))
            .map_or(nachrichten.len(), |i| i + 1);
        let danach = &nachrichten[ab..];
        let schicht_da = danach
            .iter()
            .any(|m| self.message_meta(m, NOTIZ_SCHICHT) == Some(&json!(k)));
        // Schon behandelt: die Schicht steht im Gespräch (auch nach einem Neustart), oder diese
        // Operation hat die Zusammenfassung schon bearbeitet (Schutz gegen eine Schleife, falls
        // die Notiz fehlt).
        let gesehen = self.gesehen.lock().map(|g| g.contains(&k)).unwrap_or(false);
        if schicht_da || gesehen {
            return not_applicable();
        }
        // Ohne verknüpften Task nichts festzuhalten
        let Some(sitzung) = self.bridge.innen.sitzung(&session.id) else {
            return not_applicable();
        };
        let bridge = self.bridge.clone();
        let id = session.id.clone();
        let zc = z.clone();
        let tokens = session.usage.input_tokens;
        // Event Store und Dateien blockieren: eigener Thread
        let nach = tokio::task::spawn_blocking(move || {
            nach_verdichtung(&bridge, &id, &sitzung, &zc, tokens, zug.as_ref())
        })
        .await
        .map_err(|e| anyhow::anyhow!("proxy context stopped: {e}"))?
        .map_err(|e| anyhow::anyhow!("compaction not recorded (fail closed): {e}"))?;
        if let Ok(mut g) = self.gesehen.lock() {
            g.insert(k.clone());
        }
        let text = match nach {
            Nach::Nichts => return not_applicable(),
            Nach::Erschoepft(hinweis) => {
                return yielded_with([emit.message(crate::stopgate::notiz(hinweis)).into()])
            }
            Nach::Schicht(text) => text,
        };
        // Frühere Schichten nach der Zusammenfassung (Kopie als neu gestellte Aufgabe) für das
        // Modell ausblenden: es gilt genau eine.
        let mut effekte: Vec<GooseEffect> = danach
            .iter()
            .filter(|m| fruehere_schicht(m))
            .filter_map(|m| {
                m.id.clone().map(|message_id| {
                    ConversationEffect::SetMessageVisibility {
                        message_id,
                        user_visible: m.metadata.user_visible,
                        agent_visible: false,
                    }
                    .into()
                })
            })
            .collect();
        let mut schicht = Message::user().with_text(text).agent_only();
        self.set_message_meta(&mut schicht, NOTIZ_SCHICHT, json!(k));
        effekte.push(ConversationEffect::AppendMessage(schicht).into());
        applied(effekte)
    }
}
