//! AP 4.L, L-1: Messpunkte der Spur in der Goose-Anbindung (`--spur`, `--spur-inhalte`).
//!
//! **Nur beobachtend.** Ohne `--spur` tut keine Funktion hier etwas. Mit Spur läuft derselbe Weg:
//! [`messen`] und [`messen_sync`] geben genau das Ergebnis der gemessenen Funktion zurück, die
//! Operationen reicht [`Gemessen`] unverändert durch, und kein Fehler der Aufnahme erreicht die
//! Aufgabe.
//!
//! **Zuordnung.** Der [`Ort`] sagt, zu welchem Abschnitt das gehört, was gerade läuft. Er hängt an
//! der laufenden Aufgabe von tokio ([`ORT`]): Goose arbeitet einen Zug in der Aufgabe ab, die seinen
//! Strom liest, also stimmt die Zuordnung auch bei parallelen Zügen. Die eingebauten Erweiterungen
//! laufen in eigenen Aufgaben; sie finden den Ort über die Sitzung des Aufrufs ([`Orte`]).
//!
//! **Meldungen von Goose** kommen ohne Patch: vier Meldungen über `tracing` ([`Meldungen`], nur
//! benannte Stellen und benannte Felder) und die fertige Anfrage über `request_log`
//! ([`Anfragen`]). Beide werden einmal je Prozess und nur mit `--spur` eingerichtet.

use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use goose::agents::state_machine::{Emitter, GooseEffect, Operation, OperationResult};
use goose::conversation::message::{Message, MessageContent, ToolRequest};
use goose::conversation::Conversation;
use goose::session::Session;
use oi_kit_providers::conversation::token_usage::ProviderUsage;
use oi_kit_providers::errors::ProviderError;
use oi_kit_providers::request_log::{install_logger, RequestLogHandle, RequestLogger};
use proxy_diagnostics::eintrag::{sha256_hex, Verweis};
use proxy_diagnostics::inhalte::Geheimnisse;
use proxy_diagnostics::schreiber::GRENZE_BYTES;
use proxy_diagnostics::{Abschnitt, Einrichtung, Schritt, Spur, Status};
use proxy_models::Wahl;
use proxy_policy::fs::FsCheck;
use proxy_tasks::TaskManager;
use serde_json::Value;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::Interest;
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::Layer;

use crate::Bridge;

/// Eigene Operationen ohne Wirkung unter dieser Dauer werden je Zug nur gezählt.
const LEER_BIS: Duration = Duration::from_millis(1);

tokio::task_local! {
    /// Wo die laufende Aufgabe gerade arbeitet; nur mit Spur gesetzt.
    static ORT: Ort;
}

/// Abschnitt, zu dem Einträge gehören.
#[derive(Clone)]
pub(crate) struct Ort {
    spur: Spur,
    /// Hauptaufgabe oder Task des Zuges.
    task: Arc<str>,
    eltern: Option<u64>,
    zug: Option<Arc<Zug>>,
    /// Was der laufende Abschnitt bei seinem Ende noch angibt.
    zusatz: Arc<Mutex<Zusatz>>,
}

#[derive(Default)]
struct Zusatz {
    schritt: Schritt,
    status: Option<Status>,
}

/// Ein laufender Zug.
struct Zug {
    nr: Option<u64>,
    sitzung: String,
    stand: Mutex<Zugstand>,
}

#[derive(Default)]
struct Zugstand {
    /// Text der Zugnachricht (nur im Speicher), um sie in der Anfrage wiederzufinden.
    zugnachricht: Option<String>,
    /// Offene Werkzeugaufrufe: Aufruf-ID und Nummer des Eintrags.
    werkzeuge: HashMap<String, u64>,
    /// Zweck des laufenden Modellaufrufs laut Goose.
    zweck: Option<String>,
    /// Vorige Anfrage an das Arbeitsmodell.
    anfrage: Option<Anfragestand>,
    version: u64,
    leer_anzahl: u64,
    leer: Duration,
    abgebrochen: bool,
}

fn sperren<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Ort {
    fn fuellen(&self, s: Schritt) -> Schritt {
        let s = s.eltern(self.eltern).task(&self.task);
        match &self.zug {
            Some(z) => s.zweig(z.nr).sitzung(&z.sitzung),
            None => s,
        }
    }

    fn darunter(&self, nr: Option<u64>) -> Ort {
        Ort {
            eltern: nr,
            zusatz: Arc::default(),
            ..self.clone()
        }
    }

    fn beginnen(&self, s: Schritt) -> (Abschnitt, Ort) {
        let a = self.spur.beginn(self.fuellen(s));
        let ort = self.darunter(a.nr());
        (a, ort)
    }

    /// Beendet `a` mit dem, was der Abschnitt angegeben hat, sonst mit `status`.
    fn beenden(&self, a: Abschnitt, status: Status) {
        let z = std::mem::take(&mut *sperren(&self.zusatz));
        a.ende(z.status.unwrap_or(status), z.schritt);
    }

    fn abgebrochen(&self) -> bool {
        self.zug
            .as_ref()
            .is_some_and(|z| sperren(&z.stand).abgebrochen)
    }
}

fn hier() -> Option<Ort> {
    ORT.try_with(Clone::clone).ok()
}

fn status_von<T, E>(r: &Result<T, E>) -> Status {
    if r.is_ok() {
        Status::Ok
    } else {
        Status::Fehler
    }
}

