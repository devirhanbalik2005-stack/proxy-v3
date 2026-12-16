//! AP 4.I, I-V4 (Plan `ap4/AP4_4I_PLAN.md`, D-I5, D-I12, ADR-024): PLAN-Zug.
//!
//! Ein PLAN-Zug läuft am Workflow-Task (ohne Eltern-Task) in `PLANNING` ([`planzug`]). Vor dem Zug
//! ([`crate::zug::Zugart::Plan`]): Sitzung mit genau diesem Task verknüpft, Arbeitsordner wie in
//! der Sitzung, Task in `CREATED`, `ANALYZING` oder `PLANNING` und keine offene oder erteilte
//! Freigabe eines früheren Arbeitsplans. Dann führt das System den Task nach `PLANNING`.
//!
//! - **Nur lesen:** Die Sitzung bekommt `developer` nur mit `tree` (über `available_tools`),
//!   `proxy_index`, `proxy_knowledge` und die eingebaute Erweiterung `proxy_plan` mit dem Werkzeug
//!   `submit_plan`; kein `proxy_verify`. Unabhängig davon sperrt die Phasen-Invariante
//!   ([`crate::abbildung::phasenregel`]) in `PLANNING` jedes andere Werkzeug vor jeder Regel.
//! - **Einreichen:** `proxy_plan__submit_plan` prüft den Plan mit `proxy_plan::pruefen` (Rollen aus
//!   der Profildatei), schreibt eine neue Version mit `proxy_plan::fortschreiben` fort, wenn es
//!   schon einen Plan gibt (Stand der Schritt-Tasks aus dem Event Store), und legt ihn als System
//!   vor (`proxy_tasks::TaskManager::present_work_plan`: Freigabe `arbeitsplan:<sha256>`, Task
//!   nach `AWAITING_APPROVAL`). Danach ist im Zug jeder weitere Werkzeugaufruf gesperrt.
//! - **Ungültig:** Das Modell bekommt alle Fehler mit Ort; höchstens [`MAX_UNGUELTIG`] ungültige
//!   Einreichungen je Zug, bei der nächsten geht der Task nach `NEEDS_REVIEW` (ein Mensch
//!   entscheidet).
//! - Jede Einreichung steht als [`EREIGNIS_EINREICHUNG`] im Event Store (Ergebnis, Versuch,
//!   Fehlerliste oder Hash und Version; nie der Plan selbst, der steht nur in
//!   `arbeitsplan.vorgelegt`).
//!
//! Das Modell kann nichts freigeben: Es gibt kein Werkzeug dafür, und Freigaben entscheidet nur
//! `Principal::User`. Das Stop-Gate greift in `PLANNING` nicht (kein `RUNNING`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use goose::agents::ExtensionConfig;
use proxy_plan::{Belegung, Fehlerliste};
use proxy_policy::fs::FsCheck;
use proxy_tasks::{Principal, TaskManager, TaskState, TransitionInput};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, Implementation, InitializeResult, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde_json::{json, Value};

use crate::modell::{Modellzugang, EREIGNIS_AUFRUF};
use crate::pruefung::{ergebnis, meta_text, Antwort, META_AUFRUF, META_SITZUNG};
use crate::zug::{
    ereignisse_seit, goose_zug, sitzung_pruefen_als, wahl_json, zustand, Zugangaben, Zugart,
    Zugteile, DEVELOPER,
};
use crate::{Bridge, Dienste, Sitzungsdienst};

/// Name der Erweiterung in Goose.
pub const ERWEITERUNG: &str = "proxy_plan";
/// Name des Werkzeugs in der Erweiterung.
pub const WERKZEUG: &str = "submit_plan";
/// Name des Werkzeugs, wie Goose es dem Modell zeigt und an die Inspectors gibt.
pub const WERKZEUG_VOLL: &str = "proxy_plan__submit_plan";
/// Ereignis einer Einreichung (`ergebnis`: `vorgelegt`, `ungueltig`, `abgelehnt`).
pub const EREIGNIS_EINREICHUNG: &str = "goose.plan_einreichung";
/// Höchstens so viele ungültige Einreichungen je PLAN-Zug; bei der nächsten geht der Task nach
/// `NEEDS_REVIEW` (Annahme des Plans, I-V4).
pub const MAX_UNGUELTIG: u32 = 3;
/// Anfang der Nachricht des PLAN-Zuges an das Modell.
pub const PRAEFIX: &str = "[proxy plan]";

