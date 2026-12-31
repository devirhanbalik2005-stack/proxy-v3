//! ADR-041: `proxy_files` mit dem Werkzeug `delete`: Dateien wieder entfernen, die das Modell in
//! diesem Auftrag selbst angelegt hat.
//!
//! In der Praxisprobe (28.12.2026) legte das Modell eine zweite Datei mit `main` an, erkannte den
//! Fehler und leerte sie, weil es nichts löschen konnte. Eine leere Quelle baut die Sandbox nicht:
//! Zwei von vier Aufträgen kamen nicht mehr weiter.
//!
//! **Was gelöscht werden darf**, prüft das Werkzeug selbst, zusätzlich zur Richtlinie und zu
//! [`crate::startwirkung`] (der Aufruf braucht das Recht zum Schreiben auf genau diesen Pfad, nur in
//! `RUNNING`, [`crate::abbildung`]). Keine Regel hebt eine dieser Bedingungen auf:
//!
//! 1. Die Datei liegt im Arbeitsordner der Sitzung, in der Schreibweise, die auf der Platte steht,
//!    und kein Teil des Pfads ist ein Link. Gelöscht wird nur eine normale Datei, nie ein Ordner.
//! 2. Das Modell hat sie im selben Auftrag angelegt ([`crate::aenderungen::angelegt`], über alle
//!    Schritte). Eine Datei, die es vor dem ersten Schreiben des Modells schon gab, ist für den ganzen
//!    Auftrag gesperrt; ebenso jede, die beim Anlegen des Auftrags im Projekt lag.
//! 3. Der Inhalt liegt vorher als Artefakt in der Ablage ([`crate::artefakte`]). Lässt er sich nicht
//!    aufheben (zu groß, kein UTF-8), wird nichts gelöscht.
//!
//! In einer Arbeitskopie ([`crate::strang`]) gibt es das Werkzeug nicht: Dort käme die Löschung beim
//! Übernehmen nicht an. Jede Löschung steht als [`EREIGNIS_GELOESCHT`] im Event Store und im Bericht.
//! Der Mensch wird nie gefragt: Was nur mit seiner Zustimmung änderbar ist, löscht das Modell nicht.

use std::io::Read;
use std::sync::Arc;

use goose::agents::ExtensionConfig;
use proxy_index::{Arbeitsordner, ModellPfad};
use proxy_policy::fs::{open_regular_file, FsCheck};
use proxy_tasks::{Principal, TaskManager, TaskState};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, Implementation, InitializeResult, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde_json::{json, Value};

use crate::artefakte::{self, MAX_ARTEFAKT_BYTES, MAX_JE_TASK_BYTES};
use crate::pruefung::{ergebnis, meta_text, Antwort, META_AUFRUF, META_SITZUNG};
use crate::{Bridge, Dienste, Sitzungsauswahl, Sitzungsdienst};

/// Name der Erweiterung in Goose.
pub const ERWEITERUNG: &str = "proxy_files";
/// Name des Werkzeugs in der Erweiterung.
pub const LOESCHEN: &str = "delete";
/// Name des Werkzeugs, wie Goose es dem Modell zeigt und an die Inspectors gibt.
pub const LOESCHEN_VOLL: &str = "proxy_files__delete";
/// Eine gelöschte Datei: `datei` (relativ zum Arbeitsordner), `sha256` und `bytes` der aufgehobenen
/// Kopie, `goose` (Sitzung, Aufruf, Werkzeug).
pub const EREIGNIS_GELOESCHT: &str = "goose.datei_geloescht";
/// Grund in der Werkzeugliste, wenn die Sitzung in einer Arbeitskopie läuft.
pub(crate) const GRUND_ARBEITSKOPIE: &str = "not available in a working copy";

const BESCHREIBUNG: &str = "Delete a file that you created earlier in this task and that is no \
longer needed, for example a source file under a wrong name. Files that existed before this task \
cannot be deleted, and neither can directories. A copy of the content is kept and named in the \
report to the user.";

/// Konfiguration von `proxy_files` für eine Goose-Sitzung.
pub fn erweiterung() -> ExtensionConfig {
    ExtensionConfig::Builtin {
        name: ERWEITERUNG.to_owned(),
        display_name: Some("Proxy files".to_owned()),
        description: "Delete files that were created in this task".to_owned(),
        timeout: None,
        bundled: None,
        available_tools: vec![LOESCHEN.to_owned()],
    }
}

trait Dateidienst: Sitzungsdienst {
    fn loeschen(&self, session_id: &str, aufruf: &str, pfad: Option<&Value>) -> Antwort;
}

struct Dienst<F: FsCheck> {
    bridge: Bridge<F>,
    sitzungen: Sitzungsauswahl,
}

impl<F: FsCheck + Send + Sync + 'static> Sitzungsdienst for Dienst<F> {
    fn kennt(&self, session_id: &str) -> bool {
        self.sitzungen.kennt(&self.bridge.innen, session_id)
    }

    fn ort(&self, session_id: &str) -> Option<crate::spur::Ort> {
        self.bridge.innen.orte.ort(session_id)
    }
}