/// Führt `f` als Abschnitt `schritt` aus; das Ergebnis bleibt, wie es ist. `f` liegt auf dem Heap,
/// damit die Züge mit den Messpunkten nicht mehr Stack brauchen als ohne.
pub(crate) fn messen<'a, T: Send + 'a, E: Send + 'a>(
    schritt: Schritt,
    f: impl Future<Output = Result<T, E>> + Send + 'a,
) -> Pin<Box<dyn Future<Output = Result<T, E>> + Send + 'a>> {
    let f = Box::pin(f);
    let Some(ort) = hier() else { return f };
    Box::pin(async move {
        let (a, ort) = ort.beginnen(schritt);
        let r = ORT.scope(ort.clone(), f).await;
        ort.beenden(a, status_von(&r));
        r
    })
}

/// Wie [`messen`] für eine Funktion ohne Warten.
pub(crate) fn messen_sync<T, E>(
    schritt: Schritt,
    f: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    let Some(ort) = hier() else { return f() };
    let (a, ort) = ort.beginnen(schritt);
    let r = ORT.sync_scope(ort.clone(), f);
    ort.beenden(a, status_von(&r));
    r
}

/// Ein einzelnes Ereignis am laufenden Ort; `s` wird nur mit Spur gebildet.
pub(crate) fn punkt(status: Status, s: impl FnOnce(&Spur) -> Schritt) {
    if let Some(o) = hier() {
        o.spur.punkt(o.fuellen(s(&o.spur)), status);
    }
}

/// Wie [`punkt`], mit der Dauer seit `beginn`.
pub(crate) fn seit(beginn: Instant, status: Status, s: impl FnOnce(&Spur) -> Schritt) {
    if let Some(o) = hier() {
        o.spur.fertig(o.fuellen(s(&o.spur)), status, beginn);
    }
}

/// Gibt dem laufenden Abschnitt Werte oder Daten für sein Ende mit.
pub(crate) fn merken(f: impl FnOnce(&Spur, Schritt) -> Schritt) {
    if let Some(o) = hier() {
        let mut z = sperren(&o.zusatz);
        let s = std::mem::take(&mut z.schritt);
        z.schritt = f(&o.spur, s);
    }
}

/// Status, mit dem der laufende Abschnitt endet.
pub(crate) fn status_merken(status: Status) {
    if let Some(o) = hier() {
        sperren(&o.zusatz).status = Some(status);
    }
}

/// Der laufende Zug wurde abgebrochen (Frist oder Abbruch-Token).
pub(crate) fn abbruch_merken() {
    if let Some(z) = hier().and_then(|o| o.zug) {
        sperren(&z.stand).abgebrochen = true;
    }
}

// ---------------------------------------------------------------------------------------------
// Einrichten

/// Angaben für [`einrichten`].
pub struct Angaben<'a> {
    pub ordner: &'a Path,
    pub inhalte: bool,
    /// Arbeitsordner des Modells; dort liegt nie eine Spur.
    pub arbeitsordner: &'a Path,
    pub task_id: &'a str,
    pub befehl: &'static str,
    /// Zugangsdaten, die in keine Datei der Spur gelangen.
    pub geheim: Vec<String>,
}

/// Hauptaufgabe von `task_id`: die Wurzel über `parent_id`.
fn haupttask(tm: &TaskManager, task_id: &str) -> Result<String, String> {
    let mut id = task_id.to_owned();
    // Die Tiefe ist klein; die Grenze schützt nur vor einem Kreis in einem beschädigten Store
    for _ in 0..64 {
        match tm.get(&id).map_err(|e| e.to_string())?.parent_id {
            Some(p) => id = p,
            None => break,
        }
    }
    Ok(id)
}

/// Legt die Spur eines Befehls an und übernimmt ab jetzt die Meldungen von Goose. Scheitert das,
/// beginnt der Befehl nicht: Wer eine Spur verlangt, soll keinen Lauf ohne Spur bekommen.
pub fn einrichten(tm: &TaskManager, a: &Angaben<'_>) -> Result<(Spur, String), String> {
    let fehler = |e: std::io::Error| format!("--spur {}: {e}", a.ordner.display());
    let oben = match a.ordner.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let wirklich = if a.ordner.exists() {
        a.ordner.canonicalize()
    } else {
        oben.canonicalize()
    }
    .map_err(fehler)?;
    let arbeit = a
        .arbeitsordner
        .canonicalize()
        .map_err(|e| format!("working directory {}: {e}", a.arbeitsordner.display()))?;
    if wirklich.starts_with(&arbeit) {
        return Err(format!(
            "--spur {} must not be inside the working directory of the model",
            a.ordner.display()
        ));
    }
    let haupt = haupttask(tm, a.task_id)?;
    let erster = proxy_diagnostics::bestand::erster_hash(tm.store())?;
    let spur = Spur::anlegen(Einrichtung {
        ordner: a.ordner.to_owned(),
        trace: proxy_diagnostics::trace_id(&erster, &haupt),
        task: haupt.clone(),
        programm: env!("CARGO_PKG_NAME").to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        befehl: a.befehl.to_owned(),
        inhalte: a.inhalte,
        geheim: Geheimnisse::neu(a.geheim.iter().cloned()),
        grenze_bytes: GRENZE_BYTES,
    })?;
    meldungen_uebernehmen();
    Ok((spur, haupt))
}

