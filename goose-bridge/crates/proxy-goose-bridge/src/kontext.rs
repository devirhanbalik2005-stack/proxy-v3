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
//! **AP 4.K-e, ursprüngliche Nachrichten wiederherstellen (E-V1, E-V5, ADR-031):** Nach einer
//! Verdichtung stellt Goose nur die letzte für das Modell sichtbare Benutzer-Nachricht neu, im
//! Proxy oft die Diagnose des Stop-Gate; der Auftrag stand dann nur noch in der Zusammenfassung
//! des Modells (R-H1, belegt mit KF-4.1). Läuft ein Zug ([`Bridge::kontext_zug`]) und hat das Modell
//! seit der Zusammenfassung noch nicht geantwortet, stellt die Operation die ursprünglichen
//! Nachrichten wörtlich wieder her ([`crate::originale`]): jede genau einmal, in ihrer Reihenfolge,
//! danach den letzten Hinweis des Proxy, zuletzt die Kontextnachricht. Goose liest das Gespräch
//! nach jeder Wirkung neu und beginnt mit allen Operationen von vorn, bevor es das Modell fragt; in
//! diesem Durchlauf prüft die Operation das gespeicherte Gespräch nach, auch gegen die Hashes im
//! Event Store ([`crate::zug::EREIGNIS_ZUG`]). Erst dann entsteht
//! [`crate::originale::EREIGNIS_ORIGINALE`] mit `vollstaendig` (einmal je Verdichtung). Stimmt etwas
//! nicht, endet der Zug mit Fehler, ohne Anfrage an das Modell (fail closed); der Task bleibt offen.
//!
//! **H-V4, Schicht nach der Verdichtung neu laden (IK-1c, D-H3):** Läuft ein Zug, hängt die
//! Operation nach jeder Verdichtung vor der nächsten Inferenz höchstens eine Nachricht nur für das
//! Modell an, gebaut mit [`proxy_context`]: Schritt des Arbeitsplans, geänderte Dateien mit SHA-256
//! (verbotene werden nicht genannt) und die letzte fehlgeschlagene Prüfung des Stop-Gate (nur wenn
//! seine letzte Entscheidung `FAIL` war); der Auftrag steht nicht darin, er ist eine eigene
//! Nachricht (AP 4.K-e). Ereignis [`EREIGNIS_KONTEXT`] mit Schichten, Größen und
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
//!
//! **H-V7, Ausschnitte und Verträge; Schicht zu Zugbeginn (D-H3):** Die Schicht enthält zusätzlich
//! Ausschnitte: zuerst die Orte der letzten fehlgeschlagenen Prüfung (höchstens [`MAX_ORTE`],
//! Zeilen um den Ort innerhalb des umgebenden Symbols, dazu seine erste Zeile), dann die Symbole
//! der geänderten C/C++-Dateien (je Symbol seine erste Zeile, höchstens [`MAX_SYMBOL_DATEIEN`]
//! Dateien mit je [`MAX_SYMBOLE_JE_DATEI`] Symbolen). Verträge: die Funktionen der clib-Registry,
//! die in diesen Ausschnitten und Dateien gerufen werden, gesperrte zuerst (ihr Vertrag nennt die
//! Sperre: `DO NOT USE`), höchstens [`MAX_VERTRAEGE`]; ohne Registry entfällt die Schicht. Jede
//! Datei wird höchstens einmal je Schicht mit der Richtlinie geprüft (gemeinsame Funktion
//! `Bridge::lesen_pruefen`, wie die Lesewerkzeuge; Entscheidung im Event Store, Werkzeug
//! [`NAME`]) und über den Index gelesen (keine Links, nur normale Dateien, Größengrenze);
//! verbotene Dateien ergeben keinen Ausschnitt. Das Budget hält `proxy_context` ein.
//! Die Schicht wird nach jeder Verdichtung und einmal zu Beginn jedes Zuges vor der ersten
//! Inferenz am Ende des Gesprächs angehängt (nur wenn es etwas gibt, Ereignis
//! [`EREIGNIS_KONTEXT`] mit Anlass `zugbeginn`). Frühere Schichten
//! bleiben stehen (D-H3: kein rollendes Ausblenden, der Anfang des Prompts bleibt stabil). Goose
//! verdichtet erst nach den Operationen; eine Schicht zu Zugbeginn geht dann in die Verdichtung
//! ein, und die neu gestellte Kopie blendet H-V4 aus (das Modell sieht genau eine Schicht).
//!
//! **H-V8, Zusammenfassungen (D-H8):** Brauchen die Symbole einer geänderten Datei mehr Platz, als
//! die Schicht der Ausschnitte hat, und gibt es einen S1-Server im Profil, steht statt der Symbole
//! eine Zusammenfassung der Datei in der Schicht (aus dem Cache oder einmal von S1, als
//! ungeprüft gekennzeichnet; [`crate::zusammenfassung`]).
//!
//! **AP 4.I, I-V6, Plan-Schicht:** Im Schritt-Zug ([`crate::ablauf`]) trägt die Schicht den
//! aktuellen Schritt des freigegebenen Arbeitsplans (`step k of n`, Titel, Beschreibung, Kriterien,
//! erwartete Dateien, erledigte Schritte mit der Kurzform ihres Nachweises; [`Zugquellen::plan`]).
//! Sie steht in der Schicht zu Zugbeginn (dann gibt es in einem Schritt-Zug immer eine) und nach
//! jeder Verdichtung; ihr Text ist wie jede Schicht als Daten gekennzeichnet.
//!
//! **AP 4.J-b, J-V8, Schicht `wissen`:** die Titel der gültigen Memory-Einträge des Arbeitsordners
//! ([`crate::gedaechtnis`]), zu Zugbeginn und nach jeder Verdichtung, auch im PLAN-Zug. Gebundene
//! Dateien prüft die Bridge wie alle Dateien der Schicht höchstens einmal (Richtlinie, Ereignis).
//! Ohne Einträge oder ohne Regel für `proxy_knowledge__memory` bleibt die Schicht leer.
//! [`EREIGNIS_KONTEXT`] nennt die Ids (`wissen`), nie die Titel.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use goose::agents::state_machine::{
    applied, not_applicable, yielded_with, ConversationEffect, Emitter, GooseEffect, Operation,
    OperationResult,
};
use goose::conversation::message::Message;
use goose::conversation::Conversation;
use goose::session::Session;
use proxy_index::{Arbeitsordner, Grenzen, IndexFehler, ModellPfad, Sprache};
use proxy_knowledge::{abfragen, Registry};
use proxy_policy::fs::FsCheck;
use proxy_sandbox::protokoll::Sha256Hex;
use serde_json::{json, Value};

