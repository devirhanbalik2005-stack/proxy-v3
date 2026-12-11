//! AP 4.E-a, V-4 (D-E1, ADR-019): eingebaute Goose-Erweiterung `proxy_verify` mit dem Werkzeug
//! `build`.
//!
//! - **Im Prozess der Bridge:** Goose startet eingebaute Erweiterungen über
//!   `goose::builtin_extension` als MCP-Server an zwei Duplex-Strömen. Kein Prozess, kein Port,
//!   kein Patch. Der Aufruf `proxy_verify__build` geht wie jedes Werkzeug zuerst durch den
//!   Inspector ([`crate::abbildung`]: Aktion `mcp` plus `read` auf den Arbeitsordner).
//! - **Welche Sitzung ruft?** Goose gibt jedem Werkzeugaufruf die Sitzung im `_meta` mit
//!   (`agent-session-id`). Der Server sucht damit die [`Bridge`], die diese Sitzung kennt
//!   ([`Bridge::pruefung`] meldet sie an). Unbekannte oder mehrdeutige Sitzungen werden abgelehnt.
//! - **Ein Lauf:** Freigegebenen Prüfplan des Task lesen, Dateien des Rezepts aus dem
//!   Arbeitsordner einlesen (jede Datei als Aktion `read` gegen die Richtlinie, Entscheidung im
//!   Event Store; keine Links, keine Datei außerhalb, Grenzen von psb/2), abgeglichenen Broker
//!   holen ([`BrokerZugang`]) und [`proxy_sandbox::prueflauf::ausfuehren`]. Das Modell bekommt
//!   PASS mit dem Hinweis auf den Dateistand oder FAIL mit den Diagnosen
//!   ([`proxy_sandbox::diagnose::bericht`]).
//! - **Ohne Broker** (Linux, macOS, kein Broker eingerichtet: D-E4) meldet das Werkzeug „nicht
//!   verfügbar“ ([`KeinBroker`]); es wird nichts gezogen.
//!
//! Während eines Laufs hält die Bridge den Event Store gesperrt (eine Kette braucht ihn für jeden
//! Schritt); Aufrufe anderer Sitzungen warten so lange.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use goose::agents::ExtensionConfig;
use proxy_policy::fs::FsCheck;
use proxy_policy::{decision_payload, Action, Category, Effect};
use proxy_sandbox::diagnose;
use proxy_sandbox::harness::{BrokerInfo, SandboxDienst};
use proxy_sandbox::protokoll::{Programmname, MAX_DATEI_BYTES, MAX_KETTE_BYTES, MAX_KETTE_DATEIEN};
use proxy_sandbox::prueflauf::{self, Fristen, PruefErgebnis, Prueflauf};
use proxy_sandbox::pruefplan::{muster_passt, Rezept};
use proxy_tasks::{Principal, TaskManager};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    InitializeResult, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
    Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde_json::{json, Map, Value};

use crate::abbildung::Sitzung;
use crate::Bridge;

/// Name der Erweiterung in Goose.
pub const ERWEITERUNG: &str = "proxy_verify";
/// Name des Werkzeugs in der Erweiterung.
pub const WERKZEUG: &str = "build";
/// Name des Werkzeugs, wie Goose es dem Modell zeigt und an die Inspectors gibt.
pub const WERKZEUG_VOLL: &str = "proxy_verify__build";
/// Schlüssel der Sitzung im `_meta` eines Werkzeugaufrufs (Goose `9cb35ed`, `SESSION_ID_HEADER`).
pub const META_SITZUNG: &str = "agent-session-id";
/// Schlüssel der Kennung des Werkzeugaufrufs im `_meta`.
pub const META_AUFRUF: &str = "agent-tool-call-request-id";
/// Zeilen der Diagnose an das Modell.
pub const MAX_DIAGNOSE_ZEILEN: usize = 40;

const BESCHREIBUNG: &str = "Build the project with the approved check plan of this task: \
compile (and link, if the plan says so) with GCC inside the proxy sandbox. Nothing is executed. \
Each call uses one run of the approved quota. On failure you get the compiler diagnostics. Call \
it after changing source files and before you finish: the task can only be completed with a \
passing build of the current files.";

/// Abgeglichene Verbindung zum Broker für einen Prüflauf.
pub struct Verbindung<'a> {
    pub dienst: &'a mut dyn SandboxDienst,
    /// Allowlist des Brokers (aus `hello`).
    pub programme: Vec<Programmname>,
    pub info: BrokerInfo,
}