const BESCHREIBUNG: &str = "Submit the work plan of this task (phase PLAN). Argument plan: a \
JSON object {\"format\": 1, \"task\": <task id>, \"ziel\": <goal, at most 500 characters>, \
\"schritte\": [{\"id\": <lowercase letters, digits and '-', at most 16>, \"titel\": <title>, \
\"beschreibung\": <what to do>, \"abhaengig_von\": [<ids of earlier steps>], \"dateien\": \
[<expected files, relative paths>], \"kriterien\": [<acceptance criteria>], \"rolle\": <role>}]} \
with 1 to 16 steps; a step depends only on earlier steps. The proxy checks the plan and answers \
with every error and its location; a valid plan goes to a human for approval. Nothing is \
changed, built or run before the approval. The plan grants no rights: it has no fields for \
commands, tools, models or permissions.";

/// Ob `name` ein Werkzeug des PLAN-Zuges ist (D-I5): die Werkzeuge von `proxy_index` und
/// `proxy_knowledge`, `tree` (Goose `developer`) und `proxy_plan__submit_plan`.
pub fn plan_werkzeug(name: &str) -> bool {
    name == WERKZEUG_VOLL
        || name == "tree"
        || name == "developer__tree"
        || crate::lesewerkzeuge::ist_lesewerkzeug(name)
}

/// Die Erweiterungen eines PLAN-Zuges: `developer` nur mit `tree`, `proxy_index`,
/// `proxy_knowledge`, `proxy_plan`.
pub fn erweiterungen() -> Vec<ExtensionConfig> {
    vec![
        ExtensionConfig::Platform {
            name: DEVELOPER.to_owned(),
            description: String::new(),
            display_name: None,
            bundled: None,
            available_tools: vec!["tree".to_owned()],
        },
        crate::lesewerkzeuge::erweiterung_index(),
        crate::lesewerkzeuge::erweiterung_wissen(),
        erweiterung(),
    ]
}

/// Konfiguration von `proxy_plan` für eine Goose-Sitzung.
pub fn erweiterung() -> ExtensionConfig {
    ExtensionConfig::Builtin {
        name: ERWEITERUNG.to_owned(),
        display_name: Some("Proxy work plan".to_owned()),
        description: "Submit the work plan of the task for human approval".to_owned(),
        timeout: None,
        bundled: None,
        available_tools: vec![WERKZEUG.to_owned()],
    }
}

// ---------------------------------------------------------------------------------------------
// Dienst

/// Dienst hinter `proxy_plan` für die Sitzung eines PLAN-Zuges.
trait Plandienst: Sitzungsdienst {
    fn einreichen(&self, session_id: &str, aufruf: &str, plan: Option<Value>) -> Antwort;
}

/// Stand eines PLAN-Zuges.
#[derive(Debug, Default)]
struct Stand {
    /// Ungültige Einreichungen in diesem Zug.
    ungueltig: u32,
    /// Die PLAN-Phase des Zuges ist zu Ende (vorgelegt oder Grenze erreicht).
    ende: bool,
}

struct Dienst<F: FsCheck> {
    bridge: Bridge<F>,
    session_id: String,
    rollen: BTreeSet<String>,
    stand: Mutex<Stand>,
}

impl<F: FsCheck + Send + Sync + 'static> Sitzungsdienst for Dienst<F> {
    fn kennt(&self, session_id: &str) -> bool {
        session_id == self.session_id && self.bridge.innen.sitzung(session_id).is_some()
    }
}

/// Warum eine Einreichung nicht vorgelegt wurde.
enum Ablehnung {
    /// Der Plan ist ungültig (zählt als Versuch).
    Ungueltig(Fehlerliste),
    /// Nicht vorgelegt aus einem anderen Grund (zählt nicht).
    Abgelehnt(String),
}

/// Fehler einer Fehlerliste als Zeilen (`ort: text`).
fn zeilen(f: &Fehlerliste) -> Vec<String> {
    f.fehler
        .iter()
        .map(|x| {
            if x.ort.is_empty() {
                x.text.clone()
            } else {
                format!("{}: {}", x.ort, x.text)
            }
        })
        .collect()
}

/// Ungültige Einreichung mit einem einzelnen Fehler.
fn ein_fehler(ort: &str, text: &str) -> Ablehnung {
    Ablehnung::Ungueltig(Fehlerliste {
        fehler: vec![proxy_plan::Fehler {
            ort: ort.to_owned(),
            text: text.to_owned(),
        }],
        weitere: 0,
    })
}