use crate::abbildung::Sitzung;
use crate::originale::{self, Grund, Original, Zugnachricht, EREIGNIS_ORIGINALE};
use crate::pruefung::EREIGNIS_TOR;
use crate::zug::EREIGNIS_ZUG;
use crate::Bridge;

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
/// H-V7: höchstens so viele Orte der letzten Diagnose mit Ausschnitt.
pub const MAX_ORTE: usize = 8;
/// H-V7: so viele Zeilen vor und nach dem Ort einer Diagnose (innerhalb des umgebenden Symbols).
pub const UMFELD: usize = 3;
/// H-V7: höchstens so viele geänderte C/C++-Dateien mit ihren Symbolen.
pub const MAX_SYMBOL_DATEIEN: usize = 10;
/// H-V7: höchstens so viele Symbole je geänderter Datei.
pub const MAX_SYMBOLE_JE_DATEI: usize = 30;
/// H-V7: höchstens so viele Verträge.
pub const MAX_VERTRAEGE: usize = 6;
/// H-V7: Notiz [`NOTIZ_SCHICHT`] der Schicht zu Zugbeginn (statt der Kennung einer
/// Zusammenfassung).
pub const NOTIZ_ZUGBEGINN: &str = "zugbeginn";

/// Quellen der Schicht für einen Zug (H-V7, H-V8).
#[derive(Debug, Clone, Default)]
pub struct Zugquellen {
    /// Registry für die Verträge (H-V7), dieselbe wie für `proxy_knowledge`.
    pub registry: Option<Arc<Registry>>,
    /// S1 für Zusammenfassungen großer Dateien (H-V8); ohne S1 im Profil keiner (D-H8).
    pub zusammenfasser: Option<Arc<crate::modell::Zusammenfasser>>,
    /// AP 4.I, I-V6: aktueller Schritt des Arbeitsplans für die Plan-Schicht (nur im
    /// Schritt-Zug, [`crate::ablauf`]); zu Zugbeginn und nach jeder Verdichtung eingespielt.
    pub plan: Option<proxy_context::PlanSchritt>,
}

/// Angaben eines laufenden Zuges für die Schicht (H-V4, H-V7, H-V8).
#[derive(Debug, Clone)]
pub(crate) struct Zugdaten {
    nr: u64,
    /// AP 4.K-e: die Nachricht, mit der dieser Zug begann.
    nachricht: Zugnachricht,
    budget: proxy_context::Budget,
    /// Registry für die Verträge (H-V7), dieselbe wie für `proxy_knowledge`.
    registry: Option<Arc<Registry>>,
    /// S1 für Zusammenfassungen (H-V8).
    zusammenfasser: Option<Arc<crate::modell::Zusammenfasser>>,
    /// AP 4.I, I-V6: Schritt des Arbeitsplans (Plan-Schicht).
    plan: Option<proxy_context::PlanSchritt>,
    /// Die Schicht zu Zugbeginn ist erledigt (eingespielt, leer oder nach einer Verdichtung).
    beginn: bool,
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
    /// H-V4: meldet einen Zug der Sitzung an: seine Nachricht (AP 4.K-e) und das Budget der
    /// Schichten aus dem Kontext des Servers (`kontext_tokens`). Ein zu kleiner Kontext ist ein
    /// Fehler (kein Zug, statt eines Überlaufs, `proxy_context::Fehler`).
    pub fn kontext_zug(
        &self,
        session_id: &str,
        nachricht: &Zugnachricht,
        kontext_tokens: usize,
    ) -> Result<KontextZug<F>, String> {
        self.kontext_zug_mit(session_id, nachricht, kontext_tokens, Zugquellen::default())
    }