/// Woher die Bridge den Broker für einen Prüflauf bekommt. Die Verbindung muss abgeglichen sein
/// (`proxy_sandbox::abgleich::verbinden`); der Prüflauf prüft das vor dem ersten Schritt noch
/// einmal (S3-1).
pub trait BrokerZugang: Send {
    fn verbinden(&mut self, tm: &mut TaskManager) -> Result<Verbindung<'_>, String>;
}

/// Kein Broker (Linux und macOS, oder unter Windows nicht eingerichtet): jeder Prüflauf wird mit
/// diesem Grund abgelehnt, ohne Ziehung (D-E4, fail closed).
pub struct KeinBroker(pub String);

impl KeinBroker {
    /// Grund je Plattform.
    pub fn plattform() -> Self {
        KeinBroker(if cfg!(windows) {
            "no sandbox broker is set up for this session".into()
        } else {
            "the sandbox broker is only available on Windows; builds cannot run on this platform"
                .into()
        })
    }
}

impl BrokerZugang for KeinBroker {
    fn verbinden(&mut self, _tm: &mut TaskManager) -> Result<Verbindung<'_>, String> {
        Err(self.0.clone())
    }
}

/// Antwort des Werkzeugs an das Modell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Antwort {
    pub text: String,
    /// Der Lauf kam nicht zustande (Werkzeugfehler). PASS und FAIL sind keine Werkzeugfehler.
    pub fehler: bool,
}

impl Antwort {
    fn nicht(grund: &str, gezogen: Option<&prueflauf::Ziehung>) -> Self {
        let lauf = match gezogen {
            Some(z) => format!(
                " Check run {} of {} was used and did not complete.",
                z.k, z.max_laeufe
            ),
            None => " No check run was used.".into(),
        };
        Antwort {
            text: format!("Build not run: {grund}.{lauf}"),
            fehler: true,
        }
    }
}

/// Text für das Modell zu einem Prüflauf.
pub fn antwort(l: &Prueflauf) -> Antwort {
    let z = &l.ziehung;
    let rest = z.max_laeufe.saturating_sub(z.k);
    let text = match &l.ergebnis {
        PruefErgebnis::Bestanden { gcc_version, .. } => format!(
            "PASS: recipe '{}' built (check run {} of {}; {} files, {} sources, GCC {gcc_version}).\n\
             This build is recorded as evidence for the current files. If you change any file, \
             build again before you finish.",
            l.rezept, z.k, z.max_laeufe, l.dateien, l.quellen
        ),
        PruefErgebnis::Gescheitert { grund, ausgabe, .. } => {
            let diagnosen = if ausgabe.trim().is_empty() {
                format!("No compiler output; reason: {grund}")
            } else {
                diagnose::bericht(ausgabe, MAX_DIAGNOSE_ZEILEN)
            };
            let weiter = if rest == 0 {
                "No check runs are left: a human has to approve a new check plan.".to_owned()
            } else {
                format!("Fix the errors and call build again ({rest} check runs left).")
            };
            format!(
                "FAIL: recipe '{}' did not build (check run {} of {}).\n{diagnosen}\n{weiter}",
                l.rezept, z.k, z.max_laeufe
            )
        }
    };
    Antwort {
        text,
        fehler: false,
    }
}

// ---------------------------------------------------------------------------------------------
// Dateien des Rezepts einlesen