/// Führt einen Befehl mit seiner Spur aus (Abschnitt `befehl`) und schließt sie danach. `beginn`:
/// Start des Befehls, die Zeit bis hier steht als `befehl.vorbereiten`.
pub fn befehl<T>(
    spur: Option<(Spur, String)>,
    beginn: Instant,
    f: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let Some((spur, haupt)) = spur else {
        return f();
    };
    let oben = Ort {
        spur: spur.clone(),
        task: haupt.as_str().into(),
        eltern: None,
        zug: None,
        zusatz: Arc::default(),
    };
    let r = ORT.sync_scope(oben, || {
        messen_sync(Schritt::neu("cli", "programm", "befehl"), || {
            seit(beginn, Status::Ok, |_| {
                Schritt::neu("cli", "programm", "befehl.vorbereiten")
            });
            f()
        })
    });
    spur.schliessen(status_von(&r));
    r
}

// ---------------------------------------------------------------------------------------------
// Zug

/// Orte der laufenden Züge einer Bridge nach Sitzung; für Werkzeuge, die in einer anderen Aufgabe
/// laufen. Je Bridge, weil Sitzungsnummern nur je Goose-Ordner eindeutig sind.
#[derive(Clone, Default)]
pub(crate) struct Orte(Arc<Mutex<HashMap<String, Ort>>>);

impl Orte {
    pub(crate) fn ort(&self, session_id: &str) -> Option<Ort> {
        sperren(&self.0).get(session_id).cloned()
    }
}

struct Anmeldung {
    orte: Orte,
    session_id: String,
}

impl Drop for Anmeldung {
    fn drop(&mut self) {
        sperren(&self.orte.0).remove(&self.session_id);
    }
}

/// Führt einen Zug als eigenen Ausführungszweig aus.
pub(crate) fn zug<'a, F: FsCheck + Send + Sync + 'static, T: Send + 'a>(
    bridge: &'a Bridge<F>,
    task_id: &'a str,
    session_id: &'a str,
    schritt: Schritt,
    f: impl Future<Output = Result<T, String>> + Send + 'a,
) -> Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>> {
    let f = Box::pin(f);
    let Some(oben) = hier() else { return f };
    let orte = bridge.innen.orte.clone();
    Box::pin(zug_messen(oben, orte, task_id, session_id, schritt, f))
}

async fn zug_messen<T>(
    oben: Ort,
    orte: Orte,
    task_id: &str,
    session_id: &str,
    schritt: Schritt,
    f: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    let oben = Ort {
        task: task_id.into(),
        ..oben
    };
    let a = oben.spur.beginn(oben.fuellen(schritt).sitzung(session_id));
    let zug = Arc::new(Zug {
        nr: a.nr(),
        sitzung: session_id.to_owned(),
        stand: Mutex::default(),
    });
    let ort = Ort {
        zug: Some(Arc::clone(&zug)),
        ..oben.darunter(a.nr())
    };
    sperren(&orte.0).insert(session_id.to_owned(), ort.clone());
    let _anmeldung = Anmeldung {
        orte,
        session_id: session_id.to_owned(),
    };
    let r = ORT.scope(ort.clone(), f).await;
    let (n, leer) = {
        let z = sperren(&zug.stand);
        (z.leer_anzahl, z.leer)
    };
    if n > 0 {
        let mut z = sperren(&ort.zusatz);
        let s = std::mem::take(&mut z.schritt);
        z.schritt = s.wert("leer_anzahl", n).wert(
            "leer_us",
            u64::try_from(leer.as_micros()).unwrap_or(u64::MAX),
        );
    }
    ort.beenden(a, status_von(&r));
    r
}

/// Eingang eines Auftrags und die Nachricht, die daraus für das Modell entstand.
pub(crate) fn auftrag(modul: &'static str, auftrag: &str, nachricht: &str) {
    punkt(Status::Ok, |s| {
        Schritt::neu(modul, "nachricht", "eingang.auftrag")
            .ein(s.verweis("auftrag", None, auftrag))
            .aus(s.verweis("zugnachricht", None, nachricht))
    });
}

/// Die Nachricht, mit der der Zug an Goose geht (Sender der Übergabe).
pub(crate) fn zugnachricht(id: &str, text: &str) {
    let Some(o) = hier() else { return };
    let v = o.spur.verweis("zugnachricht", Some(id), text);
    if let Some(z) = &o.zug {
        sperren(&z.stand).zugnachricht = Some(text.to_owned());
    }
    o.spur.punkt(
        o.fuellen(Schritt::neu("zug", "goose_zug", "uebergabe.goose").aus(v)),
        Status::Ok,
    );
}

/// Eine Nachricht aus dem Strom von Goose: Werkzeugaufrufe, Antworten der Werkzeuge und Notizen.
/// Textteile des Modells stehen schon beim Modellaufruf.
pub(crate) fn nachricht_von_goose(m: &Message) {
    let Some(o) = hier() else { return };
    for c in &m.content {
        let (s, status) = match c {
            MessageContent::ToolResponse(r) => {
                let anfang = Instant::now();
                let (text, status) = match &r.tool_result {
                    Ok(e) => (
                        serde_json::to_string(&e.content).unwrap_or_default(),
                        if e.is_error == Some(true) {
                            Status::Fehler
                        } else {
                            Status::Ok
                        },
                    ),
                    Err(e) => (e.to_string(), Status::Fehler),
                };
                o.spur.eigenzeit(anfang.elapsed());
                (
                    Schritt::neu("goose", "reply", "goose.werkzeugantwort")
                        .aufruf(&r.id)
                        .ein(o.spur.verweis("werkzeugantwort", Some(&r.id), &text)),
                    status,
                )
            }
            MessageContent::SystemNotification(n) => (
                Schritt::neu("goose", "reply", "goose.notiz")
                    .ein(o.spur.verweis("notiz", None, &n.msg)),
                Status::Ok,
            ),
            _ => continue,
        };
        o.spur.punkt(o.fuellen(s), status);
    }
}