/// Stand der Schritt-Tasks des Workflow `task_id` für [`proxy_plan::fortschreiben`].
fn vorstand(tm: &TaskManager, task_id: &str) -> Result<BTreeMap<String, Belegung>, String> {
    let praefix = proxy_plan::schritt_task_id(task_id, "");
    let mut aus = BTreeMap::new();
    for t in tm.list().map_err(|e| e.to_string())? {
        if t.parent_id.as_deref() != Some(task_id) {
            continue;
        }
        let Some(id) = t.id.strip_prefix(&praefix) else {
            continue;
        };
        let b = if t.state.is_successful() {
            Belegung::Erledigt
        } else {
            Belegung::Verbraucht
        };
        aus.insert(id.to_owned(), b);
    }
    Ok(aus)
}

impl<F: FsCheck + Send + Sync + 'static> Dienst<F> {
    /// Prüft die Einreichung und legt sie vor (eine Transaktion: Vorlage, Freigabeanfrage,
    /// Übergang, Ereignis der Einreichung).
    fn vorlegen(
        &self,
        tm: &mut TaskManager,
        task_id: &str,
        plan: Option<&Value>,
        goose: &Value,
        versuch: u32,
    ) -> Result<Value, Ablehnung> {
        let task = tm
            .get(task_id)
            .map_err(|e| Ablehnung::Abgelehnt(e.to_string()))?;
        if task.state != TaskState::Planning {
            return Err(Ablehnung::Abgelehnt(format!(
                "task {task_id} is {}, not PLANNING",
                task.state.as_str()
            )));
        }
        let Some(plan) = plan else {
            return Err(ein_fehler("plan", "required JSON object"));
        };
        let neu = proxy_plan::pruefen(plan, task_id, &self.rollen).map_err(Ablehnung::Ungueltig)?;
        let neu = match tm
            .work_plan(task_id)
            .map_err(|e| Ablehnung::Abgelehnt(e.to_string()))?
        {
            None => neu,
            Some(alt) => {
                let stand = vorstand(tm, task_id).map_err(Ablehnung::Abgelehnt)?;
                proxy_plan::fortschreiben(neu, &alt.plan, &stand).map_err(Ablehnung::Ungueltig)?
            }
        };
        let sha = neu.sha256();
        let wert = neu.to_value();
        let sys = Principal::System;
        tm.atomic(|t| {
            let a = t.present_work_plan(task_id, &sha, &wert, &sys)?;
            let payload = json!({
                "goose": goose,
                "ergebnis": "vorgelegt",
                "versuch": versuch,
                "sha256": sha,
                "version": neu.version,
                "vorgaenger": neu.vorgaenger,
                "freigabe": a.id,
            });
            t.record_goose(task_id, EREIGNIS_EINREICHUNG, payload.clone(), &sys)?;
            Ok(payload)
        })
        .map_err(|e| Ablehnung::Abgelehnt(e.to_string()))
    }

    /// Hält eine nicht vorgelegte Einreichung fest; bei der Grenze geht der Task nach
    /// `NEEDS_REVIEW` (im selben Schritt).
    fn festhalten(
        &self,
        tm: &mut TaskManager,
        task_id: &str,
        payload: Value,
        grenze: bool,
    ) -> Result<(), String> {
        let sys = Principal::System;
        tm.atomic(|t| {
            t.record_goose(task_id, EREIGNIS_EINREICHUNG, payload.clone(), &sys)?;
            if grenze {
                t.transition(
                    task_id,
                    TaskState::NeedsReview,
                    TransitionInput {
                        reason: format!(
                            "PLAN turn: more than {MAX_UNGUELTIG} invalid work plans, a human \
                             decides"
                        ),
                        ..Default::default()
                    },
                    &sys,
                )?;
            }
            Ok(())
        })
        .map_err(|e| format!("submission not recorded: {e}"))
    }
}

fn fehler_antwort(text: String) -> Antwort {
    Antwort { text, fehler: true }
}

