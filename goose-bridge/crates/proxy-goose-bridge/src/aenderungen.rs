//! AP 4.K-d, V2 und V3 (Messung K2): was die Schreibaufrufe des Modells bewirkt haben.
//!
//! [`AenderungsOperation`] (P-B, wie [`crate::hinweis::HinweisOperation`]) sieht die Antworten auf
//! `write` und `edit` und tut zwei Dinge:
//!
//! 1. **Festhalten.** Jeder erfolgreiche Aufruf steht einmal als [`EREIGNIS_GEAENDERT`] im Event
//!    Store des Task. Eine erlaubte Entscheidung der Richtlinie sagt nur, dass geschrieben werden
//!    durfte. Das Stop-Gate braucht die Änderungen selbst: Hat das Modell überhaupt etwas geändert,
//!    und deckt der Prüfplan die geänderten Dateien ab ([`crate::pruefung`])?
//! 2. **Helfen.** Steht der gesuchte Text eines `edit` nicht in der Datei, antwortet Goose mit „No
//!    match found for the specified text.“ und zeigt die ersten 20 Zeilen der Datei, bei langen
//!    Dateien also nicht die gemeinte Stelle. In der Messung wiederholten die Modelle deshalb oft
//!    denselben Aufruf. Die Operation spielt eine Nachricht nur für das Modell ein (`agent_only`):
//!    die nächstliegenden Zeilen mit Nummer und worin sich der gesuchte Text unterscheidet
//!    ([`proxy_index::naechste`]). Gelesen wird wie mit `proxy_index__read`: erst die Entscheidung
//!    der Richtlinie (Aktion `read`, Werkzeug [`NAME`], im Event Store), dann ohne Links und mit
//!    denselben Grenzen. Ist das Lesen nicht erlaubt oder nicht möglich, gibt es keine Hilfe. Sie
//!    ändert keine Datei und wiederholt keinen Aufruf. Sind alter und neuer Text gleich, genügt ein
//!    fester Hinweis ohne Lesen ([`Fehlschlag::GleicherText`], ADR-039).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use goose::agents::state_machine::{
    applied, ends_turn, last_effective_role, messages_since_kickoff, not_applicable, Emitter,
    GooseEffect, Operation, OperationResult,
};
use goose::conversation::message::{Message, MessageContent};
use goose::conversation::{effective_role, Conversation, EffectiveRole};
use goose::session::Session;
use proxy_index::Grenzen;
use proxy_policy::fs::FsCheck;
use proxy_tasks::TaskManager;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use serde_json::{json, Value};

use crate::dateien::EREIGNIS_GELOESCHT;
use crate::Bridge;

/// Name der Operation und Werkzeug ihrer Leseentscheidungen im Event Store.
pub const NAME: &str = "proxy_aenderungen";
/// Ein erfolgreicher Schreibaufruf des Modells: `datei` (relativ zum Arbeitsordner, außerhalb
/// davon der volle Pfad mit `/`, ADR-038), `werkzeug`,
/// `neu` (es gab die Datei vorher nicht; `null`, wenn die Antwort es nicht sagt).
pub const EREIGNIS_GEAENDERT: &str = "goose.datei_geaendert";
/// Anfang jeder Nachricht der Operation.
pub const PRAEFIX: &str = "[proxy edit]";
/// Höchstens so viele Aufrufe je Nachricht des Modells bekommen Hilfe.
pub const MAX_JE_NACHRICHT: usize = 3;

/// Anfänge der Antworten von Goose auf ein gelungenes `write` (`developer/edit.rs`): Die Datei gab es
/// noch nicht, oder es gab sie.
const ANGELEGT: &str = "Created ";
const ERSETZT: &str = "Wrote ";
/// Anfang der Antwort von Goose auf ein `edit` ohne Treffer (`developer/edit.rs`).
const OHNE_TREFFER: &str = "No match found for the specified text.";
/// Anfang der Antwort von Goose auf ein `edit`, dessen neuer Text der alte ist (`developer/edit.rs`).
const GLEICHER_TEXT: &str = "No change made:";

/// Hinweis nach [`Fehlschlag::GleicherText`] (V-02, ADR-039). Er liest keine Datei und behauptet
/// nicht, was richtig ist: Das weiß nur das Modell.
const HINWEIS_GLEICH: &str = "The edit changed nothing, because before and after are the same \
text. The file is as it was. If it already has the text you want, go on with the next step; do not \
repeat this edit. If you want a change, call edit again with the old text in before and the changed \
text in after.";