    /// H-V7, H-V8: wie [`Bridge::kontext_zug`], mit der clib-Registry für die Verträge der Schicht
    /// (`Lesewerkzeuge::registry`; ohne Registry entfällt die Schicht der Verträge) und S1 für
    /// Zusammenfassungen (`Modellzugang::zusammenfasser`; ohne S1 keine).
    pub fn kontext_zug_mit(
        &self,
        session_id: &str,
        nachricht: &Zugnachricht,
        kontext_tokens: usize,
        quellen: Zugquellen,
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
                    nachricht: nachricht.clone(),
                    budget,
                    registry: quellen.registry,
                    zusammenfasser: quellen.zusammenfasser,
                    plan: quellen.plan,
                    beginn: false,
                },
            );
        Ok(KontextZug {
            bridge: self.clone(),
            session_id: session_id.to_owned(),
            nr,
        })
    }

    /// H-V7: markiert die Schicht zu Zugbeginn des Zuges `nr` der Sitzung als erledigt; `true`,
    /// wenn sie es noch nicht war (genau einmal je Zug, auch wenn die Operation erneut läuft).
    fn beginn_markieren(&self, session_id: &str, nr: u64) -> bool {
        let Ok(mut z) = self.innen.zuege.lock() else {
            return false;
        };
        match z.get_mut(session_id) {
            Some(d) if d.nr == nr && !d.beginn => {
                d.beginn = true;
                true
            }
            _ => false,
        }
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

    pub(crate) fn als_json(&self) -> Value {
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
pub(crate) fn ereignisse<F: FsCheck + Send + Sync + 'static>(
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
pub(crate) fn geschriebene_pfade<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    task_id: &str,
) -> Result<BTreeSet<String>, String> {
    let alle = ereignisse(bridge, task_id, "policy.decision")?;
    let abgelehnt: HashSet<&str> = alle
        .iter()
        .filter(|(_, p)| p["decision"]["effect"] != "allow")
        .filter_map(|(_, p)| p["goose"]["tool_request_id"].as_str())
        .collect();
    // ADR-049: Kommandos der Projekt-Shell schreiben ohne einzelne Entscheidung; ihr Ereignis nennt den Pfad
    let shell = ereignisse(bridge, task_id, crate::aenderungen::EREIGNIS_GEAENDERT)?;
    let shell = shell
        .iter()
        .filter_map(|(_, p)| p["pfad"].as_str().map(str::to_owned));
    Ok(alle
        .iter()
        .filter(|(_, p)| p["action"]["category"] == "write" && p["decision"]["effect"] == "allow")
        .filter(|(_, p)| {
            p["goose"]["tool_request_id"]
                .as_str()
                .is_some_and(|id| !abgelehnt.contains(id))
        })
        .filter_map(|(_, p)| p["action"]["path"].as_str().map(str::to_owned))
        .chain(shell)
        .collect())
}

pub(crate) fn task_zustand<F: FsCheck + Send + Sync + 'static>(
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

pub(crate) fn arbeitsordner(sitzung: &Sitzung) -> Result<Arbeitsordner, String> {
    let ordner = sitzung
        .arbeitsordner
        .to_str()
        .ok_or("the working directory is not valid Unicode")?;
    Arbeitsordner::neu(ordner).map_err(|e| e.to_string())
}

/// Liest eine Datei, die die Richtlinie erlaubt hat, und gibt ihren Zustand zurück.
pub(crate) fn hash_von(ao: &Arbeitsordner, p: &proxy_index::ModellPfad) -> Dateizustand {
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
    geaenderte_dateien_als(bridge, session_id, sitzung, NAME)
}

/// AP 4.J-a, J-V2: wie [`geaenderte_dateien`]; die Leseentscheidungen stehen unter dem Werkzeug
/// `werkzeug` im Event Store (etwa `proxy_wiederaufnahme` für den Stand am Ende eines Zuges).
pub(crate) fn geaenderte_dateien_als<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    sitzung: &Sitzung,
    werkzeug: &str,
) -> Result<Dateien, String> {
    let pfade = geschriebene_pfade(bridge, &sitzung.task_id)?;
    // AP 4.I-b, I-V11: Entscheidungen nennen den Pfad im Hauptordner; eine Strang-Sitzung liest
    // die Datei in ihrer Kopie
    let strang = bridge.strangpfade(sitzung);
    let flavor = bridge.innen.engine.policy().flavor();
    let pfade: Vec<String> = pfade
        .into_iter()
        .map(|p| match &strang {
            Some(sp) => sp.physisch(&p, flavor).unwrap_or(p),
            None => p,
        })
        .collect();
    let ao = arbeitsordner(sitzung)?;
    let zustand = task_zustand(bridge, &sitzung.task_id)?;
    let goose = json!({ "session_id": session_id, "werkzeug": werkzeug });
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
        let (erlaubt, _) = bridge.lesen_pruefen(sitzung, &zustand, werkzeug, &goose, &p)?;
        let z = if erlaubt {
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

pub(crate) fn aufzeichnen<F: FsCheck + Send + Sync + 'static>(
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

/// H-V7, H-V8: Ausschnitte, Zusammenfassungen und Verträge einer Schicht.
#[derive(Debug, Default)]
struct Teile {
    /// AP 4.J-b: gültige Memory-Einträge.
    wissen: Vec<proxy_context::Wissenszeile>,
    ausschnitte: Vec<proxy_context::Ausschnitt>,
    zusammenfassungen: Vec<proxy_context::Zusammenfassung>,
    vertraege: Vec<proxy_context::Vertrag>,
}

/// H-V7: liest C/C++-Dateien für Ausschnitte und Verträge. Jede Datei wird höchstens einmal mit
/// der Richtlinie geprüft ([`Bridge::lesen_pruefen`], Werkzeug [`NAME`]; die geänderten Dateien
/// sind schon geprüft) und über den Index gelesen (keine Links, nur normale Dateien, Schreibweise
/// wie auf der Platte, Größengrenze).
struct Leser<'a, F: FsCheck> {
    bridge: &'a Bridge<F>,
    sitzung: &'a Sitzung,
    zustand: String,
    goose: Value,
    ao: Arbeitsordner,
    index: proxy_index::Index,
    erlaubt: HashMap<String, bool>,
}

impl<F: FsCheck + Send + Sync + 'static> Leser<'_, F> {
    /// Die C/C++-Datei `p`, wenn die Richtlinie das Lesen erlaubt und sie sich lesen lässt.
    fn datei(&mut self, p: &ModellPfad) -> Result<Option<Arc<proxy_index::Datei>>, String> {
        if Sprache::aus_pfad(&p.relativ).is_none() {
            return Ok(None);
        }
        let erlaubt = match self.erlaubt.get(&p.relativ) {
            Some(e) => *e,
            None => {
                let (e, _) =
                    self.bridge
                        .lesen_pruefen(self.sitzung, &self.zustand, NAME, &self.goose, p)?;
                self.erlaubt.insert(p.relativ.clone(), e);
                e
            }
        };
        if !erlaubt {
            return Ok(None);
        }
        Ok(self.index.datei(&self.ao, p, &Grenzen::default()).ok())
    }
}

/// Orte (Datei, Zeile) der Diagnose in ihrer Reihenfolge, ohne Wiederholung, höchstens
/// [`MAX_ORTE`] (erkannt wie im Bericht des Stop-Gate, `proxy_sandbox::diagnose`).
pub fn diagnose_orte(diagnose: &[String]) -> Vec<(String, usize)> {
    let mut orte: Vec<(String, usize)> = Vec::new();
    for d in proxy_sandbox::diagnose::zerlegen(&diagnose.join("\n")) {
        let (Some(datei), Some(zeile)) = (d.datei, d.zeile) else {
            continue;
        };
        let o = (datei, zeile as usize);
        if !orte.contains(&o) {
            orte.push(o);
        }
        if orte.len() >= MAX_ORTE {
            break;
        }
    }
    orte
}

fn zeilennummer(z: usize) -> u32 {
    u32::try_from(z).unwrap_or(u32::MAX)
}

/// Ausschnitt am Ort `zeile` der Datei `rel`: bis zu [`UMFELD`] Zeilen davor und danach innerhalb
/// des innersten umgebenden Symbols, dazu dessen erste Zeile; schon gezeigte Zeilen am Rand
/// entfallen. Die Aufrufe im Ausschnitt kommen nach `aufrufe`.
fn ort_ausschnitt(
    rel: &str,
    datei: &proxy_index::Datei,
    zeile: usize,
    teile: &mut Teile,
    gezeigt: &mut HashSet<(String, usize)>,
    aufrufe: &mut Vec<String>,
) {
    let zeilen = proxy_index::text::zeilen(&datei.text);
    if zeile == 0 || zeile > zeilen.len() {
        return;
    }
    let mut a = zeile.saturating_sub(UMFELD).max(1);
    let mut b = (zeile + UMFELD).min(zeilen.len());
    let umgebend = datei
        .quelle
        .symbole
        .iter()
        .filter(|s| s.von >= 1 && s.von <= zeile && zeile <= s.bis)
        .min_by_key(|s| s.bis - s.von);
    if let Some(s) = umgebend {
        a = a.max(s.von);
        b = b.min(s.bis);
        if s.von < a && gezeigt.insert((rel.to_owned(), s.von)) {
            teile.ausschnitte.push(proxy_context::Ausschnitt {
                pfad: rel.to_owned(),
                erste_zeile: zeilennummer(s.von),
                text: zeilen[s.von - 1].to_owned(),
            });
        }
    }
    while a <= b && gezeigt.contains(&(rel.to_owned(), a)) {
        a += 1;
    }
    while b >= a && gezeigt.contains(&(rel.to_owned(), b)) {
        b -= 1;
    }
    if a > b {
        return;
    }
    for z in a..=b {
        gezeigt.insert((rel.to_owned(), z));
    }
    teile.ausschnitte.push(proxy_context::Ausschnitt {
        pfad: rel.to_owned(),
        erste_zeile: zeilennummer(a),
        text: zeilen[a - 1..b].join("\n"),
    });
    aufrufe.extend(
        datei
            .quelle
            .aufrufe
            .iter()
            .filter(|x| a <= x.zeile && x.zeile <= b)
            .map(|x| x.name.clone()),
    );
}

/// Verträge der gerufenen Funktionen, die in der Registry stehen: jede Funktion einmal, gesperrte
/// zuerst (ihr Vertrag nennt die Sperre), sonst in der Reihenfolge der Aufrufe; höchstens
/// [`MAX_VERTRAEGE`].
fn vertraege(reg: &Registry, aufrufe: &[String]) -> Vec<proxy_context::Vertrag> {
    let mut gesehen = HashSet::new();
    let mut liste: Vec<(&String, &proxy_knowledge::Funktion)> = Vec::new();
    for name in aufrufe {
        let Some(f) = reg.funktion(name) else {
            continue;
        };
        if gesehen.insert((f.library.as_str(), f.name.as_str())) {
            liste.push((name, f));
        }
    }
    liste.sort_by_key(|(_, f)| f.gesperrt().is_empty());
    liste
        .into_iter()
        .take(MAX_VERTRAEGE)
        .map(|(name, _)| proxy_context::Vertrag {
            name: name.clone(),
            text: abfragen::vertrag(reg, name),
        })
        .collect()
}

/// Zeichen, die die Symbole einer Datei als Ausschnitte bräuchten (alle, ohne Grenze je Datei).
fn symbolbedarf(rel: &str, datei: &proxy_index::Datei, zeilen: &[&str]) -> usize {
    datei
        .quelle
        .symbole
        .iter()
        .filter_map(|s| {
            let z = zeilen.get(s.von.checked_sub(1)?)?;
            Some(
                format!("| {rel} from line {}:", s.von).chars().count()
                    + format!("|   {}: {z}", s.von).chars().count()
                    + 2,
            )
        })
        .sum()
}

/// H-V7, H-V8: Ausschnitte (Orte der Diagnose, Symbole der geänderten Dateien oder ihre
/// Zusammenfassung) und Verträge; AP 4.J-b: die Titel der gültigen Memory-Einträge.
fn teile<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    sitzung: &Sitzung,
    dateien: &Dateien,
    diagnose: &[String],
    zug: &Zugdaten,
    handle: &tokio::runtime::Handle,
) -> Result<Teile, String> {
    let zustand = task_zustand(bridge, &sitzung.task_id)?;
    let mut geprueft: crate::gedaechtnis::Geprueft = dateien
        .liste
        .iter()
        .map(|d| (d.pfad.clone(), d.zustand.clone()))
        .collect();
    let mut teile = Teile {
        wissen: crate::gedaechtnis::index(
            bridge,
            session_id,
            sitzung,
            &zustand,
            NAME,
            &mut geprueft,
        )?,
        ..Teile::default()
    };
    let platz = zug.budget.schicht(proxy_context::Art::Ausschnitte);
    let mut zusammengefasst = 0usize;
    let mut leser = Leser {
        bridge,
        sitzung,
        zustand,
        goose: json!({ "session_id": session_id, "werkzeug": NAME }),
        ao: arbeitsordner(sitzung)?,
        index: proxy_index::Index::neu(),
        erlaubt: geprueft
            .into_iter()
            .filter_map(|(pfad, z)| match z {
                Dateizustand::Hash(_) => Some((pfad, true)),
                Dateizustand::Verweigert => Some((pfad, false)),
                _ => None,
            })
            .collect(),
    };
    let mut gezeigt: HashSet<(String, usize)> = HashSet::new();
    let mut aufrufe: Vec<String> = Vec::new();
    for (pfad, zeile) in diagnose_orte(diagnose) {
        let Ok(p) = leser.ao.aufloesen(&pfad) else {
            continue;
        };
        if let Some(datei) = leser.datei(&p)? {
            ort_ausschnitt(
                &p.relativ,
                &datei,
                zeile,
                &mut teile,
                &mut gezeigt,
                &mut aufrufe,
            );
        }
    }
    let geaendert = dateien
        .liste
        .iter()
        .filter(|d| matches!(d.zustand, Dateizustand::Hash(_)))
        .filter(|d| Sprache::aus_pfad(&d.pfad).is_some())
        .take(MAX_SYMBOL_DATEIEN);
    for d in geaendert {
        let Ok(p) = leser.ao.aufloesen(&d.pfad) else {
            continue;
        };
        let Some(datei) = leser.datei(&p)? else {
            continue;
        };
        let zeilen = proxy_index::text::zeilen(&datei.text);
        // H-V8: zu groß für die Schicht → Zusammenfassung (Cache oder S1), wenn es S1 gibt
        if let Some(zf) = zug.zusammenfasser.as_deref() {
            if zusammengefasst < crate::zusammenfassung::MAX_JE_SCHICHT
                && symbolbedarf(&p.relativ, &datei, &zeilen) > platz
            {
                zusammengefasst += 1;
                if let Some(z) = crate::zusammenfassung::holen(
                    bridge,
                    session_id,
                    sitzung,
                    zf,
                    handle,
                    NAME,
                    &p.relativ,
                    &datei.text,
                    platz / 2,
                )? {
                    teile
                        .zusammenfassungen
                        .push(proxy_context::Zusammenfassung {
                            pfad: p.relativ.clone(),
                            sha256: z.datei_sha256,
                            modell: crate::zusammenfassung::MODELL.to_owned(),
                            text: z.text,
                        });
                    aufrufe.extend(datei.quelle.aufrufe.iter().map(|x| x.name.clone()));
                    continue;
                }
            }
        }
        for sym in datei.quelle.symbole.iter().take(MAX_SYMBOLE_JE_DATEI) {
            let Some(text) = sym.von.checked_sub(1).and_then(|i| zeilen.get(i)) else {
                continue;
            };
            if gezeigt.insert((p.relativ.clone(), sym.von)) {
                teile.ausschnitte.push(proxy_context::Ausschnitt {
                    pfad: p.relativ.clone(),
                    erste_zeile: zeilennummer(sym.von),
                    text: (*text).to_owned(),
                });
            }
        }
        aufrufe.extend(datei.quelle.aufrufe.iter().map(|x| x.name.clone()));
    }
    if let Some(reg) = zug.registry.as_deref() {
        teile.vertraege = vertraege(reg, &aufrufe);
    }
    Ok(teile)
}