impl<F: FsCheck + Send + Sync + 'static> Plandienst for Dienst<F> {
    fn einreichen(&self, session_id: &str, aufruf: &str, plan: Option<Value>) -> Antwort {
        let Some(sitzung) = self.bridge.innen.sitzung(session_id) else {
            return fehler_antwort("this session is not linked to a proxy task".into());
        };
        let task_id = sitzung.task_id;
        let goose = json!({
            "session_id": session_id,
            "tool_request_id": aufruf,
            "werkzeug": WERKZEUG_VOLL,
        });
        let Ok(mut stand) = self.stand.lock() else {
            return fehler_antwort("work plan service not available".into());
        };
        let eingabe_sha256 = plan.as_ref().map(|p| {
            proxy_sandbox::protokoll::Sha256Hex::von_bytes(
                proxy_store::canonical_json(p).as_bytes(),
            )
            .as_str()
            .to_owned()
        });
        if stand.ende {
            let grund = "the PLAN phase of this turn has ended; no further submission";
            let payload = json!({ "goose": goose, "ergebnis": "abgelehnt", "grund": grund,
                                  "eingabe_sha256": eingabe_sha256 });
            let r = self
                .bridge
                .mit_ablage(|a| self.festhalten(a.tm(), &task_id, payload, false));
            return fehler_antwort(match r {
                Some(Ok(())) => format!("Work plan not accepted: {grund}. End your turn."),
                Some(Err(e)) => e,
                None => "event store not available".into(),
            });
        }
        let versuch = stand.ungueltig;
        let r = self.bridge.mit_ablage(|a| {
            match self.vorlegen(a.tm(), &task_id, plan.as_ref(), &goose, versuch) {
                Ok(v) => Ok(Ok(v)),
                Err(Ablehnung::Abgelehnt(grund)) => {
                    let payload = json!({ "goose": goose, "ergebnis": "abgelehnt",
                                          "grund": grund, "eingabe_sha256": eingabe_sha256 });
                    self.festhalten(a.tm(), &task_id, payload, false)?;
                    Ok(Err((grund, None)))
                }
                Err(Ablehnung::Ungueltig(f)) => {
                    let n = versuch + 1;
                    let grenze = n > MAX_UNGUELTIG;
                    let payload = json!({
                        "goose": goose,
                        "ergebnis": "ungueltig",
                        "versuch": n,
                        "fehler": zeilen(&f),
                        "weitere": f.weitere,
                        "eingabe_sha256": eingabe_sha256,
                        "ende": if grenze { json!(TaskState::NeedsReview.as_str()) } else { Value::Null },
                    });
                    self.festhalten(a.tm(), &task_id, payload, grenze)?;
                    Ok(Err((String::new(), Some((f, n, grenze)))))
                }
            }
        });
        match r {
            None => fehler_antwort("event store not available".into()),
            Some(Err(e)) => fehler_antwort(e),
            Some(Ok(Ok(v))) => {
                stand.ende = true;
                Antwort {
                    text: format!(
                        "Work plan submitted as version {} (sha256 {}). A human must approve it \
                         before any step runs. Do not call further tools; end your turn with a \
                         short summary of the plan.",
                        v["version"],
                        v["sha256"].as_str().unwrap_or_default()
                    ),
                    fehler: false,
                }
            }
            Some(Ok(Err((grund, None)))) => {
                fehler_antwort(format!("Work plan not submitted: {grund}."))
            }
            Some(Ok(Err((_, Some((f, n, grenze)))))) => {
                stand.ungueltig = n;
                let mut text = format!(
                    "The work plan is invalid (invalid submission {n}, at most {MAX_UNGUELTIG} \
                     allowed in this turn):\n"
                );
                for z in zeilen(&f) {
                    text.push_str(&format!("- {z}\n"));
                }
                if f.weitere > 0 {
                    text.push_str(&format!("- ({} more errors)\n", f.weitere));
                }
                if grenze {
                    stand.ende = true;
                    text.push_str(
                        "Too many invalid work plans: the task now waits for human review. Do \
                         not call further tools; end your turn.",
                    );
                } else {
                    text.push_str(
                        "Fix these points and call proxy_plan__submit_plan again with the whole \
                         plan.",
                    );
                }
                fehler_antwort(text)
            }
        }
    }
}

/// Angemeldete Plandienste (schwach: endet mit der [`Planung`]).
static DIENSTE: Dienste<dyn Plandienst> = Dienste::neu();

/// Angemeldeter Plandienst eines PLAN-Zuges. Solange er lebt, bedient `proxy_plan` die Sitzung.
pub struct Planung {
    _dienst: Arc<dyn Plandienst>,
}