/// Warum ein `edit` nichts geändert hat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fehlschlag {
    /// Der gesuchte Text steht nicht in der Datei.
    OhneTreffer,
    /// Alter und neuer Text sind gleich (Messung K2b: 33 von 349 Aufrufen).
    GleicherText,
}

/// Ein `edit`, das nichts geändert hat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ersetzung {
    pub art: Fehlschlag,
    pub aufruf: String,
    pub pfad: String,
    pub vorher: String,
    pub nachher: String,
}

fn text_arg(call: &CallToolRequestParams, feld: &str) -> Option<String> {
    call.arguments
        .as_ref()
        .and_then(|a| a.get(feld))
        .and_then(|v| v.as_str())
        .map(str::to_owned)
}

/// `write` oder `edit` von Goose, sonst `None`.
fn schreibwerkzeug(name: &str) -> Option<&'static str> {
    match name {
        "write" | "developer__write" => Some("write"),
        "edit" | "developer__edit" => Some("edit"),
        _ => None,
    }
}

/// Ein erfolgreicher Schreibaufruf im Gespräch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schreibaufruf {
    pub aufruf: String,
    pub werkzeug: &'static str,
    pub pfad: String,
    /// Gab es die Datei vorher nicht? `None`: Die Antwort sagt es nicht.
    pub neu: Option<bool>,
}

/// [`Schreibaufruf::neu`] aus der Antwort auf einen gelungenen Aufruf.
fn neu(werkzeug: &str, antwort: &CallToolResult) -> Option<bool> {
    if werkzeug == "edit" {
        return Some(false);
    }
    let text = &antwort.content.first()?.as_text()?.text;
    match (text.starts_with(ANGELEGT), text.starts_with(ERSETZT)) {
        (true, _) => Some(true),
        (_, true) => Some(false),
        _ => None,
    }
}

/// Alle erfolgreichen Aufrufe von `write` und `edit` im ganzen Gespräch (auch vor einer
/// Verdichtung und aus früheren Zügen: nach einer Unterbrechung werden sie nachgetragen). Eine
/// Antwort gehört zum letzten Aufruf mit ihrer Kennung.
pub fn erfolgreiche(nachrichten: &[Message]) -> Vec<Schreibaufruf> {
    let mut offen: HashMap<&str, Schreibaufruf> = HashMap::new();
    let mut aus = Vec::new();
    for c in nachrichten.iter().flat_map(|m| &m.content) {
        match c {
            MessageContent::ToolRequest(r) => {
                offen.remove(r.id.as_str());
                if let Ok(call) = &r.tool_call {
                    if let Some((werkzeug, pfad)) =
                        schreibwerkzeug(&call.name).zip(text_arg(call, "path"))
                    {
                        offen.insert(
                            &r.id,
                            Schreibaufruf {
                                aufruf: r.id.clone(),
                                werkzeug,
                                pfad,
                                neu: None,
                            },
                        );
                    }
                }
            }
            MessageContent::ToolResponse(a) => {
                if let Some(mut s) = offen.remove(a.id.as_str()) {
                    if let Some(r) = a
                        .tool_result
                        .as_ref()
                        .ok()
                        .filter(|r| r.is_error != Some(true))
                    {
                        s.neu = neu(s.werkzeug, r);
                        aus.push(s);
                    }
                }
            }
            _ => {}
        }
    }
    aus
}

/// Hält neue erfolgreiche Schreibaufrufe der Sitzung fest (je Aufruf und Datei einmal).
fn festhalten<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    aufrufe: &[Schreibaufruf],
) -> Result<(), String> {
    let Some(sitzung) = bridge.innen.sitzung(session_id) else {
        return Ok(());
    };
    if aufrufe.is_empty() {
        return Ok(());
    }
    let mut schon: HashSet<(String, String)> =
        crate::kontext::ereignisse(bridge, &sitzung.task_id, EREIGNIS_GEAENDERT)?
            .iter()
            .filter(|(_, p)| p["goose"]["session_id"] == session_id)
            .filter_map(|(_, p)| {
                Some((
                    p["goose"]["tool_request_id"].as_str()?.to_owned(),
                    p["datei"].as_str()?.to_owned(),
                ))
            })
            .collect();
    let ao = crate::kontext::arbeitsordner(&sitzung)?;
    for a in aufrufe {
        let datei = match bridge.innen.aussen(&sitzung, &a.pfad) {
            Some((_, p)) => p.relativ,
            None => ao
                .aufloesen(&a.pfad)
                .map(|p| p.relativ)
                .unwrap_or_else(|_| a.pfad.clone()),
        };
        if !schon.insert((a.aufruf.clone(), datei.clone())) {
            continue;
        }
        crate::kontext::aufzeichnen(
            bridge,
            &sitzung.task_id,
            EREIGNIS_GEAENDERT,
            &json!({
                "datei": datei,
                "werkzeug": a.werkzeug,
                "neu": a.neu,
                "goose": { "session_id": session_id, "tool_request_id": a.aufruf },
            }),
        )?;
    }
    Ok(())
}