/// Liest die Dateien des Rezepts aus `ordner`: je Muster dessen Ordner (ohne Unterordner), jede
/// passende Datei. Abgelehnt wird der ganze Lauf, wenn ein Ordner oder eine passende Datei ein Link
/// ist, eine passende Datei keine reguläre Datei ist, `pruefen` eine Datei ablehnt (Richtlinie)
/// oder die Grenzen von psb/2 überschritten sind. Namen relativ mit `/`, nach Namen sortiert.
pub fn dateien_sammeln(
    ordner: &Path,
    rezept: &Rezept,
    mut pruefen: impl FnMut(&str, &Path) -> Result<(), String>,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let ordner_md = std::fs::symlink_metadata(ordner)
        .map_err(|e| format!("working directory not readable: {e}"))?;
    if ordner_md.file_type().is_symlink() || !ordner_md.is_dir() {
        return Err("working directory is a link or not a directory".into());
    }
    let unterordner: BTreeSet<&str> = rezept
        .dateien
        .iter()
        .map(|m| m.rsplit_once('/').map_or("", |(d, _)| d))
        .collect();
    let mut gefunden: Vec<(String, PathBuf)> = Vec::new();
    for rel_ordner in unterordner {
        // jeder Teil unterhalb des Arbeitsordners: vorhanden, Ordner, kein Link
        let mut p = ordner.to_path_buf();
        let mut fehlt = false;
        for teil in rel_ordner.split('/').filter(|t| !t.is_empty()) {
            p.push(teil);
            match std::fs::symlink_metadata(&p) {
                Ok(md) if md.file_type().is_symlink() => {
                    return Err(format!("directory {rel_ordner} goes through a link"))
                }
                Ok(md) if md.is_dir() => {}
                Ok(_) => return Err(format!("{rel_ordner} is not a directory")),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    fehlt = true;
                    break;
                }
                Err(e) => return Err(format!("directory {rel_ordner} not readable: {e}")),
            }
        }
        if fehlt {
            continue;
        }
        let eintraege =
            std::fs::read_dir(&p).map_err(|e| format!("directory {rel_ordner}: {e}"))?;
        for e in eintraege {
            let e = e.map_err(|e| format!("directory {rel_ordner}: {e}"))?;
            let Some(name) = e.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let rel = if rel_ordner.is_empty() {
                name
            } else {
                format!("{rel_ordner}/{name}")
            };
            if !rezept.dateien.iter().any(|m| muster_passt(m, &rel)) {
                continue;
            }
            let art = e.file_type().map_err(|x| format!("{rel}: {x}"))?;
            if art.is_symlink() {
                return Err(format!("{rel} is a link"));
            }
            if !art.is_file() {
                return Err(format!("{rel} is not a regular file"));
            }
            gefunden.push((rel, e.path()));
        }
    }
    gefunden.sort();
    if gefunden.len() > MAX_KETTE_DATEIEN {
        return Err(format!(
            "{} files match the recipe, at most {MAX_KETTE_DATEIEN} are allowed",
            gefunden.len()
        ));
    }
    let mut summe: u64 = 0;
    let mut aus = Vec::with_capacity(gefunden.len());
    for (rel, pfad) in gefunden {
        pruefen(&rel, &pfad)?;
        let mut datei = std::fs::File::open(&pfad).map_err(|e| format!("{rel}: {e}"))?;
        let mut inhalt = Vec::new();
        datei
            .by_ref()
            .take(MAX_DATEI_BYTES + 1)
            .read_to_end(&mut inhalt)
            .map_err(|e| format!("{rel}: {e}"))?;
        summe += inhalt.len() as u64;
        if inhalt.len() as u64 > MAX_DATEI_BYTES || summe > MAX_KETTE_BYTES {
            return Err(format!(
                "files of the recipe are larger than {} MiB",
                MAX_KETTE_BYTES / (1024 * 1024)
            ));
        }
        aus.push((rel, inhalt));
    }
    Ok(aus)
}

// ---------------------------------------------------------------------------------------------
// Dienst je Bridge und Anmeldung beim Server

/// Ein Prüfdienst (je Bridge), wie ihn der Server sieht.
trait Pruefer: Send + Sync {
    fn kennt(&self, session_id: &str) -> bool;
    fn bauen(
        &self,
        session_id: &str,
        aufruf: &str,
        rezept: Option<&str>,
        abbruch: &AtomicBool,
    ) -> Antwort;
}

struct Dienst<F: FsCheck> {
    bridge: Bridge<F>,
    zugang: Mutex<Box<dyn BrokerZugang>>,
    fristen: Fristen,
}

impl<F: FsCheck + Send + Sync + 'static> Dienst<F> {
    /// Richtlinie für eine gelesene Datei (Aktion `read` wie bei den Datei-Werkzeugen); jede
    /// Entscheidung steht im Event Store.
    fn lesen_erlaubt(
        &self,
        tm: &mut TaskManager,
        sitzung: &Sitzung,
        zustand: &str,
        goose: &Value,
        rel: &str,
        pfad: &Path,
    ) -> Result<(), String> {
        let pfad_text = pfad
            .to_str()
            .ok_or_else(|| format!("{rel}: path is not valid Unicode"))?;
        let aktion = Action {
            project: sitzung.projekt.clone(),
            task_id: Some(sitzung.task_id.clone()),
            task_state: Some(zustand.to_owned()),
            path: Some(pfad_text.to_owned()),
            tool: Some(WERKZEUG_VOLL.to_owned()),
            ..Action::new(Principal::Agent(sitzung.rolle.clone()), Category::Read)
        };
        let d = self.bridge.innen.engine.evaluate(&aktion);
        let mut payload = decision_payload(&aktion, &d);
        payload["goose"] = goose.clone();
        payload["goose"]["datei"] = json!(rel);
        tm.record_policy(Some(&sitzung.task_id), payload, &Principal::System)
            .map_err(|e| format!("decision not recorded: {e}"))?;
        match d.effect {
            Effect::Allow => Ok(()),
            _ => Err(format!("reading {rel} is not allowed ({})", d.reason)),
        }
    }
}