/// H-V4, H-V7: die Eingabe der Schicht (`plan`: Schritt des Arbeitsplans im Schritt-Zug, AP 4.I,
/// I-V6).
fn eingabe(
    plan: Option<&proxy_context::PlanSchritt>,
    dateien: &Dateien,
    teile: Teile,
    diagnose: Vec<String>,
) -> proxy_context::Eingabe {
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
        plan: plan.cloned(),
        wissen: teile.wissen,
        dateien: liste,
        ausschnitte: teile.ausschnitte,
        zusammenfassungen: teile.zusammenfassungen,
        vertraege: teile.vertraege,
        diagnosen: if diagnose.is_empty() {
            Vec::new()
        } else {
            vec![diagnose.join("\n")]
        },
    }
}

/// Stellt die Schicht aus `e` zusammen und hält [`EREIGNIS_KONTEXT`] fest (`payload`: Sitzung,
/// Anlass und Bezug; dazu Größen und Hashes, nie Inhalte). `None`: nichts einzuspielen.
fn schicht_festhalten<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    sitzung: &Sitzung,
    budget: &proxy_context::Budget,
    e: &proxy_context::Eingabe,
    mut payload: Value,
) -> Result<Option<String>, String> {
    let Some(kontext) = proxy_context::zusammenstellen(e, budget) else {
        return Ok(None);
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
    payload["zeichen"] = json!(kontext.zeichen());
    payload["budget"] = json!(budget.gesamt());
    payload["sha256"] = json!(kontext.sha256());
    payload["schichten"] = json!(schichten);
    if !e.wissen.is_empty() {
        payload["wissen"] = json!(e.wissen.iter().map(|w| w.id.as_str()).collect::<Vec<_>>());
    }
    aufzeichnen(bridge, &sitzung.task_id, EREIGNIS_KONTEXT, &payload)?;
    Ok(Some(kontext.text))
}

/// H-V7 (blockierend): die Schicht zu Zugbeginn; `None`, wenn es nichts gibt (etwa im ersten Zug
/// eines Task ohne Arbeitsplan).
fn zu_zugbeginn<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    sitzung: &Sitzung,
    zug: &Zugdaten,
    handle: &tokio::runtime::Handle,
) -> Result<Option<String>, String> {
    let dateien = geaenderte_dateien(bridge, session_id, sitzung)?;
    let diagnose = letzte_diagnose(bridge, &sitzung.task_id)?;
    let t = teile(
        bridge, session_id, sitzung, &dateien, &diagnose, zug, handle,
    )?;
    let e = eingabe(zug.plan.as_ref(), &dateien, t, diagnose);
    schicht_festhalten(
        bridge,
        sitzung,
        &zug.budget,
        &e,
        json!({ "session_id": session_id, "anlass": NOTIZ_ZUGBEGINN }),
    )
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

/// AP 4.K-e: die ursprünglichen Nachrichten, die nach der Zusammenfassung vollständig dastehen
/// müssen, und ein Grund, falls das schon jetzt ausgeschlossen ist.
type Soll = (Vec<Original>, Option<Grund>);

/// E-V5: hält das Ergebnis zur Zusammenfassung `k` als [`EREIGNIS_ORIGINALE`] fest; `vollstaendig`
/// nur einmal je Verdichtung, auch über einen Neustart hinweg.
fn originale_festhalten<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    sitzung: &Sitzung,
    k: &str,
    soll: &[Original],
    ergebnis: Result<&originale::Befund, Grund>,
) -> Result<(), String> {
    let hier = |p: &Value| p["nachricht"] == k && p["session_id"] == session_id;
    if ergebnis.is_ok()
        && ereignisse(bridge, &sitzung.task_id, EREIGNIS_ORIGINALE)?
            .iter()
            .any(|(_, p)| hier(p) && p["status"] == "vollstaendig")
    {
        return Ok(());
    }
    let (verdichtung, _) = verdichtung_von(bridge, session_id, sitzung, k)?;
    let mut payload = originale::ereignis(soll, ergebnis);
    payload["session_id"] = json!(session_id);
    payload["anlass"] = json!("verdichtung");
    payload["nachricht"] = json!(k);
    payload["verdichtung_nr"] = verdichtung.map_or(Value::Null, |v| v["nr"].clone());
    aufzeichnen(bridge, &sitzung.task_id, EREIGNIS_ORIGINALE, &payload)
}