/// MA-08: Am Ende eines Zuges festhalten, was in ihm noch gelang. Die Operation sieht die letzten
/// Antworten nicht mehr, wenn der Zug an seiner Grenze, durch eine Frist oder mit einem Fehler endet.
pub(crate) fn nachtragen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    nachrichten: &[Message],
) -> Result<(), String> {
    festhalten(bridge, session_id, &erfolgreiche(nachrichten))
        .map_err(|e| format!("changed files not recorded: {e}"))
}

/// Was das Modell mit einer Datei getan hat, über alle Aufrufe hinweg.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Verlauf {
    /// [`Schreibaufruf::neu`] der ersten Änderung.
    neu: Option<bool>,
    /// Sie liegt noch da; sonst hat das Modell sie zuletzt gelöscht ([`crate::dateien`]).
    da: bool,
}

/// Hält das Ereignis `kind` fest, dass das Modell eine Datei geändert oder gelöscht hat?
pub(crate) fn ist_aenderung(kind: &str) -> bool {
    [EREIGNIS_GEAENDERT, EREIGNIS_GELOESCHT].contains(&kind)
}

/// Änderungen und Löschungen der Tasks `tasks` in ihrer Reihenfolge.
fn eintraege(tm: &TaskManager, tasks: &[&str]) -> Result<Vec<(bool, Value)>, String> {
    let mut alle = Vec::new();
    for t in tasks {
        alle.extend(tm.store().task_events(t).map_err(|e| e.to_string())?);
    }
    alle.retain(|e| ist_aenderung(&e.kind));
    alle.sort_by_key(|e| e.seq);
    Ok(alle
        .iter()
        .filter_map(|e| Some((e.kind == EREIGNIS_GELOESCHT, e.payload_value().ok()?)))
        .collect())
}

/// Der [`Verlauf`] je Datei. In `tasks` angelegt und wieder gelöscht: keine Änderung, sie fehlt.
fn verlauf(tm: &TaskManager, tasks: &[&str]) -> Result<BTreeMap<String, Verlauf>, String> {
    let mut aus: BTreeMap<String, Verlauf> = BTreeMap::new();
    for (geloescht, p) in eintraege(tm, tasks)? {
        let Some(d) = p["datei"].as_str() else {
            continue;
        };
        match (geloescht, aus.get_mut(d)) {
            (false, Some(v)) => v.da = true,
            (false, None) => {
                let neu = p["neu"].as_bool();
                aus.insert(d.to_owned(), Verlauf { neu, da: true });
            }
            (true, Some(v)) if v.neu != Some(true) => v.da = false,
            (true, Some(_)) => {
                aus.remove(d);
            }
            // Angelegt hat sie ein früherer Schritt
            (true, None) => {
                let neu = Some(false);
                aus.insert(d.to_owned(), Verlauf { neu, da: false });
            }
        }
    }
    Ok(aus)
}

/// Vom Modell geänderte Dateien des Task `task_id` (relativ zum Arbeitsordner), nach
/// [`EREIGNIS_GEAENDERT`]; ohne die, die es wieder gelöscht hat.
pub(crate) fn geaenderte(tm: &TaskManager, task_id: &str) -> Result<BTreeSet<String>, String> {
    Ok(geaenderte_mit_herkunft(tm, &[task_id])?
        .into_keys()
        .collect())
}

/// Hat der Task `task_id` am Ende etwas geändert: eine Datei geschrieben, die noch daliegt, oder
/// eine gelöscht, die es vor ihm gab?
pub(crate) fn etwas_geaendert(tm: &TaskManager, task_id: &str) -> Result<bool, String> {
    Ok(!verlauf(tm, &[task_id])?.is_empty())
}

/// Wie [`geaenderte`] für mehrere Tasks, mit [`Schreibaufruf::neu`] der ersten Änderung je Datei.
pub(crate) fn geaenderte_mit_herkunft(
    tm: &TaskManager,
    tasks: &[&str],
) -> Result<BTreeMap<String, Option<bool>>, String> {
    Ok(verlauf(tm, tasks)?
        .into_iter()
        .filter(|(_, v)| v.da)
        .map(|(d, v)| (d, v.neu))
        .collect())
}