impl<F: FsCheck + Send + Sync + 'static> Bridge<F> {
    /// Meldet `proxy_plan` bei Goose an (eingebaute Erweiterung, einmal je Prozess) und einen
    /// Plandienst für genau die Sitzung `session_id`; `rollen`: Rollen der Profildatei.
    pub fn planung(&self, session_id: &str, rollen: BTreeSet<String>) -> Planung {
        goose::builtin_extension::register_builtin_extension(ERWEITERUNG, server_starten);
        let dienst: Arc<dyn Plandienst> = Arc::new(Dienst {
            bridge: self.clone(),
            session_id: session_id.to_owned(),
            rollen,
            stand: Mutex::new(Stand::default()),
        });
        DIENSTE.anmelden(&dienst);
        Planung { _dienst: dienst }
    }
}

// ---------------------------------------------------------------------------------------------
// MCP-Server

/// Startet den Server an den Strömen von Goose (`SpawnServerFn`).
pub fn server_starten(lesen: tokio::io::DuplexStream, schreiben: tokio::io::DuplexStream) {
    tokio::spawn(async move {
        if let Ok(laufend) = PlanServer.serve((lesen, schreiben)).await {
            let _ = laufend.waiting().await;
        }
    });
}

/// Der MCP-Server von `proxy_plan` (ohne eigenen Zustand).
#[derive(Debug, Clone, Copy, Default)]
pub struct PlanServer;

fn werkzeug() -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {
            "plan": {
                "type": "object",
                "description": "The work plan in format 1 (see the tool description)."
            }
        },
        "required": ["plan"],
        "additionalProperties": false
    });
    let Value::Object(schema) = schema else {
        unreachable!("Schema ist ein Objekt")
    };
    Tool::new(WERKZEUG, BESCHREIBUNG, schema)
}

impl ServerHandler for PlanServer {
    fn get_info(&self) -> ServerConfig {
        InitializeResult::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(ERWEITERUNG, env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Read the project, then submit the work plan once; a human approves it.",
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
            return Ok(ergebnis(fehler_antwort(format!(
                "unknown tool {}",
                request.name
            ))));
        }
        let mut plan = None;
        for (k, v) in request.arguments.iter().flatten() {
            if k != "plan" {
                return Ok(ergebnis(fehler_antwort(format!(
                    "unexpected argument {k:?}"
                ))));
            }
            plan = Some(v.clone());
        }
        let meta = &context.meta.0 .0;
        let Some(session_id) = meta_text(meta, META_SITZUNG) else {
            return Ok(ergebnis(fehler_antwort(
                "the call carries no session".into(),
            )));
        };
        let aufruf = meta_text(meta, META_AUFRUF).unwrap_or_else(|| "-".into());
        let dienst = match DIENSTE.fuer(&session_id, "work plan") {
            Ok(d) => d,
            Err(g) => return Ok(ergebnis(fehler_antwort(g))),
        };
        // Event Store: eigener Thread (kurz, aber blockierend)
        let antwort =
            tokio::task::spawn_blocking(move || dienst.einreichen(&session_id, &aufruf, plan))
                .await
                .unwrap_or_else(|e| {
                    fehler_antwort(format!("submission stopped unexpectedly: {e}"))
                });
        Ok(ergebnis(antwort))
    }
}

// ---------------------------------------------------------------------------------------------
// PLAN-Zug

/// Ergebnis eines PLAN-Zuges.
#[derive(Debug, Clone)]
pub struct Planergebnis {
    pub wahl: proxy_models::Wahl,
    /// Texte des Modells (sichtbare Antworten).
    pub antworten: Vec<String>,
    /// Notizen an den Benutzer.
    pub notizen: Vec<String>,
    /// Modellaufrufe in diesem Zug.
    pub modell_aufrufe: usize,
    /// Einreichungen in diesem Zug ([`EREIGNIS_EINREICHUNG`], ohne Angaben zu Goose).
    pub einreichungen: Vec<Value>,
    /// Die vorgelegte Einreichung, falls eine vorgelegt wurde.
    pub vorgelegt: Option<Value>,
    /// Zustand des Task nach dem Zug.
    pub zustand: TaskState,
}