/// Der Auftrag, zu dem `task` gehört: er selbst oder sein oberster Eltern-Task.
pub(crate) fn auftrag_von(tm: &TaskManager, task: &str) -> Result<String, String> {
    /// Mehr Ebenen gibt es nicht (Aufgabe, Schritt, Prüfung).
    const MAX_EBENEN: usize = 8;
    let mut id = task.to_owned();
    for _ in 0..MAX_EBENEN {
        match tm.get(&id).map_err(|e| e.to_string())?.parent_id {
            Some(eltern) => id = eltern,
            None => return Ok(id),
        }
    }
    Err("the task has too many parents".to_owned())
}

/// Hat das Modell `datei` in diesem Auftrag selbst angelegt? `Err`: der Grund dagegen.
fn eigene_datei(tm: &TaskManager, task: &str, datei: &str) -> Result<(), String> {
    let auftrag = auftrag_von(tm, task)?;
    let schritte = crate::arbeitsplan::schritt_tasks(tm, &auftrag)?;
    let tasks: Vec<&str> = std::iter::once(auftrag.as_str())
        .chain(schritte.values().map(|t| t.id.as_str()))
        .collect();
    let vorher = crate::projekt::ausgangslage(tm, &auftrag)?.and_then(|a| a.dateien);
    let gab_es = vorher.is_some_and(|v| v.contains(datei));
    if gab_es || !crate::aenderungen::angelegt(tm, &tasks, datei)? {
        return Err(format!(
            "{datei} was not created by you in this task. Only files that you created yourself in \
             this task can be deleted"
        ));
    }
    Ok(())
}

/// Der Inhalt der Datei `p`: eine normale Datei ohne Link, in genau dieser Schreibweise, als Text.
fn inhalt(ao: &Arbeitsordner, p: &ModellPfad) -> Result<String, String> {
    let md = ao.ohne_links(p).map_err(|e| e.to_string())?;
    if !md.is_file() {
        return Err(format!(
            "{} is not a file, only files can be deleted",
            p.relativ
        ));
    }
    ao.wie_auf_platte(p).map_err(|e| e.to_string())?;
    let datei =
        open_regular_file(&p.absolut).map_err(|e| format!("{}: not readable ({e})", p.relativ))?;
    let mut roh = Vec::new();
    datei
        .take(MAX_ARTEFAKT_BYTES + 1)
        .read_to_end(&mut roh)
        .map_err(|e| format!("{}: not readable ({e})", p.relativ))?;
    if roh.len() as u64 > MAX_ARTEFAKT_BYTES {
        return Err(format!(
            "{} is too large, no copy of it could be kept",
            p.relativ
        ));
    }
    String::from_utf8(roh)
        .map_err(|_| format!("{} is not a UTF-8 text, no copy could be kept", p.relativ))
}

impl<F: FsCheck + Send + Sync + 'static> Dienst<F> {
    fn loeschen_in(
        &self,
        session_id: &str,
        aufruf: &str,
        pfad: Option<&Value>,
    ) -> Result<String, String> {
        let Some(roh) = pfad.and_then(Value::as_str) else {
            return Err("argument path is required (text)".to_owned());
        };
        let sitzung = self
            .bridge
            .innen
            .sitzung(session_id)
            .ok_or("this session is not linked to a proxy task")?;
        if self.bridge.strangpfade(&sitzung).is_some() {
            return Err(GRUND_ARBEITSKOPIE.to_owned());
        }
        let ao = crate::kontext::arbeitsordner(&sitzung)?;
        ao.pruefen().map_err(|e| e.to_string())?;
        let p = ao.aufloesen(roh).map_err(|e| e.to_string())?;
        let goose = json!({
            "session_id": session_id,
            "tool_request_id": aufruf,
            "werkzeug": LOESCHEN_VOLL,
        });
        let task = sitzung.task_id.as_str();
        self.bridge
            .mit_ablage(|a| {
                let store = a.ordner().to_path_buf();
                let tm = a.tm();
                let zustand = tm.get(task).map_err(|e| e.to_string())?.state;
                if zustand != TaskState::Running {
                    return Err(format!("task {task} is {}", zustand.as_str()));
                }
                eigene_datei(tm, task, &p.relativ)?;
                let text = inhalt(&ao, &p)?;
                let kopie = artefakte::ablegen(&store, tm, task, &text, &goose, MAX_JE_TASK_BYTES)
                    .map_err(|g| format!("no copy of {} could be kept: {g}", p.relativ))?;
                std::fs::remove_file(&p.absolut)
                    .map_err(|e| format!("{} could not be deleted ({e})", p.relativ))?;
                tm.record_goose(
                    task,
                    EREIGNIS_GELOESCHT,
                    json!({ "datei": p.relativ, "sha256": kopie.sha256, "bytes": kopie.bytes,
                            "goose": goose }),
                    &Principal::System,
                )
                .map_err(|e| format!("{} was deleted, but not recorded: {e}", p.relativ))?;
                Ok(format!(
                    "Deleted {}. A copy is kept and named in the report to the user.",
                    p.relativ
                ))
            })
            .ok_or("event store not available")?
    }
}