// ---------------------------------------------------------------------------------------------
// Eigene Operationen, Richtlinie und Werkzeuge

/// Eine Operation des Proxy mit gemessener Dauer; alles andere reicht sie durch.
struct Gemessen(Arc<dyn Operation<Session, GooseEffect>>);

/// Umhüllt `op`, wenn gerade eine Spur läuft.
pub(crate) fn operation(
    op: Arc<dyn Operation<Session, GooseEffect>>,
) -> Arc<dyn Operation<Session, GooseEffect>> {
    if hier().is_some() {
        Arc::new(Gemessen(op))
    } else {
        op
    }
}

#[async_trait]
impl Operation<Session, GooseEffect> for Gemessen {
    fn name(&self) -> &'static str {
        self.0.name()
    }

    fn set_message_meta(&self, message: &mut Message, key: &str, value: Value) {
        self.0.set_message_meta(message, key, value);
    }

    fn message_meta<'a>(&self, message: &'a Message, key: &str) -> Option<&'a Value> {
        self.0.message_meta(message, key)
    }

    async fn finalize_cancellation(
        &self,
        session: &Session,
        conversation: &Conversation,
        emit: &Emitter,
    ) -> Vec<GooseEffect> {
        self.0
            .finalize_cancellation(session, conversation, emit)
            .await
    }

    async fn commands(
        &self,
        session: &Session,
    ) -> anyhow::Result<Vec<goose::agents::state_machine::Command<'_, Session, GooseEffect>>> {
        self.0.commands(session).await
    }

    async fn inference_tools(&self, session: &Session) -> anyhow::Result<Vec<rmcp::model::Tool>> {
        self.0.inference_tools(session).await
    }

    async fn prompt_parts(
        &self,
        session: &Session,
        conversation: &Conversation,
    ) -> anyhow::Result<Vec<(String, String)>> {
        self.0.prompt_parts(session, conversation).await
    }

    async fn moim_parts(
        &self,
        session: &Session,
        conversation: &Conversation,
    ) -> anyhow::Result<Vec<String>> {
        self.0.moim_parts(session, conversation).await
    }

    async fn run(
        &self,
        session: &Session,
        conversation: &Conversation,
        emit: &Emitter,
    ) -> anyhow::Result<OperationResult<GooseEffect>> {
        let Some(o) = hier() else {
            return self.0.run(session, conversation, emit).await;
        };
        // Ein Modellaufruf in der Operation (Zusammenfassung) hängt an ihr: Ihre Nummer steht vorher
        // fest, geschrieben wird sie danach und nur, wenn sie wirkte oder dauerte
        let Some(nr) = o.spur.nummer() else {
            return self.0.run(session, conversation, emit).await;
        };
        let beginn = Instant::now();
        let r = ORT
            .scope(
                o.darunter(Some(nr)),
                self.0.run(session, conversation, emit),
            )
            .await;
        let leer = matches!(r, Ok(OperationResult::NotApplicable));
        let dauer = beginn.elapsed();
        if leer && dauer < LEER_BIS {
            if let Some(z) = &o.zug {
                let mut s = sperren(&z.stand);
                s.leer_anzahl += 1;
                s.leer += dauer;
            }
            return r;
        }
        let s = Schritt::neu(self.0.name(), "run", "operation")
            .wert("operation", self.0.name())
            .wert("wirkung", if leer { "keine" } else { "angewendet" });
        o.spur.fertig_als(nr, o.fuellen(s), status_von(&r), beginn);
        r
    }
}

/// Entscheidung der Richtlinie über einen Werkzeugaufruf (Dauer und Ausgang; Gründe stehen im
/// Event Store).
pub(crate) fn entscheidung(beginn: Instant, anfrage: &ToolRequest, erlaubt: bool) {
    let status = if erlaubt {
        Status::Ok
    } else {
        Status::Abgelehnt
    };
    seit(beginn, status, |_| {
        let name = anfrage.tool_call.as_ref().map_or("-", |c| c.name.as_ref());
        Schritt::neu("inspector", "inspect", "richtlinie.entscheidung")
            .aufruf(&anfrage.id)
            .wert("werkzeug", name)
            .wert("wirkung", if erlaubt { "erlaubt" } else { "abgelehnt" })
    });
}

/// Führt ein Werkzeug des Proxy aus. `ort`: Ort des Zuges ([`Orte::ort`]); `fehler`: ob die Antwort
/// einen Fehler meldet.
pub(crate) fn werkzeug<T>(
    ort: Option<Ort>,
    aufruf: &str,
    schritt: Schritt,
    f: impl FnOnce() -> T,
    fehler: impl FnOnce(&T) -> bool,
) -> T {
    let Some(ort) = ort else { return f() };
    let offen = ort
        .zug
        .as_ref()
        .and_then(|z| sperren(&z.stand).werkzeuge.get(aufruf).copied());
    let ort = match offen {
        Some(nr) => ort.darunter(Some(nr)),
        None => ort,
    };
    let (a, ort) = ort.beginnen(schritt.aufruf(aufruf));
    let r = ORT.sync_scope(ort.clone(), f);
    let status = if fehler(&r) {
        Status::Fehler
    } else {
        Status::Ok
    };
    ort.beenden(a, status);
    r
}

// ---------------------------------------------------------------------------------------------
// Modellaufruf

/// Messung eines Modellaufrufs von der Anfrage an die Warteschlange bis zum Ende des Stroms.
pub(crate) struct Modellmessung(Option<Mutex<Laufend>>);