/// ADR-041: Hat das Modell `datei` in `tasks` selbst angelegt? `false` auch, wenn es sie vor seinem
/// ersten Aufruf gab, wenn das nicht feststeht oder wenn es sie schon wieder gelöscht hat.
pub(crate) fn angelegt(tm: &TaskManager, tasks: &[&str], datei: &str) -> Result<bool, String> {
    Ok(verlauf(tm, tasks)?
        .get(datei)
        .is_some_and(|v| v.da && v.neu == Some(true)))
}

/// ADR-041: Dateien, die das Modell in `tasks` angelegt und zuletzt wieder gelöscht hat, mit dem
/// SHA-256 der Kopie ([`crate::artefakte`]).
pub(crate) fn wieder_geloeschte(
    tm: &TaskManager,
    tasks: &[&str],
) -> Result<BTreeMap<String, String>, String> {
    let mut aus = BTreeMap::new();
    for (geloescht, p) in eintraege(tm, tasks)? {
        let Some(d) = p["datei"].as_str() else {
            continue;
        };
        if geloescht {
            let kopie = p["sha256"].as_str().unwrap_or_default();
            aus.insert(d.to_owned(), kopie.to_owned());
        } else {
            aus.remove(d);
        }
    }
    Ok(aus)
}

/// Pfade der erlaubten Schreibaufrufe, deren Ausgang niemand festhielt, weil der letzte Zug des Task
/// mittendrin abbrach: Vielleicht haben sie noch geschrieben.
pub(crate) fn ungewiss(tm: &TaskManager, task_id: &str) -> Result<BTreeSet<String>, String> {
    let mut offen: BTreeMap<String, String> = BTreeMap::new();
    let mut erledigt: HashSet<String> = HashSet::new();
    let mut im_zug = false;
    for e in tm.store().task_events(task_id).map_err(|e| e.to_string())? {
        if ![
            crate::zug::EREIGNIS_ZUG,
            EREIGNIS_GEAENDERT,
            EREIGNIS_GELOESCHT,
            "policy.decision",
        ]
        .contains(&e.kind.as_str())
        {
            continue;
        }
        let p = e.payload_value().map_err(|e| e.to_string())?;
        let aufruf = p["goose"]["tool_request_id"].as_str().unwrap_or_default();
        if e.kind == crate::zug::EREIGNIS_ZUG {
            im_zug = p["phase"] == "beginn";
            offen.clear();
        } else if e.kind != "policy.decision" || p["decision"]["effect"] != "allow" {
            // Zu einem Aufruf kann es mehrere Entscheidungen geben; eine Ablehnung genügt
            offen.remove(aufruf);
            erledigt.insert(aufruf.to_owned());
        } else if let Some(pfad) = p["action"]["path"]
            .as_str()
            .filter(|_| p["action"]["category"] == "write" && !erledigt.contains(aufruf))
        {
            offen.insert(aufruf.to_owned(), pfad.to_owned());
        }
    }
    Ok(if im_zug {
        offen.into_values().collect()
    } else {
        BTreeSet::new()
    })
}

/// Anzahl der erfolgreichen Schreib- und Löschaufrufe des Modells im Task `task_id` (MA-02: hat sich
/// seit dem letzten `build` etwas geändert?).
pub(crate) fn anzahl(tm: &TaskManager, task_id: &str) -> Result<usize, String> {
    Ok(eintraege(tm, &[task_id])?.len())
}

/// Die Aufrufe von `edit` der letzten Assistenten-Nachricht, die nichts änderten ([`Fehlschlag`])
/// und noch keine Hilfe bekamen.
pub fn ohne_wirkung(nachrichten: &[Message]) -> Vec<Ersetzung> {
    let Some(start) = nachrichten
        .iter()
        .rposition(|m| effective_role(m) == EffectiveRole::Assistant)
    else {
        return Vec::new();
    };
    let danach = &nachrichten[start + 1..];
    if danach
        .iter()
        .any(|m| !m.is_user_visible() && m.as_concat_text().starts_with(PRAEFIX))
    {
        return Vec::new();
    }
    let gescheitert: HashMap<&str, Fehlschlag> = danach
        .iter()
        .filter(|m| m.is_agent_visible())
        .flat_map(|m| &m.content)
        .filter_map(|c| match c {
            MessageContent::ToolResponse(a) => Some(a),
            _ => None,
        })
        .filter_map(|a| {
            let r = a
                .tool_result
                .as_ref()
                .ok()
                .filter(|r| r.is_error == Some(true))?;
            let art = r.content.iter().find_map(|b| {
                let t = &b.as_text()?.text;
                if t.starts_with(OHNE_TREFFER) {
                    Some(Fehlschlag::OhneTreffer)
                } else if t.starts_with(GLEICHER_TEXT) {
                    Some(Fehlschlag::GleicherText)
                } else {
                    None
                }
            })?;
            Some((a.id.as_str(), art))
        })
        .collect();
    nachrichten[start]
        .content
        .iter()
        .filter_map(|c| match c {
            MessageContent::ToolRequest(r) => {
                let art = *gescheitert.get(r.id.as_str())?;
                let call = r.tool_call.as_ref().ok()?;
                if schreibwerkzeug(&call.name) != Some("edit") {
                    return None;
                }
                Some(Ersetzung {
                    art,
                    aufruf: r.id.clone(),
                    pfad: text_arg(call, "path")?,
                    vorher: text_arg(call, "before")?,
                    nachher: text_arg(call, "after").unwrap_or_default(),
                })
            }
            _ => None,
        })
        .take(MAX_JE_NACHRICHT)
        .collect()
}