/// E-V1, E-V5: Ablehnung festhalten; gibt die Meldung zurück, mit der der Zug endet.
fn originale_ablehnen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    sitzung: &Sitzung,
    k: &str,
    soll: &[Original],
    grund: Grund,
) -> String {
    let festgehalten = originale_festhalten(bridge, session_id, sitzung, k, soll, Err(grund));
    let mut meldung = format!(
        "the original messages of this session are not confirmed after a compaction ({}): no \
         request goes to the model, the task stays open. Start the turn again; if this repeats, \
         use a new session for the task",
        grund.als_str()
    );
    if let Err(e) = festgehalten {
        meldung.push_str(&format!(" (refusal not recorded: {e})"));
    }
    meldung
}

/// Hashes der ursprünglichen Nachrichten dieser Sitzung aus dem Event Store
/// ([`EREIGNIS_ZUG`], `phase: beginn`).
fn nachrichten_hashes<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    sitzung: &Sitzung,
) -> Result<HashMap<String, String>, String> {
    let text = |v: &Value| v.as_str().map(str::to_owned);
    Ok(ereignisse(bridge, &sitzung.task_id, EREIGNIS_ZUG)?
        .iter()
        .filter(|(_, p)| p["phase"] == "beginn" && p["session_id"] == session_id)
        .filter_map(|(_, p)| {
            let n = &p["nachricht"];
            Some((text(&n["id"])?, text(&n["sha256"])?))
        })
        .collect())
}