struct Laufend {
    abschnitt: Option<Abschnitt>,
    ort: Ort,
    beginn: Instant,
    slot: Option<Duration>,
    offen: Option<Duration>,
    erstes: Option<Duration>,
    teile: u64,
    text: String,
    denken: String,
    aufrufe: Vec<Verweis>,
    nutzung: Option<ProviderUsage>,
    fehlerart: Option<&'static str>,
}

fn mikros(d: Duration) -> u64 {
    u64::try_from(d.as_micros()).unwrap_or(u64::MAX)
}

impl Modellmessung {
    /// `nachrichten`: das Gespräch, wie Goose es dem Modell übergibt.
    pub(crate) fn beginnen(wahl: &Wahl, task_id: &str, nachrichten: &[Message]) -> Self {
        let Some(o) = hier() else {
            return Modellmessung(None);
        };
        // Ohne Meldung von Goose fragt der Proxy selbst (Stufe wählen, Zusammenfassung)
        let zweck = o
            .zug
            .as_ref()
            .and_then(|z| sperren(&z.stand).zweck.clone())
            .map_or_else(
                || "proxy".to_owned(),
                // Verdichtung im laufenden Gespräch: Goose nennt keinen Zweck, die Aufforderung
                // ist aber gekennzeichnet (`oi-kit-agent/src/compaction`)
                |z| match nachrichten.last() {
                    Some(m) if m.metadata.operation_note("compaction", "request").is_some() => {
                        ZWECK_VERDICHTUNG.to_owned()
                    }
                    _ => z,
                },
            );
        let (abschnitt, ort) = o.beginnen(
            Schritt::neu("modell", "ProfilProvider::stream", "modell.aufruf")
                .wert("stufe", wahl.stufe.als_str())
                .wert("profil", wahl.profil.as_str())
                .wert("server", wahl.server.as_str())
                .wert("zweck", zweck.as_str()),
        );
        let ort = Ort {
            task: task_id.into(),
            ..ort
        };
        Modellmessung(Some(Mutex::new(Laufend {
            abschnitt: Some(abschnitt),
            ort,
            beginn: Instant::now(),
            slot: None,
            offen: None,
            erstes: None,
            teile: 0,
            text: String::new(),
            denken: String::new(),
            aufrufe: Vec::new(),
            nutzung: None,
            fehlerart: None,
        })))
    }

    fn mit(&self, f: impl FnOnce(&mut Laufend)) {
        if let Some(l) = &self.0 {
            f(&mut sperren(l));
        }
    }

    /// Ein Slot ist belegt.
    pub(crate) fn slot(&self) {
        self.mit(|l| l.slot = Some(l.beginn.elapsed()));
    }

    /// Führt die Anfrage an den Server unter diesem Abschnitt aus.
    pub(crate) async fn darunter<T>(&self, f: impl Future<Output = T>) -> T {
        let ort = self.0.as_ref().map(|l| sperren(l).ort.clone());
        match ort {
            Some(o) => ORT.scope(o, f).await,
            None => f.await,
        }
    }

    /// Der Server hat geantwortet, der Strom ist offen.
    pub(crate) fn offen(&self) {
        self.mit(|l| l.offen = Some(l.beginn.elapsed()));
    }

    pub(crate) fn beobachten(
        &self,
        item: &Result<(Option<Message>, Option<ProviderUsage>), ProviderError>,
    ) {
        self.mit(|l| {
            let anfang = Instant::now();
            match item {
                Ok((m, u)) => {
                    if let Some(m) = m {
                        if l.erstes.is_none() && !m.content.is_empty() {
                            l.erstes = Some(l.beginn.elapsed());
                        }
                        l.teile += 1;
                        for c in &m.content {
                            match c {
                                MessageContent::Text(t) => l.text.push_str(&t.text),
                                MessageContent::Thinking(t) => l.denken.push_str(&t.thinking),
                                MessageContent::ToolRequest(r) => {
                                    let text = match &r.tool_call {
                                        Ok(c) => serde_json::to_string(c).unwrap_or_default(),
                                        Err(e) => e.to_string(),
                                    };
                                    let v =
                                        l.ort.spur.verweis("werkzeugaufruf", Some(&r.id), &text);
                                    l.aufrufe.push(v);
                                }
                                _ => {}
                            }
                        }
                    }
                    if let Some(u) = u {
                        l.nutzung = Some(u.clone());
                    }
                }
                Err(e) => l.fehlerart = Some(e.telemetry_type()),
            }
            l.ort.spur.eigenzeit(anfang.elapsed());
        });
    }

    pub(crate) fn fehler(&self, art: &'static str) {
        self.mit(|l| l.fehlerart = Some(art));
    }