/// Die Operation einer Bridge (siehe Modul).
pub struct AenderungsOperation<F: FsCheck> {
    bridge: Bridge<F>,
}

impl<F: FsCheck> AenderungsOperation<F> {
    pub fn new(bridge: Bridge<F>) -> Self {
        AenderungsOperation { bridge }
    }
}

/// Hilfe zu einer Ersetzung ohne Wirkung; `Ok(None)`: Lesen nicht erlaubt oder nicht möglich.
fn hilfe<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    e: &Ersetzung,
) -> Result<Option<String>, String> {
    if e.art == Fehlschlag::GleicherText {
        return Ok(Some(HINWEIS_GLEICH.to_owned()));
    }
    let Some(sitzung) = bridge.innen.sitzung(session_id) else {
        return Ok(None);
    };
    let ziel = match bridge.innen.aussen(&sitzung, &e.pfad) {
        Some(z) => z,
        None => {
            let ao = crate::kontext::arbeitsordner(&sitzung)?;
            let Ok(p) = ao.aufloesen(&e.pfad) else {
                return Ok(None);
            };
            (ao, p)
        }
    };
    let (ao, p) = ziel;
    let zustand = crate::kontext::task_zustand(bridge, &sitzung.task_id)?;
    let goose = json!({
        "session_id": session_id,
        "tool_request_id": e.aufruf,
        "werkzeug": NAME,
    });
    let (erlaubt, _) = bridge.lesen_pruefen(&sitzung, &zustand, NAME, &goose, &p)?;
    if !erlaubt {
        return Ok(None);
    }
    Ok(
        proxy_index::naechste(&ao, &p, &e.vorher, &e.nachher, &Grenzen::default())
            .ok()
            .map(|b| b.text()),
    )
}

#[async_trait]
impl<F: FsCheck + Send + Sync + 'static> Operation<Session, GooseEffect>
    for AenderungsOperation<F>
{
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(
        &self,
        session: &Session,
        conversation: &Conversation,
        emit: &Emitter,
    ) -> Result<OperationResult<GooseEffect>> {
        let seit_auftrag = messages_since_kickoff(conversation)?;
        // Nach Werkzeugantworten und am Zugende (vor dem Stop-Gate), nicht nach eigenen Nachrichten
        if last_effective_role(seit_auftrag)? != EffectiveRole::Tool && !ends_turn(seit_auftrag) {
            return not_applicable();
        }
        let aufrufe = erfolgreiche(conversation.messages());
        let liste = ohne_wirkung(seit_auftrag);
        if aufrufe.is_empty() && liste.is_empty() {
            return not_applicable();
        }
        // Event Store und Dateien blockieren: eigener Thread
        let texte = tokio::task::spawn_blocking({
            let bridge = self.bridge.clone();
            let id = session.id.clone();
            move || {
                festhalten(&bridge, &id, &aufrufe)?;
                Ok::<_, String>(
                    liste
                        .iter()
                        // Ohne Event Store wird nicht gelesen, dann bleibt es bei der Antwort von
                        // Goose
                        .filter_map(|e| hilfe(&bridge, &id, e).unwrap_or_default())
                        .map(|t| format!("{PRAEFIX} {t}"))
                        .collect::<Vec<_>>(),
                )
            }
        })
        .await?
        .map_err(|e| anyhow!("changed files not recorded: {e}"))?;
        if texte.is_empty() {
            return not_applicable();
        }
        let nachricht = Message::user().with_text(texte.join("\n\n")).agent_only();
        applied([GooseEffect::from(emit.message(nachricht))])
    }
}