/// Nachricht an das Modell zu Beginn eines PLAN-Zuges.
pub fn nachricht(
    task_id: &str,
    rollen: &BTreeSet<String>,
    vorversion: Option<u32>,
    auftrag: &str,
) -> String {
    let rollen = rollen.iter().cloned().collect::<Vec<_>>().join(", ");
    let mut text = format!(
        "{PRAEFIX} Phase PLAN for task {task_id}. In this phase you only read: use the \
         proxy_index and proxy_knowledge tools and tree to understand the project; nothing can \
         be written, built or run. Then submit a work plan with {WERKZEUG_VOLL} (argument plan, \
         format 1, see its description; \"task\" is \"{task_id}\"). Roles for the steps: \
         {rollen}. A human approves the plan before any step runs; after a successful \
         submission, end your turn."
    );
    if let Some(v) = vorversion {
        text.push_str(&format!(
            " A previous version of the work plan exists (version {v}); your plan becomes \
             version {}.",
            v + 1
        ));
    }
    text.push_str("\n\nTask:\n");
    text.push_str(auftrag);
    text
}

/// Führt den Task als System nach `PLANNING` (aus `CREATED` oder `ANALYZING`); in `PLANNING`
/// geschieht nichts.
fn in_planung<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    task_id: &str,
) -> Result<(), String> {
    bridge
        .mit_ablage(|a| {
            let sys = Principal::System;
            a.tm()
                .atomic(|t| {
                    let mut s = t.get(task_id)?.state;
                    for (von, nach) in [
                        (TaskState::Created, TaskState::Analyzing),
                        (TaskState::Analyzing, TaskState::Planning),
                    ] {
                        if s == von {
                            t.transition(
                                task_id,
                                nach,
                                TransitionInput {
                                    reason: "proxy-goose planen: PLAN turn".into(),
                                    ..Default::default()
                                },
                                &sys,
                            )?;
                            s = nach;
                        }
                    }
                    Ok(())
                })
                .map_err(|e| format!("task {task_id} not moved to PLANNING: {e}"))
        })
        .ok_or("event store not available")?
}

/// Ein PLAN-Zug (siehe Modul).
pub async fn planzug<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    zugang: &Modellzugang,
    angaben: &Zugangaben,
) -> Result<Planergebnis, String> {
    let sitzung = sitzung_pruefen_als(bridge, angaben, Zugart::Plan).await?;
    let rollen: BTreeSet<String> = zugang.profile().routing().rollen.keys().cloned().collect();
    let vorversion = bridge
        .mit_ablage(|a| a.tm().work_plan(&angaben.task_id))
        .ok_or("event store not available")?
        .map_err(|e| e.to_string())?
        .map(|w| w.version);
    in_planung(bridge, &angaben.task_id)?;
    let _planung = bridge.planung(&angaben.session_id, rollen.clone());
    let roh = goose_zug(
        bridge,
        zugang,
        angaben,
        &sitzung,
        Zugteile {
            erweiterungen: erweiterungen(),
            nachricht: nachricht(&angaben.task_id, &rollen, vorversion, &angaben.auftrag),
            broker: None,
        },
    )
    .await?;
    let einreichungen: Vec<Value> =
        ereignisse_seit(bridge, &angaben.task_id, EREIGNIS_EINREICHUNG, roh.beginn)?
            .into_iter()
            .map(|mut e| {
                if let Some(o) = e.as_object_mut() {
                    o.remove("goose");
                }
                e
            })
            .collect();
    let vorgelegt = einreichungen
        .iter()
        .find(|e| e["ergebnis"] == "vorgelegt")
        .cloned();
    let modell_aufrufe =
        ereignisse_seit(bridge, &angaben.task_id, EREIGNIS_AUFRUF, roh.beginn)?.len();
    if let Some(f) = roh.fehler {
        if vorgelegt.is_none() {
            return Err(format!("turn failed: {f}"));
        }
    }
    Ok(Planergebnis {
        wahl: roh.wahl,
        antworten: roh.antworten,
        notizen: roh.notizen,
        modell_aufrufe,
        einreichungen,
        vorgelegt,
        zustand: zustand(bridge, &angaben.task_id)?,
    })
}

/// Ergebnis als JSON für die Befehlszeile.
pub fn als_json(task_id: &str, e: &Planergebnis) -> Value {
    json!({
        "task_id": task_id,
        "wahl": wahl_json(&e.wahl),
        "antworten": e.antworten,
        "notizen": e.notizen,
        "modell_aufrufe": e.modell_aufrufe,
        "einreichungen": e.einreichungen,
        "arbeitsplan": e.vorgelegt,
        "zustand": e.zustand.as_str(),
    })
}