impl<F: FsCheck + Send + Sync + 'static> Dateidienst for Dienst<F> {
    fn loeschen(&self, session_id: &str, aufruf: &str, pfad: Option<&Value>) -> Antwort {
        match self.loeschen_in(session_id, aufruf, pfad) {
            Ok(text) => Antwort {
                text,
                fehler: false,
            },
            Err(g) => fehler_antwort(format!("Not deleted: {g}.")),
        }
    }
}

/// Angemeldete Dienste (schwach: endet mit den [`Dateiwerkzeuge`]).
static DIENSTE: Dienste<dyn Dateidienst> = Dienste::neu();

/// Angemeldeter Dienst hinter `proxy_files`. Solange er lebt, bedient er seine Sitzungen.
pub struct Dateiwerkzeuge {
    _dienst: Arc<dyn Dateidienst>,
}

impl<F: FsCheck + Send + Sync + 'static> Bridge<F> {
    /// Meldet `proxy_files` bei Goose an (eingebaute Erweiterung, einmal je Prozess) und einen Dienst
    /// für `sitzungen`.
    pub fn dateiwerkzeuge_fuer(&self, sitzungen: &[String]) -> Dateiwerkzeuge {
        goose::builtin_extension::register_builtin_extension(ERWEITERUNG, server_starten);
        let dienst: Arc<dyn Dateidienst> = Arc::new(Dienst {
            bridge: self.clone(),
            sitzungen: Sitzungsauswahl::nur(sitzungen),
        });
        DIENSTE.anmelden(&dienst);
        Dateiwerkzeuge { _dienst: dienst }
    }
}

// ---------------------------------------------------------------------------------------------
// MCP-Server

/// Startet den Server an den Strömen von Goose (`SpawnServerFn`).
pub fn server_starten(lesen: tokio::io::DuplexStream, schreiben: tokio::io::DuplexStream) {
    tokio::spawn(async move {
        if let Ok(laufend) = DateiServer.serve((lesen, schreiben)).await {
            let _ = laufend.waiting().await;
        }
    });
}

/// Der MCP-Server von `proxy_files` (ohne eigenen Zustand).
#[derive(Debug, Clone, Copy, Default)]
pub struct DateiServer;

fn fehler_antwort(text: String) -> Antwort {
    Antwort { text, fehler: true }
}

fn werkzeug() -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {
            "path": {
                "type": "string",
                "description": "The file, relative to the working directory."
            }
        },
        "required": ["path"],
        "additionalProperties": false
    });
    let Value::Object(schema) = schema else {
        unreachable!("Schema ist ein Objekt")
    };
    Tool::new(LOESCHEN, BESCHREIBUNG, schema)
}

impl ServerHandler for DateiServer {
    fn get_info(&self) -> ServerConfig {
        InitializeResult::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(ERWEITERUNG, env!("CARGO_PKG_VERSION")))
            .with_instructions("Delete a file that you created in this task.")
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(vec![werkzeug()]))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        (name == LOESCHEN).then(werkzeug)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if request.name != LOESCHEN {
            return Ok(ergebnis(fehler_antwort(format!(
                "unknown tool {}",
                request.name
            ))));
        }
        if let Some(k) = request
            .arguments
            .iter()
            .flat_map(|a| a.keys())
            .find(|k| *k != "path")
        {
            return Ok(ergebnis(fehler_antwort(format!(
                "unexpected argument {k:?}"
            ))));
        }
        let pfad = request
            .arguments
            .as_ref()
            .and_then(|a| a.get("path"))
            .cloned();
        let meta = &context.meta.0 .0;
        let Some(session_id) = meta_text(meta, META_SITZUNG) else {
            return Ok(ergebnis(fehler_antwort(
                "the call carries no session".into(),
            )));
        };
        let aufruf = meta_text(meta, META_AUFRUF).unwrap_or_else(|| "-".into());
        let dienst = match DIENSTE.fuer(&session_id, "file") {
            Ok(d) => d,
            Err(g) => return Ok(ergebnis(fehler_antwort(g))),
        };
        // Event Store und Dateien blockieren: eigener Thread
        let ort = dienst.ort(&session_id);
        let antwort = tokio::task::spawn_blocking(move || {
            let schritt =
                proxy_diagnostics::Schritt::neu("dateien", "call_tool", "werkzeug.dateien")
                    .wert("werkzeug", LOESCHEN);
            crate::spur::werkzeug(
                ort,
                &aufruf,
                schritt,
                || dienst.loeschen(&session_id, &aufruf, pfad.as_ref()),
                |a| a.fehler,
            )
        })
        .await
        .unwrap_or_else(|e| fehler_antwort(format!("request stopped unexpectedly: {e}")));
        Ok(ergebnis(antwort))
    }
}