impl<F: FsCheck + Send + Sync + 'static> Pruefer for Dienst<F> {
    fn kennt(&self, session_id: &str) -> bool {
        self.bridge.innen.sitzung(session_id).is_some()
    }

    fn bauen(
        &self,
        session_id: &str,
        aufruf: &str,
        rezept: Option<&str>,
        abbruch: &AtomicBool,
    ) -> Antwort {
        let Some(sitzung) = self.bridge.innen.sitzung(session_id) else {
            return Antwort::nicht("this session is not linked to a proxy task", None);
        };
        let Ok(mut ablage) = self.bridge.innen.ablage.lock() else {
            return Antwort::nicht("event store not available", None);
        };
        let tm = ablage.tm();
        let haupt = sitzung.task_id.as_str();
        let frei = match prueflauf::freigegebener_plan(tm, haupt) {
            Ok(f) => f,
            Err(g) => return Antwort::nicht(&g, None),
        };
        let ordner = Path::new(&frei.plan.arbeitsordner);
        if ordner != sitzung.arbeitsordner.as_path() {
            return Antwort::nicht(
                "the check plan belongs to another working directory than this session",
                None,
            );
        }
        let r = match prueflauf::rezept_waehlen(&frei.plan, rezept) {
            Ok(r) => r.clone(),
            Err(g) => return Antwort::nicht(&g, None),
        };
        let zustand = match tm.get(haupt) {
            Ok(t) => t.state.as_str().to_owned(),
            Err(e) => return Antwort::nicht(&e.to_string(), None),
        };
        let goose = json!({ "session_id": session_id, "tool_request_id": aufruf,
                            "werkzeug": WERKZEUG_VOLL });
        let dateien = match dateien_sammeln(ordner, &r, |rel, pfad| {
            self.lesen_erlaubt(tm, &sitzung, &zustand, &goose, rel, pfad)
        }) {
            Ok(d) => d,
            Err(g) => return Antwort::nicht(&g, None),
        };
        let Ok(mut zugang) = self.zugang.lock() else {
            return Antwort::nicht("sandbox broker not available", None);
        };
        let v = match zugang.verbinden(tm) {
            Ok(v) => v,
            Err(g) => return Antwort::nicht(&g, None),
        };
        match prueflauf::ausfuehren(
            tm,
            haupt,
            &frei,
            Some(&r.name),
            &dateien,
            v.dienst,
            &v.programme,
            &v.info,
            self.fristen,
            abbruch,
        ) {
            Ok(l) => antwort(&l),
            Err(e) => Antwort::nicht(&e.grund, e.ziehung.as_ref()),
        }
    }
}

/// Angemeldete Prüfdienste (schwach: endet mit der [`Pruefung`]).
fn dienste() -> &'static Mutex<Vec<Weak<dyn Pruefer>>> {
    static DIENSTE: OnceLock<Mutex<Vec<Weak<dyn Pruefer>>>> = OnceLock::new();
    DIENSTE.get_or_init(|| Mutex::new(Vec::new()))
}

/// Der Dienst, der die Sitzung kennt; genau einer, sonst Ablehnung.
fn dienst_fuer(session_id: &str) -> Result<Arc<dyn Pruefer>, String> {
    let liste = dienste()
        .lock()
        .map_err(|_| "verification service not available".to_owned())?;
    let mut treffer = liste
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|d| d.kennt(session_id));
    match (treffer.next(), treffer.next()) {
        (Some(d), None) => Ok(d),
        (None, _) => Err("this session is not linked to a proxy task".into()),
        (Some(_), Some(_)) => Err("this session is linked more than once".into()),
    }
}

/// Angemeldeter Prüfdienst einer Bridge. Solange er lebt, bedient `proxy_verify` die Sitzungen der
/// Bridge.
pub struct Pruefung {
    _dienst: Arc<dyn Pruefer>,
}

impl<F: FsCheck + Send + Sync + 'static> Bridge<F> {
    /// Meldet `proxy_verify` bei Goose an (eingebaute Erweiterung, einmal je Prozess) und diese
    /// Bridge als Prüfdienst für ihre Sitzungen. `zugang`: Broker für die Prüfläufe
    /// ([`KeinBroker`] unter Linux und macOS).
    pub fn pruefung(&self, zugang: Box<dyn BrokerZugang>, fristen: Fristen) -> Pruefung {
        goose::builtin_extension::register_builtin_extension(ERWEITERUNG, server_starten);
        let dienst: Arc<dyn Pruefer> = Arc::new(Dienst {
            bridge: self.clone(),
            zugang: Mutex::new(zugang),
            fristen,
        });
        if let Ok(mut liste) = dienste().lock() {
            liste.retain(|w| w.strong_count() > 0);
            liste.push(Arc::downgrade(&dienst));
        }
        Pruefung { _dienst: dienst }
    }
}