/// E-V1 (blockierend), vor dem Einfügen: die gespeicherten Originale gegen den Event Store.
fn originale_vorpruefen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    sitzung: &Sitzung,
    k: &str,
    (soll, grund): &Soll,
) -> Result<(), String> {
    let store = nachrichten_hashes(bridge, session_id, sitzung)?;
    grund
        .map_or_else(|| originale::hashes_pruefen(soll, &store), Err)
        .map_err(|g| originale_ablehnen(bridge, session_id, sitzung, k, soll, g))
}

/// Nach einer Verdichtung (blockierend): H-V2 festhalten, wenn noch nicht geschehen; H-V5 prüfen;
/// die Originale vorprüfen (AP 4.K-e, `soll`); mit Zug (H-V4) die Schicht bauen und
/// [`EREIGNIS_KONTEXT`] festhalten.
#[allow(clippy::too_many_arguments)]
fn nach_verdichtung<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    sitzung: &Sitzung,
    z: &Message,
    eingabe_tokens: Option<i64>,
    zug: Option<&Zugdaten>,
    soll: Option<&Soll>,
    handle: &tokio::runtime::Handle,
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
    if let Some(soll) = soll {
        originale_vorpruefen(bridge, session_id, sitzung, &k, soll)?;
    }
    let diagnose = letzte_diagnose(bridge, &sitzung.task_id)?;
    let t = teile(
        bridge, session_id, sitzung, &dateien, &diagnose, zug, handle,
    )?;
    let e = eingabe(zug.plan.as_ref(), &dateien, t, diagnose);
    let payload = json!({
        "session_id": session_id,
        "anlass": "verdichtung",
        "nachricht": k,
        "verdichtung_nr": v["nr"],
    });
    Ok(
        match schicht_festhalten(bridge, sitzung, &zug.budget, &e, payload)? {
            Some(text) => Nach::Schicht(text),
            None => Nach::Nichts,
        },
    )
}

/// Ist `m` eine frühere Schicht der Operation (etwa von Goose nach einer Verdichtung neu gestellt)?
/// Erkannt am Anfang des Rahmentextes, der auch für Schichten von vor AP 4.K-e gilt. Eine Nachricht
/// eines Menschen ist nie eine Schicht.
fn fruehere_schicht(m: &Message) -> bool {
    m.is_agent_visible()
        && !m.is_user_visible()
        && m.role == rmcp::model::Role::User
        && m.as_concat_text().starts_with(proxy_context::ANFANG)
}

/// Führt `f` in einem eigenen Thread aus (Event Store, Dateien und S1 blockieren).
async fn blockierend<T: Send + 'static>(
    was: &str,
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| anyhow::anyhow!("proxy context stopped: {e}"))?
        .map_err(|e| anyhow::anyhow!("{was} (fail closed): {e}"))
}

/// Blendet `m` für das Modell aus; für den Menschen bleibt alles, wie es war.
fn ausblenden(m: &Message) -> Option<GooseEffect> {
    m.id.clone().map(|message_id| {
        ConversationEffect::SetMessageVisibility {
            message_id,
            user_visible: m.metadata.user_visible,
            agent_visible: false,
        }
        .into()
    })
}