    /// Schreibt das Ende; `ergebnis` wie im Ereignis `goose.modell_aufruf`.
    pub(crate) fn ende(&self, ergebnis: &str) {
        self.mit(|l| {
            let Some(a) = l.abschnitt.take() else { return };
            let status = match ergebnis {
                "ok" => Status::Ok,
                "abgebrochen" => Status::Abgebrochen,
                _ => Status::Fehler,
            };
            let u = l.nutzung.as_ref();
            let mut s = Schritt::default()
                .wert_oder_nv("slot_us", l.slot.map(mikros))
                .wert_oder_nv("strom_offen_us", l.offen.map(mikros))
                .wert_oder_nv("erstes_zeichen_us", l.erstes.map(mikros))
                .wert_oder_nv("eingabe_tokens", u.and_then(|u| u.usage.input_tokens))
                .wert_oder_nv("ausgabe_tokens", u.and_then(|u| u.usage.output_tokens))
                .wert_oder_nv(
                    "cache_tokens",
                    u.and_then(|u| u.usage.cache_read_input_tokens),
                )
                .wert_oder_nv("antwort_id", u.and_then(|u| u.response_id.as_deref()))
                .wert_oder_nv(
                    "grund_ende",
                    u.and_then(|u| u.finish_reasons.as_ref())
                        .and_then(|g| g.first())
                        .map(String::as_str),
                )
                .wert("teile", l.teile)
                .wert("werkzeugaufrufe", l.aufrufe.len());
            if let Some(f) = l.fehlerart {
                s = s.wert("fehlerart", f);
            }
            if !l.text.is_empty() {
                s = s.aus(l.ort.spur.verweis("antwort", None, &l.text));
            }
            if !l.denken.is_empty() {
                s = s.aus(l.ort.spur.verweis("denktext", None, &l.denken));
            }
            for v in std::mem::take(&mut l.aufrufe) {
                s = s.aus(v);
            }
            a.ende(status, s);
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Fertige Anfrage an das Modell

/// Stand einer gesendeten Anfrage für den Vergleich mit der nächsten.
struct Anfragestand {
    system: String,
    werkzeuge: String,
    zeichen: u64,
    /// Hash, Rolle und Zeichen je Nachricht.
    nachrichten: Vec<(String, String, u64)>,
}

struct Anfragen;

struct Anfragegriff {
    ort: Option<Ort>,
}

impl RequestLogger for Anfragen {
    fn start(&self) -> Result<Box<dyn RequestLogHandle>, Box<dyn std::error::Error + Send + Sync>> {
        Ok(Box::new(Anfragegriff { ort: hier() }))
    }
}

impl RequestLogHandle for Anfragegriff {
    /// Der erste Aufruf bringt die Anfrage, wie sie gesendet wird; die folgenden (Antwort des
    /// Servers) braucht die Spur nicht. Nie ein Fehler: Er würde die Anfrage abbrechen.
    fn write(&mut self, s: &str) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        if let Some(o) = self.ort.take() {
            anfrage(&o, s);
        }
        Ok(())
    }
}

/// Sichtbarer Text einer Nachricht der Anfrage (`content` als Text oder als Liste von Teilen).
fn text_von(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(teile) => teile
            .iter()
            .filter_map(|t| t["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Hält fest, woraus die Anfrage besteht und was sich seit der vorigen geändert hat.
fn anfrage(o: &Ort, s: &str) {
    let anfang = Instant::now();
    let Ok(v) = serde_json::from_str::<Value>(s) else {
        return;
    };
    let leer = Vec::new();
    let alle = v["input"]["messages"].as_array().unwrap_or(&leer);
    let werkzeuge = v["input"]["tools"].as_array().unwrap_or(&leer);
    let mut system = String::new();
    let mut zeichen = 0_u64;
    let mut nachrichten = Vec::new();
    let mut texte = Vec::new();
    for m in alle {
        let rolle = m["role"].as_str().unwrap_or("-");
        let t = m.to_string();
        let z = t.chars().count() as u64;
        zeichen += z;
        if rolle == "system" || rolle == "developer" {
            system.push_str(&t);
        } else {
            nachrichten.push((sha256_hex(t.as_bytes()), rolle.to_owned(), z));
            texte.push(t);
        }
    }
    let werkzeugtext = v["input"]["tools"].to_string();
    zeichen += werkzeugtext.chars().count() as u64;
    let neu = Anfragestand {
        system: sha256_hex(system.as_bytes()),
        werkzeuge: sha256_hex(werkzeugtext.as_bytes()),
        zeichen,
        nachrichten,
    };
    let (vorher, version, enthalten) = match &o.zug {
        None => (None, 1, None),
        Some(z) => {
            let mut stand = sperren(&z.stand);
            let enthalten = stand.zugnachricht.as_ref().map(|n| {
                alle.iter()
                    .filter(|m| m["role"] == "user")
                    .any(|m| text_von(&m["content"]).contains(n.as_str()))
            });
            // Nur Anfragen von Goose bilden eine Folge von Fassungen desselben Gesprächs
            if stand.zweck.as_deref() == Some(ZWECK_ARBEIT) {
                stand.version += 1;
                (stand.anfrage.take(), stand.version, enthalten)
            } else {
                (None, 1, None)
            }
        }
    };
    let mut schritt = Schritt::neu("modell", "request_log", "kontext.anfrage")
        .wert("version", version)
        .wert("nachrichten", alle.len())
        .wert("werkzeuge", werkzeuge.len())
        .wert("zeichen", neu.zeichen);
    if let Some(e) = enthalten {
        schritt = schritt.wert("zugnachricht_enthalten", e);
    }
    if vorher.as_ref().is_none_or(|a| a.system != neu.system) {
        schritt = schritt.ein(o.spur.verweis("systemprompt", None, &system));
    }
    if vorher.as_ref().is_none_or(|a| a.werkzeuge != neu.werkzeuge) {
        schritt = schritt.ein(o.spur.verweis("werkzeugliste", None, &werkzeugtext));
    }
    // Vergleich nach Hash und Häufigkeit
    let mut alt: HashMap<&str, u64> = HashMap::new();
    for (h, _, _) in vorher.iter().flat_map(|a| &a.nachrichten) {
        *alt.entry(h.as_str()).or_default() += 1;
    }
    let mut gleich = 0_u64;
    for ((h, rolle, _), text) in neu.nachrichten.iter().zip(&texte) {
        match alt.get_mut(h.as_str()) {
            Some(n) if *n > 0 => {
                *n -= 1;
                gleich += 1;
            }
            _ => schritt = schritt.ein(o.spur.verweis(&format!("neu:{rolle}"), None, text)),
        }
    }
    if let Some(a) = &vorher {
        let mut entfernt = 0_u64;
        for (h, rolle, z) in &a.nachrichten {
            if let Some(n) = alt.get_mut(h.as_str()).filter(|n| **n > 0) {
                *n -= 1;
                entfernt += 1;
                schritt = schritt.aus(Verweis {
                    art: format!("entfernt:{rolle}"),
                    id: None,
                    sha256: h.clone(),
                    zeichen: *z,
                    abgelegt: None,
                });
            }
        }
        let anfang_gleich = a
            .nachrichten
            .iter()
            .zip(&neu.nachrichten)
            .take_while(|(x, y)| x.0 == y.0)
            .count();
        let i = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        schritt = schritt
            .wert("zeichen_vorher", a.zeichen)
            .wert("zeichen_aenderung", i(neu.zeichen) - i(a.zeichen))
            .wert("unveraendert", gleich)
            .wert("neu", neu.nachrichten.len() as u64 - gleich)
            .wert("entfernt", entfernt)
            .wert("anfang_gleich", anfang_gleich)
            .wert("systemprompt_geaendert", a.system != neu.system)
            .wert("werkzeuge_geaendert", a.werkzeuge != neu.werkzeuge);
    }
    if let Some(z) = &o.zug {
        let mut stand = sperren(&z.stand);
        if stand.zweck.as_deref() == Some(ZWECK_ARBEIT) {
            stand.anfrage = Some(neu);
        }
    }
    o.spur.eigenzeit(anfang.elapsed());
    o.spur.punkt(o.fuellen(schritt), Status::Ok);
}

// ---------------------------------------------------------------------------------------------
// Meldungen von Goose

/// Zweck eines Modellaufrufs, den Goose nicht eigens nennt.
const ZWECK_ARBEIT: &str = "arbeit";

/// Zusammenfassung des Gesprächs, wie Goose sie bei einer eigenen Anfrage nennt.
const ZWECK_VERDICHTUNG: &str = "compaction";

/// Die vier Meldungen von Goose, die die Spur übernimmt. Alle anderen bleiben ausgeschaltet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meldung {
    /// `applied step` (`oi-kit-agent/src/machine.rs`).
    Operation,
    /// `execute_tool` (`ops_toolcalling.rs`).
    Werkzeug,
    /// `chat` (`oi-kit-agent/src/inference.rs`).
    Chat,
    /// `Request failed, retrying` (`oi-kit-provider-types/src/retry.rs`).
    Wiederholung,
}

fn meldung(m: &Metadata<'_>) -> Option<Meldung> {
    match (m.is_span(), m.target(), m.name()) {
        (true, "goose::state_machine", "execute_tool") => Some(Meldung::Werkzeug),
        (true, "goose::state_machine", "chat") => Some(Meldung::Chat),
        (false, "oi_kit_agent::machine", _) if m.fields().field("step").is_some() => {
            Some(Meldung::Operation)
        }
        (false, "oi_kit_provider_types::retry", _) if *m.level() == Level::WARN => {
            Some(Meldung::Wiederholung)
        }
        _ => None,
    }
}

/// Liest nur die benannten Felder; alles andere wird nicht einmal zu Text.
#[derive(Default)]
struct Felder {
    step: Option<String>,
    werkzeug: Option<String>,
    aufruf: Option<String>,
    zweck: Option<String>,
    fehlerart: Option<String>,
    /// Nummer und Höchstzahl der Versuche aus der Meldung der Wiederholung.
    versuch: Option<(u64, u64)>,
}

impl Felder {
    fn text(&mut self, name: &str, wert: impl FnOnce() -> String) {
        match name {
            "step" => self.step = Some(wert()),
            "gen_ai.tool.name" => self.werkzeug = Some(wert()),
            "gen_ai.tool.call.id" => self.aufruf = Some(wert()),
            "goose.chat.purpose" => self.zweck = Some(wert()),
            "error.type" => self.fehlerart = Some(wert()),
            "message" => self.versuch = versuch_aus(&wert()),
            _ => {}
        }
    }
}

impl Visit for Felder {
    fn record_str(&mut self, f: &Field, wert: &str) {
        self.text(f.name(), || wert.to_owned());
    }

    fn record_debug(&mut self, f: &Field, wert: &dyn std::fmt::Debug) {
        self.text(f.name(), || format!("{wert:?}"));
    }
}

/// `Request failed, retrying (1/3): …` ergibt (1, 3); der Text dahinter (Antwort des Servers) wird
/// verworfen.
fn versuch_aus(text: &str) -> Option<(u64, u64)> {
    let (_, rest) = text.split_once("retrying (")?;
    let (zahlen, _) = rest.split_once(')')?;
    let (a, b) = zahlen.split_once('/')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// Ein offener Werkzeugaufruf an seinem Span.
struct Werkzeugspan {
    abschnitt: Abschnitt,
    ort: Ort,
    aufruf: String,
    fehlerart: Option<String>,
}

/// Merkt am Span `chat`, dass er den Zweck gesetzt hat.
struct Chatspan(Arc<Zug>);

struct Meldungen;

impl<S> Layer<S> for Meldungen
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn register_callsite(&self, m: &'static Metadata<'static>) -> Interest {
        if meldung(m).is_some() {
            Interest::always()
        } else {
            Interest::never()
        }
    }

    fn enabled(&self, m: &Metadata<'_>, _: Context<'_, S>) -> bool {
        meldung(m).is_some()
    }

    fn max_level_hint(&self) -> Option<tracing::level_filters::LevelFilter> {
        Some(tracing::level_filters::LevelFilter::DEBUG)
    }

    fn on_new_span(&self, a: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let Some(o) = hier() else { return };
        let Some(span) = ctx.span(id) else { return };
        let mut f = Felder::default();
        a.record(&mut f);
        match meldung(a.metadata()) {
            Some(Meldung::Werkzeug) => {
                let aufruf = f.aufruf.unwrap_or_default();
                let name = f.werkzeug.unwrap_or_default();
                let mut s = Schritt::neu("goose", "execute_tool", "werkzeug.aufruf")
                    .aufruf(&aufruf)
                    .wert("werkzeug", name.as_str());
                if let Some((erweiterung, _)) = name.split_once("__") {
                    s = s.wert("erweiterung", erweiterung);
                }
                let (abschnitt, ort) = o.beginnen(s);
                if let (Some(z), Some(nr)) = (&o.zug, abschnitt.nr()) {
                    sperren(&z.stand).werkzeuge.insert(aufruf.clone(), nr);
                }
                span.extensions_mut().insert(Werkzeugspan {
                    abschnitt,
                    ort,
                    aufruf,
                    fehlerart: None,
                });
            }
            Some(Meldung::Chat) => {
                if let Some(z) = o.zug {
                    sperren(&z.stand).zweck =
                        Some(f.zweck.unwrap_or_else(|| ZWECK_ARBEIT.to_owned()));
                    span.extensions_mut().insert(Chatspan(z));
                }
            }
            _ => {}
        }
    }

    fn on_record(&self, id: &Id, werte: &Record<'_>, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else { return };
        let mut erweiterungen = span.extensions_mut();
        if let Some(w) = erweiterungen.get_mut::<Werkzeugspan>() {
            let mut f = Felder::default();
            werte.record(&mut f);
            if f.fehlerart.is_some() {
                w.fehlerart = f.fehlerart;
            }
        }
    }

    fn on_event(&self, e: &Event<'_>, _: Context<'_, S>) {
        let Some(m) = meldung(e.metadata()) else {
            return;
        };
        if hier().is_none() {
            return;
        }
        let mut f = Felder::default();
        e.record(&mut f);
        match m {
            Meldung::Operation => punkt(Status::Ok, |_| {
                Schritt::neu("goose", "step", "goose.operation")
                    .wert("operation", f.step.as_deref().unwrap_or("-"))
            }),
            Meldung::Wiederholung => punkt(Status::Fehler, |_| {
                let v = f.versuch;
                Schritt::neu("modell", "retry_operation", "modell.wiederholung")
                    .wert_oder_nv("versuch", v.map(|v| v.0))
                    .wert_oder_nv("versuche_max", v.map(|v| v.1))
            }),
            _ => {}
        }
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(&id) else { return };
        let mut erweiterungen = span.extensions_mut();
        if let Some(Chatspan(z)) = erweiterungen.remove::<Chatspan>() {
            sperren(&z.stand).zweck = None;
        }
        if let Some(w) = erweiterungen.remove::<Werkzeugspan>() {
            if let Some(z) = &w.ort.zug {
                sperren(&z.stand).werkzeuge.remove(&w.aufruf);
            }
            let status = match (&w.fehlerart, w.ort.abgebrochen()) {
                (Some(_), _) => Status::Fehler,
                (None, true) => Status::Abgebrochen,
                (None, false) => Status::Ok,
            };
            if let Some(f) = &w.fehlerart {
                let mut z = sperren(&w.ort.zusatz);
                let s = std::mem::take(&mut z.schritt);
                z.schritt = s.wert("fehlerart", f.as_str());
            }
            w.ort.beenden(w.abschnitt, status);
        }
    }
}

/// Richtet die Übernahme einmal je Prozess ein. Hat schon jemand anderes einen Empfänger
/// eingerichtet (nur in fremden Programmen möglich), fehlen diese Meldungen; alles andere bleibt.
fn meldungen_uebernehmen() {
    static EINMAL: OnceLock<()> = OnceLock::new();
    EINMAL.get_or_init(|| {
        let _ =
            tracing::subscriber::set_global_default(tracing_subscriber::registry().with(Meldungen));
        let _ = install_logger(Anfragen);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versuche_ohne_text_des_servers() {
        assert_eq!(
            versuch_aus("Request failed, retrying (1/3): ServerError(\"geheim (9/9)\")"),
            Some((1, 3))
        );
        assert_eq!(versuch_aus("Request failed"), None);
        assert_eq!(versuch_aus("retrying (x/3)"), None);
    }

    #[test]
    fn text_einer_nachricht() {
        use serde_json::json;
        assert_eq!(text_von(&json!("a")), "a");
        assert_eq!(
            text_von(&json!([{"type":"text","text":"a"},{"type":"image_url"},{"text":"b"}])),
            "a\nb"
        );
        assert_eq!(text_von(&json!(null)), "");
    }

    #[tokio::test]
    async fn ohne_spur_geschieht_nichts() {
        assert!(hier().is_none());
        let r: Result<i32, String> = messen(Schritt::neu("m", "f", "s"), async {
            Ok(messen_sync(Schritt::neu("m", "f", "s"), || Ok::<_, String>(7))? + 1)
        })
        .await;
        assert_eq!(r, Ok(8));
        punkt(Status::Ok, |_| unreachable!("ohne Spur nicht gebildet"));
        merken(|_, _| unreachable!("ohne Spur nicht gebildet"));
        let m = Modellmessung(None);
        m.slot();
        m.ende("ok");
        assert_eq!(m.darunter(async { 3 }).await, 3);
    }
}