/// Konfiguration der Erweiterung für eine Goose-Sitzung.
pub fn erweiterung() -> ExtensionConfig {
    ExtensionConfig::Builtin {
        name: ERWEITERUNG.to_owned(),
        display_name: Some("Proxy verification".to_owned()),
        description: "Build the project with the approved check plan".to_owned(),
        timeout: None,
        bundled: None,
        available_tools: vec![WERKZEUG.to_owned()],
    }
}

// ---------------------------------------------------------------------------------------------
// MCP-Server

/// Startet den Server an den Strömen von Goose (`SpawnServerFn`).
pub fn server_starten(lesen: tokio::io::DuplexStream, schreiben: tokio::io::DuplexStream) {
    tokio::spawn(async move {
        if let Ok(laufend) = PruefServer.serve((lesen, schreiben)).await {
            let _ = laufend.waiting().await;
        }
    });
}

/// Der MCP-Server von `proxy_verify` (ohne eigenen Zustand).
#[derive(Debug, Clone, Copy, Default)]
pub struct PruefServer;

fn werkzeug() -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {
            "recipe": {
                "type": "string",
                "description": "Name of the recipe in the check plan; optional if the plan has only one."
            }
        },
        "additionalProperties": false
    });
    let Value::Object(schema) = schema else {
        unreachable!("Schema ist ein Objekt")
    };
    Tool::new(WERKZEUG, BESCHREIBUNG, schema)
}

fn meta_text(meta: &Map<String, Value>, schluessel: &str) -> Option<String> {
    meta.get(schluessel)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn ergebnis(a: Antwort) -> CallToolResponse {
    let inhalt = vec![ContentBlock::text(a.text)];
    CallToolResponse::Complete(if a.fehler {
        CallToolResult::error(inhalt)
    } else {
        CallToolResult::success(inhalt)
    })
}

impl ServerHandler for PruefServer {
    fn get_info(&self) -> ServerConfig {
        InitializeResult::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(ERWEITERUNG, env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Build the project with the approved check plan before you finish the task.",
            )
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(vec![werkzeug()]))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        (name == WERKZEUG).then(werkzeug)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if request.name != WERKZEUG {
            return Ok(ergebnis(Antwort::nicht(
                &format!("unknown tool {}", request.name),
                None,
            )));
        }
        let rezept = match request.arguments.as_ref().map(|a| {
            a.iter()
                .map(|(k, v)| match (k.as_str(), v) {
                    ("recipe", Value::String(s)) => Ok(Some(s.clone())),
                    ("recipe", Value::Null) => Ok(None),
                    _ => Err(format!("unexpected argument {k:?}")),
                })
                .collect::<Result<Vec<_>, _>>()
        }) {
            None => None,
            Some(Ok(v)) => v.into_iter().flatten().next(),
            Some(Err(g)) => return Ok(ergebnis(Antwort::nicht(&g, None))),
        };
        let meta = &context.meta.0 .0;
        let Some(session_id) = meta_text(meta, META_SITZUNG) else {
            return Ok(ergebnis(Antwort::nicht(
                "the call carries no session",
                None,
            )));
        };
        let aufruf = meta_text(meta, META_AUFRUF).unwrap_or_else(|| "-".into());
        let dienst = match dienst_fuer(&session_id) {
            Ok(d) => d,
            Err(g) => return Ok(ergebnis(Antwort::nicht(&g, None))),
        };
        // Bauen blockiert (Broker, Event Store): eigener Thread; Abbruch des Aufrufs (Goose:
        // Zeitlimit oder Abbruch durch den Benutzer) gilt zwischen den Schritten der Kette.
        let abbruch = Arc::new(AtomicBool::new(false));
        let mut job = tokio::task::spawn_blocking({
            let abbruch = Arc::clone(&abbruch);
            move || dienst.bauen(&session_id, &aufruf, rezept.as_deref(), &abbruch)
        });
        let mut gemeldet = false;
        let antwort = loop {
            tokio::select! {
                r = &mut job => break r,
                _ = context.ct.cancelled(), if !gemeldet => {
                    abbruch.store(true, Ordering::SeqCst);
                    gemeldet = true;
                }
            }
        };
        Ok(ergebnis(antwort.unwrap_or_else(|e| {
            Antwort::nicht(&format!("build stopped unexpectedly: {e}"), None)
        })))
    }
}