impl<F: FsCheck + Send + Sync + 'static> KontextOperation<F> {
    /// H-V2, H-V4, H-V5 und AP 4.K-e: die Verdichtung `z`; `None`: nichts (mehr) zu tun, weiter mit
    /// dem Zugbeginn.
    async fn verdichtung(
        &self,
        session: &Session,
        conversation: &Conversation,
        z: &Message,
        zug: Option<Zugdaten>,
        emit: &Emitter,
    ) -> Result<Option<OperationResult<GooseEffect>>> {
        let k = kennung(z);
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
        // die Notiz fehlt oder es keine Schicht gab).
        let gesehen = self.gesehen.lock().map(|g| g.contains(&k)).unwrap_or(false);
        let behandelt = schicht_da || gesehen;
        // AP 4.K-e: Originale nur im Zug und nur, solange das Modell seit der Zusammenfassung nicht
        // geantwortet hat; ein laufendes Gespräch wird nie nachträglich umgebaut
        let offen = zug
            .as_ref()
            .filter(|_| !originale::beantwortet(danach))
            .map(|d| d.nachricht.clone());
        if behandelt && offen.is_none() {
            return Ok(None);
        }
        // Ohne verknüpften Task nichts festzuhalten
        let Some(sitzung) = self.bridge.innen.sitzung(&session.id) else {
            return Ok(None);
        };
        let mut schritte = originale::Schritte::default();
        let soll: Option<Soll> = offen.map(|n| {
            match originale::soll(nachrichten, &n.id, n.art) {
                Ok(soll) => {
                    schritte = originale::herstellen(nachrichten, ab, &k, &soll);
                    // Nach der eigenen Wirkung muss alles stehen, sonst nie eine zweite
                    let grund = (gesehen && !schritte.leer()).then_some(Grund::Unvollstaendig);
                    (soll, grund)
                }
                Err(grund) => (Vec::new(), Some(grund)),
            }
        });
        let mut schicht = None;
        if !behandelt {
            let nr = zug.as_ref().map(|d| d.nr);
            let nach = blockierend("compaction not handled", {
                let bridge = self.bridge.clone();
                let id = session.id.clone();
                let sitzung = sitzung.clone();
                let z = z.clone();
                let tokens = session.usage.input_tokens;
                let soll = soll.clone();
                let handle = tokio::runtime::Handle::current();
                move || {
                    nach_verdichtung(
                        &bridge,
                        &id,
                        &sitzung,
                        &z,
                        tokens,
                        zug.as_ref(),
                        soll.as_ref(),
                        &handle,
                    )
                }
            })
            .await?;
            // Nach einer Verdichtung im Zug keine eigene Schicht zu Zugbeginn mehr (H-V7)
            if let Some(nr) = nr {
                self.bridge.beginn_markieren(&session.id, nr);
            }
            match nach {
                Nach::Nichts => {}
                Nach::Erschoepft(hinweis) => {
                    self.merken(&k);
                    return yielded_with([emit.message(crate::stopgate::notiz(hinweis)).into()])
                        .map(Some);
                }
                Nach::Schicht(text) => schicht = Some(text),
            }
        } else if let Some(soll) = soll
            .clone()
            .filter(|(_, grund)| grund.is_some() || !schritte.leer())
        {
            // Abbruch zwischen zwei Wirkungen oder eine neue Nachricht: vor dem Einfügen prüfen
            let bridge = self.bridge.clone();
            let id = session.id.clone();
            let sitzung = sitzung.clone();
            let k = k.clone();
            blockierend("original messages not restored", move || {
                originale_vorpruefen(&bridge, &id, &sitzung, &k, &soll)
            })
            .await?;
        }
        self.merken(&k);
        // Zuerst anhängen (Originale, Hinweis, Schicht), dann ausblenden: bricht der Vorgang
        // dazwischen ab, fehlt nichts
        let mut verbergen: Vec<GooseEffect> = schritte
            .ausblenden
            .iter()
            .filter_map(|&i| ausblenden(&nachrichten[i]))
            .collect();
        let mut effekte: Vec<GooseEffect> = schritte
            .anhaengen
            .into_iter()
            .map(|m| ConversationEffect::AppendMessage(m).into())
            .collect();
        if let Some(text) = schicht {
            // Es gilt genau eine Schicht; Kopien von Goose ordnet AP 4.K-e schon ein
            verbergen.extend(
                danach
                    .iter()
                    .filter(|m| fruehere_schicht(m))
                    .filter(|m| soll.is_none() || self.message_meta(m, NOTIZ_SCHICHT).is_some())
                    .filter_map(ausblenden),
            );
            let mut schicht = originale::nur_fuer_modell(nachrichten).with_text(text);
            self.set_message_meta(&mut schicht, NOTIZ_SCHICHT, json!(k));
            effekte.push(ConversationEffect::AppendMessage(schicht).into());
        }
        effekte.append(&mut verbergen);
        if !effekte.is_empty() {
            // Goose liest das Gespräch danach neu und beginnt wieder hier: dann folgt die Prüfung
            return applied(effekte).map(Some);
        }
        let Some((soll, _)) = soll else {
            return not_applicable().map(Some);
        };
        let ergebnis = originale::nachpruefen(nachrichten, ab, &k, &soll);
        let bridge = self.bridge.clone();
        let id = session.id.clone();
        blockierend("original messages not confirmed", move || {
            let store = nachrichten_hashes(&bridge, &id, &sitzung)?;
            match ergebnis.and_then(|b| originale::hashes_pruefen(&soll, &store).map(|()| b)) {
                Ok(b) => originale_festhalten(&bridge, &id, &sitzung, &k, &soll, Ok(&b)),
                Err(g) => Err(originale_ablehnen(&bridge, &id, &sitzung, &k, &soll, g)),
            }
        })
        .await?;
        Ok(None)
    }

    /// Merkt sich die Zusammenfassung `k` als bearbeitet (nur in diesem Prozess).
    fn merken(&self, k: &str) {
        if let Ok(mut g) = self.gesehen.lock() {
            g.insert(k.to_owned());
        }
    }

    /// H-V7: einmal je Zug vor der ersten Inferenz die Schicht anhängen, wenn es etwas gibt.
    async fn zugbeginn(
        &self,
        session: &Session,
        zug: Option<Zugdaten>,
    ) -> Result<OperationResult<GooseEffect>> {
        let Some(zug) = zug else {
            return not_applicable();
        };
        if zug.beginn || !self.bridge.beginn_markieren(&session.id, zug.nr) {
            return not_applicable();
        }
        let Some(sitzung) = self.bridge.innen.sitzung(&session.id) else {
            return not_applicable();
        };
        let bridge = self.bridge.clone();
        let id = session.id.clone();
        let handle = tokio::runtime::Handle::current();
        let text = blockierend("context layer not built", move || {
            zu_zugbeginn(&bridge, &id, &sitzung, &zug, &handle)
        })
        .await?;
        let Some(text) = text else {
            return not_applicable();
        };
        let mut schicht = Message::user().with_text(text).agent_only();
        self.set_message_meta(&mut schicht, NOTIZ_SCHICHT, json!(NOTIZ_ZUGBEGINN));
        applied(vec![ConversationEffect::AppendMessage(schicht).into()])
    }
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
        let zug = self
            .bridge
            .innen
            .zuege
            .lock()
            .ok()
            .and_then(|m| m.get(&session.id).cloned());
        if let Some(z) = letzte_zusammenfassung(conversation) {
            if let Some(r) = self
                .verdichtung(session, conversation, z, zug.clone(), emit)
                .await?
            {
                return Ok(r);
            }
        }
        self.zugbeginn(session, zug).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn datei(text: &str) -> proxy_index::Datei {
        proxy_index::Datei {
            text: text.to_owned(),
            quelle: proxy_index::quelle::analysieren(text, Sprache::C),
        }
    }

    const F: &str = "int x;\n\
int f(int a) {\n\
    int b = a;\n\
    b += 1;\n\
    b += 2;\n\
    b += g(b);\n\
    b += 3;\n\
    b += 4;\n\
    return b;\n\
}\n\
int h(void) { return 0; }\n";

    /// Ort in einer Funktion: erste Zeile des Symbols, dann [`UMFELD`] Zeilen davor und danach
    /// (nicht über das Symbol hinaus); schon gezeigte Zeilen am Rand entfallen; Aufrufe nur im
    /// Ausschnitt.
    #[test]
    fn ort_im_umgebenden_symbol() {
        let d = datei(F);
        let mut t = Teile::default();
        let mut gezeigt = HashSet::new();
        let mut aufrufe = Vec::new();
        ort_ausschnitt("a.c", &d, 7, &mut t, &mut gezeigt, &mut aufrufe);
        let a: Vec<(u32, &str)> = t
            .ausschnitte
            .iter()
            .map(|x| (x.erste_zeile, x.text.as_str()))
            .collect();
        assert_eq!(
            a,
            [
                (2, "int f(int a) {"),
                (
                    4,
                    "b += 1;\nb += 2;\nb += g(b);\nb += 3;\nb += 4;\nreturn b;\n}"
                ),
            ]
        );
        assert_eq!(aufrufe, ["g"]);
        // Ort am Ende der Funktion: das Symbol endet in Zeile 10, Zeilen 7 bis 10 sind schon da
        ort_ausschnitt("a.c", &d, 9, &mut t, &mut gezeigt, &mut aufrufe);
        assert_eq!(t.ausschnitte.len(), 2);
        // Ort außerhalb jedes Symbols (Zeile 1): Zeilen 1 bis 4, Zeile 4 ist schon gezeigt
        ort_ausschnitt("a.c", &d, 1, &mut t, &mut gezeigt, &mut aufrufe);
        assert_eq!(t.ausschnitte.len(), 3);
        assert_eq!(t.ausschnitte[2].erste_zeile, 1);
        assert_eq!(t.ausschnitte[2].text, "int x;\nint f(int a) {\nint b = a;");
        let mut leer = Teile::default();
        let mut g2 = HashSet::new();
        ort_ausschnitt("a.c", &d, 1, &mut leer, &mut g2, &mut aufrufe);
        assert_eq!(leer.ausschnitte[0].erste_zeile, 1);
        assert_eq!(leer.ausschnitte[0].text.lines().count(), 4);
        // Außerhalb der Datei: nichts
        for z in [0, 12, 99] {
            ort_ausschnitt("a.c", &d, z, &mut leer, &mut g2, &mut aufrufe);
        }
        assert_eq!(leer.ausschnitte.len(), 1);
    }

    #[test]
    fn diagnose_orte_einmal_und_begrenzt() {
        let mut zeilen = vec![
            "FAIL: recipe 'lib' did not build".to_owned(),
            "src/a.c:3:1: error: x".to_owned(),
            "src/a.c:3:7: error: y".to_owned(),
            "| test output without a location".to_owned(),
        ];
        for i in 0..20 {
            zeilen.push(format!("src/b.c:{}:1: warning: w", i + 1));
        }
        let o = diagnose_orte(&zeilen);
        assert_eq!(o.len(), MAX_ORTE);
        assert_eq!(o[0], ("src/a.c".to_owned(), 3));
        assert_eq!(o[1], ("src/b.c".to_owned(), 1));
        assert!(diagnose_orte(&[]).is_empty());
    }

    fn registry() -> Registry {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../crates/proxy-knowledge/tests/daten/sort_v3.json");
        Registry::aus_json(&std::fs::read_to_string(p).expect("registry")).expect("registry")
    }

    /// Gesperrte zuerst (TD-05, TD-06 mit Schwere `high`), sonst Reihenfolge der Aufrufe; jede
    /// Funktion einmal; unbekannte Namen entfallen; höchstens [`MAX_VERTRAEGE`].
    #[test]
    fn vertraege_gesperrte_zuerst() {
        let r = registry();
        let aufrufe: Vec<String> = [
            "Sort_Merge",
            "printf",
            "QuickSort",
            "Sort_Merge",
            "Clib_StatusName",
            "CountingSort",
            "sort::Sort_Quick",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let v = vertraege(&r, &aufrufe);
        let namen: Vec<&str> = v.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(
            namen,
            [
                "QuickSort",
                "CountingSort",
                "Sort_Merge",
                "Clib_StatusName",
                "sort::Sort_Quick"
            ]
        );
        assert!(v[0].text.contains("DO NOT USE: known issue TD-05"));
        assert!(v[1].text.contains("DO NOT USE"));
        assert!(!v[2].text.contains("DO NOT USE"));
        assert!(vertraege(&r, &["printf".to_owned()]).is_empty());
        // Grenze: eine Registry mit mehr Funktionen als [`MAX_VERTRAEGE`]
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../crates/proxy-knowledge/tests/daten/clib_core_db1a0e0.json");
        let gross =
            Registry::aus_json(&std::fs::read_to_string(p).expect("registry")).expect("registry");
        let alle: Vec<String> = gross.functions.iter().map(|f| f.name.clone()).collect();
        assert!(alle.len() > MAX_VERTRAEGE);
        let v = vertraege(&gross, &alle);
        assert_eq!(v.len(), MAX_VERTRAEGE);
        assert_eq!(v[0].name, alle[0], "ohne Sperre: Reihenfolge der Aufrufe");
    }
}
