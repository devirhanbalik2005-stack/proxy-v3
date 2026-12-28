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
//! - **Einreichen:** `proxy_plan__submit_plan` bringt den Plan in Form ([`crate::planform`]: Kennungen,
//!   erledigte Schritte, fehlende Felder), prüft ihn mit `proxy_plan::pruefen` (Rollen aus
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
//!
//! AP 4.I, I-V7: Im Schritt-Zug ([`crate::ablauf`]) bietet `proxy_plan` nur
//! `request_replan` ([`erweiterung_schritt`], Dienst über [`Bridge::planaenderung`]): Das Modell
//! verlangt mit einem Grund eine neue Version des Plans ([`crate::planaenderung::aendern`]). Im
//! PLAN-Zug gibt es dieses Werkzeug nicht, im Schritt-Zug kein `submit_plan`; unabhängig davon
//! sperrt die Phasen-Invariante `request_replan` außerhalb von `RUNNING`. Hält eine Planänderung
//! die Ausführung an, zeigt der nächste PLAN-Zug den Grund und die vorige Version mit dem Stand
//! ihrer Schritte als Daten ([`nachricht`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use goose::agents::ExtensionConfig;
use proxy_plan::{Belegung, Fehlerliste, Plan};
use proxy_policy::fs::FsCheck;
use proxy_tasks::{Principal, TaskManager, TaskState, TransitionInput};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, Implementation, InitializeResult, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde_json::{json, Map, Value};

use crate::arbeitsplan::{self, zeilen, Ablehnung, Art, Auftrag, Ruecknahme};
use crate::modell::{Modellzugang, EREIGNIS_AUFRUF};
use crate::planaenderung::{Anlass, Quelle};
use crate::planform::MAX_OFFEN;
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
/// Werkzeug im Schritt-Zug: Planänderung verlangen (AP 4.I, I-V7).
pub const WERKZEUG_NEU: &str = "request_replan";
/// Name von [`WERKZEUG_NEU`], wie Goose es dem Modell zeigt und an die Inspectors gibt.
pub const WERKZEUG_NEU_VOLL: &str = "proxy_plan__request_replan";
/// Ereignis einer Einreichung (`ergebnis`: `vorgelegt`, `ungueltig`, `abgelehnt`).
pub const EREIGNIS_EINREICHUNG: &str = "goose.plan_einreichung";
/// Höchstens so viele ungültige Einreichungen je PLAN-Zug; bei der nächsten geht der Task nach
/// `NEEDS_REVIEW` (Annahme des Plans, I-V4).
pub const MAX_UNGUELTIG: u32 = 3;
/// Anfang der Nachricht des PLAN-Zuges an das Modell.
pub const PRAEFIX: &str = "[proxy plan]";

const BESCHREIBUNG: &str = "Submit the work plan of this task (phase PLAN). Argument plan: a \
JSON object {\"ziel\": <goal>, \"schritte\": [{\"titel\": <title>, \"beschreibung\": <what to do>, \
\"dateien\": [<files this step creates or changes>], \"kriterien\": [<acceptance criteria>], \
\"rolle\": <role, optional>}]} with 1 to 4 steps, run in this order. Give only work that is still \
open: the proxy names the steps and keeps the finished ones. Every step changes files and ends \
with a passed build and passed tests, so there is no step that only reads, analyses, tests or \
checks. The proxy checks the plan and answers with every error and its location; a valid plan \
goes to a human for approval. Nothing is changed, built or run before the approval. The plan \
grants no rights: it has no fields for commands, tools, models or permissions.";

const BESCHREIBUNG_NEU: &str = "Request a new version of the approved work plan (only while a \
step runs). Use it when the plan cannot work as approved, instead of doing something else than \
the step. Argument reason: why the plan must change (text, at most 2000 characters). The proxy \
stops the step and the workflow, withdraws the approval and starts a new PLAN phase; completed \
steps stay completed. A human approves the new plan before any step runs.";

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

/// Konfiguration von `proxy_plan` für den Schritt-Zug: nur [`WERKZEUG_NEU`] (AP 4.I, I-V7).
pub fn erweiterung_schritt() -> ExtensionConfig {
    ExtensionConfig::Builtin {
        name: ERWEITERUNG.to_owned(),
        display_name: Some("Proxy work plan".to_owned()),
        description: "Request a new version of the approved work plan".to_owned(),
        timeout: None,
        bundled: None,
        available_tools: vec![WERKZEUG_NEU.to_owned()],
    }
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

/// Dienst hinter `proxy_plan` für die Sitzung eines PLAN-Zuges oder eines Schritt-Zuges.
trait Plandienst: Sitzungsdienst {
    fn einreichen(&self, session_id: &str, aufruf: &str, plan: Option<Value>) -> Antwort;
    /// `request_replan` (AP 4.I, I-V7); `grund`: das Argument `reason`.
    fn neu_planen(&self, session_id: &str, aufruf: &str, grund: Option<Value>) -> Antwort;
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

    fn ort(&self, session_id: &str) -> Option<crate::spur::Ort> {
        self.bridge.innen.orte.ort(session_id)
    }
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

impl<F: FsCheck + Send + Sync + 'static> Dienst<F> {
    /// Prüft die Einreichung und legt sie vor (eine Transaktion: Vorlage, Freigabeanfrage,
    /// Übergang, Ereignis der Einreichung).
    fn vorlegen(
        &self,
        tm: &mut TaskManager,
        task_id: &str,
        plan: Option<&Value>,
        ordner: &std::path::Path,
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
        let (neu, geordnet) =
            arbeitsplan::vorbereiten_geordnet(tm, task_id, plan, &self.rollen, ordner)?;
        let mut angaben = Map::new();
        angaben.insert("goose".into(), goose.clone());
        angaben.insert("versuch".into(), json!(versuch));
        angaben.insert("geordnet".into(), geordnet);
        arbeitsplan::vorlegen(tm, task_id, &neu, angaben, false).map_err(Ablehnung::Abgelehnt)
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
        let (task_id, ordner) = (sitzung.task_id, sitzung.arbeitsordner);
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
            match self.vorlegen(a.tm(), &task_id, plan.as_ref(), &ordner, &goose, versuch) {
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

    fn neu_planen(&self, _session_id: &str, _aufruf: &str, _grund: Option<Value>) -> Antwort {
        fehler_antwort(format!(
            "{WERKZEUG_NEU_VOLL} is only available while a step of an approved work plan runs; \
             in phase PLAN submit the plan with {WERKZEUG_VOLL}"
        ))
    }
}

/// Dienst hinter `proxy_plan` für die Sitzung eines Schritt-Zuges (AP 4.I, I-V7): nur
/// `request_replan`, nur für genau diesen Schritt-Task, höchstens einmal je Zug.
struct Schrittdienst<F: FsCheck> {
    bridge: Bridge<F>,
    session_id: String,
    workflow: String,
    schritt: String,
    /// Die Planänderung dieses Zuges ist festgehalten.
    ende: Mutex<bool>,
    /// AP 4.I-b, I-V12: nach festgehaltener Planänderung (bricht die Züge der anderen Stränge ab).
    danach: Option<Box<dyn Fn() + Send + Sync>>,
}

impl<F: FsCheck + Send + Sync + 'static> Sitzungsdienst for Schrittdienst<F> {
    fn kennt(&self, session_id: &str) -> bool {
        session_id == self.session_id && self.bridge.innen.sitzung(session_id).is_some()
    }

    fn ort(&self, session_id: &str) -> Option<crate::spur::Ort> {
        self.bridge.innen.orte.ort(session_id)
    }
}

impl<F: FsCheck + Send + Sync + 'static> Plandienst for Schrittdienst<F> {
    fn einreichen(&self, _session_id: &str, _aufruf: &str, _plan: Option<Value>) -> Antwort {
        fehler_antwort(format!(
            "{WERKZEUG_VOLL} is only available in phase PLAN; while a step runs, request a new \
             plan version with {WERKZEUG_NEU_VOLL}"
        ))
    }

    fn neu_planen(&self, session_id: &str, aufruf: &str, grund: Option<Value>) -> Antwort {
        let Some(sitzung) = self.bridge.innen.sitzung(session_id) else {
            return fehler_antwort("this session is not linked to a proxy task".into());
        };
        let erwartet = proxy_plan::schritt_task_id(&self.workflow, &self.schritt);
        if sitzung.task_id != erwartet {
            return fehler_antwort(format!(
                "this session belongs to task {}, not to step task {erwartet}",
                sitzung.task_id
            ));
        }
        let Ok(mut ende) = self.ende.lock() else {
            return fehler_antwort("work plan service not available".into());
        };
        if *ende {
            return fehler_antwort(
                "the plan change of this turn is already recorded; end your turn".into(),
            );
        }
        let grund = match grund {
            Some(Value::String(g)) => g,
            Some(_) => return fehler_antwort("argument reason: expected a text".into()),
            None => return fehler_antwort("argument reason is required".into()),
        };
        if let Err(g) = crate::planaenderung::grund_pruefen(&grund) {
            return fehler_antwort(format!("Plan change not requested: {g}."));
        }
        let quelle = crate::planaenderung::Quelle::Modell {
            session_id: session_id.to_owned(),
            aufruf: aufruf.to_owned(),
            schritt: self.schritt.clone(),
        };
        let r = self
            .bridge
            .mit_ablage(|a| crate::planaenderung::aendern(a.tm(), &self.workflow, &quelle, &grund));
        match r {
            None => fehler_antwort("event store not available".into()),
            Some(Err(e)) => fehler_antwort(format!("Plan change not requested: {e}.")),
            Some(Ok(_)) => {
                *ende = true;
                if let Some(f) = &self.danach {
                    f();
                }
                Antwort {
                    text: format!(
                        "Plan change recorded. Step {} is cancelled, the approval of the work \
                         plan is withdrawn and the workflow returns to phase PLAN; completed \
                         steps stay completed. A human approves the new plan before any step \
                         runs. Do not call further tools; end your turn with a short summary.",
                        self.schritt
                    ),
                    fehler: false,
                }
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

    /// AP 4.I, I-V7: meldet `proxy_plan` an (wie [`Self::planung`]) und einen Dienst für den
    /// Schritt-Zug der Sitzung `session_id` (Schritt `schritt` des Workflow `workflow`): nur
    /// `request_replan`.
    pub fn planaenderung(&self, session_id: &str, workflow: &str, schritt: &str) -> Planung {
        self.planaenderung_mit(session_id, workflow, schritt, None)
    }

    /// AP 4.I-b, I-V12: wie [`Self::planaenderung`]; `danach` läuft, sobald die Planänderung
    /// festgehalten ist (der Koordinator bricht damit die Züge der übrigen Stränge ab).
    pub(crate) fn planaenderung_mit(
        &self,
        session_id: &str,
        workflow: &str,
        schritt: &str,
        danach: Option<Box<dyn Fn() + Send + Sync>>,
    ) -> Planung {
        goose::builtin_extension::register_builtin_extension(ERWEITERUNG, server_starten);
        let dienst: Arc<dyn Plandienst> = Arc::new(Schrittdienst {
            bridge: self.clone(),
            session_id: session_id.to_owned(),
            workflow: workflow.to_owned(),
            schritt: schritt.to_owned(),
            ende: Mutex::new(false),
            danach,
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

fn werkzeug_neu() -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {
            "reason": {
                "type": "string",
                "description": "Why the approved work plan must change."
            }
        },
        "required": ["reason"],
        "additionalProperties": false
    });
    let Value::Object(schema) = schema else {
        unreachable!("Schema ist ein Objekt")
    };
    Tool::new(WERKZEUG_NEU, BESCHREIBUNG_NEU, schema)
}

/// Das Schema des Arbeitsplans, Feld für Feld (ADR-040). Es muss jedes Feld nennen: Goose ergänzt
/// ein Objekt ohne Felder um `"properties": {}`, und `llama-server` baut daraus eine Grammatik, die
/// nur `{}` zulässt. Es hilft dem Modell beim Schreiben; was gilt, prüft allein
/// [`proxy_plan::pruefen`]. Längen stehen deshalb nur in den Beschreibungen. Was der Proxy selbst
/// setzt ([`crate::planform`]), steht nicht darin: `format`, `task`, Kennungen, Reihenfolge.
fn plan_schema() -> Value {
    let text = |beschreibung: String| json!({ "type": "string", "description": beschreibung });
    let liste = |min: usize, max: usize, beschreibung: &str| {
        json!({
            "type": "array",
            "items": { "type": "string" },
            "minItems": min,
            "maxItems": max,
            "description": beschreibung
        })
    };
    let schritt = json!({
        "type": "object",
        "properties": {
            "titel": text(format!("Title, at most {} characters.", proxy_plan::MAX_TITEL)),
            "beschreibung": text(format!(
                "What to do in this step, at most {} characters.",
                proxy_plan::MAX_BESCHREIBUNG
            )),
            "dateien": liste(
                1,
                proxy_plan::MAX_DATEIEN,
                "Files this step creates or changes, relative paths."
            ),
            "kriterien": liste(0, proxy_plan::MAX_KRITERIEN, "Acceptance criteria."),
            "rolle": text("Role that does the step; leave it out if unsure.".to_owned())
        },
        "required": ["titel", "beschreibung", "dateien", "kriterien"],
        "additionalProperties": false
    });
    json!({
        "type": "object",
        "description": "The work plan (see the tool description).",
        "properties": {
            "ziel": text(format!("Goal, at most {} characters.", proxy_plan::MAX_ZIEL)),
            "schritte": {
                "type": "array",
                "items": schritt,
                "minItems": 1,
                "maxItems": MAX_OFFEN,
                "description": "The open steps in order."
            }
        },
        "required": ["ziel", "schritte"],
        "additionalProperties": false
    })
}

fn werkzeug() -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {
            "plan": plan_schema()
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
        Ok(ListToolsResult::with_all_items(vec![
            werkzeug(),
            werkzeug_neu(),
        ]))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        match name {
            WERKZEUG => Some(werkzeug()),
            WERKZEUG_NEU => Some(werkzeug_neu()),
            _ => None,
        }
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let neu = match request.name.as_ref() {
            WERKZEUG => false,
            WERKZEUG_NEU => true,
            name => return Ok(ergebnis(fehler_antwort(format!("unknown tool {name}")))),
        };
        let erlaubt = if neu { "reason" } else { "plan" };
        let mut wert = None;
        for (k, v) in request.arguments.iter().flatten() {
            if k != erlaubt {
                return Ok(ergebnis(fehler_antwort(format!(
                    "unexpected argument {k:?}"
                ))));
            }
            wert = Some(v.clone());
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
        let ort = dienst.ort(&session_id);
        let antwort = tokio::task::spawn_blocking(move || {
            let schritt = proxy_diagnostics::Schritt::neu("planung", "call_tool", "werkzeug.plan")
                .wert("werkzeug", if neu { WERKZEUG_NEU } else { WERKZEUG });
            crate::spur::werkzeug(
                ort,
                &aufruf,
                schritt,
                || {
                    if neu {
                        dienst.neu_planen(&session_id, &aufruf, wert)
                    } else {
                        dienst.einreichen(&session_id, &aufruf, wert)
                    }
                },
                |a| a.fehler,
            )
        })
        .await
        .unwrap_or_else(|e| fehler_antwort(format!("request stopped unexpectedly: {e}")));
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

/// Die vorige Version für den PLAN-Zug (AP 4.I, I-V7): der zuletzt vorgelegte Plan und die
/// Belegung seiner Schritte durch Schritt-Tasks ([`arbeitsplan::vorstand`]).
#[derive(Debug, Clone)]
pub struct Vorversion {
    pub plan: Plan,
    pub belegung: BTreeMap<String, Belegung>,
}

/// Grund als Daten: jede Zeile mit `| `.
fn als_daten(text: &mut String, inhalt: &str) {
    for zeile in inhalt.lines() {
        text.push_str("\n| ");
        text.push_str(zeile);
    }
}

/// Nachricht an das Modell zu Beginn eines PLAN-Zuges. Hat ein Mensch die vorige Version
/// abgelehnt oder zurückgezogen, steht sein Grund als Daten darin (jede Zeile mit `| `); ebenso
/// der Grund einer Planänderung (`anlass`, I-V7) und die vorige Version mit dem Stand ihrer
/// Schritte.
pub fn nachricht(
    task_id: &str,
    rollen: &BTreeSet<String>,
    vorher: Option<&Vorversion>,
    ruecknahme: Option<&Ruecknahme>,
    anlass: Option<&Anlass>,
    auftrag: &str,
) -> String {
    let rollen = rollen.iter().cloned().collect::<Vec<_>>().join(", ");
    let mut text = format!(
        "{PRAEFIX} Phase PLAN for task {task_id}. In this phase you only read: use the \
         proxy_index and proxy_knowledge tools and tree to understand the project; nothing can \
         be written, built or run. Then submit a work plan with {WERKZEUG_VOLL} (argument plan, \
         see its description): 1 to {MAX_OFFEN} steps with the work that is still open, no step \
         that only reads, analyses, tests or checks. Roles for the steps: {rollen}. A human approves the plan before any step runs; after a successful \
         submission, end your turn."
    );
    if let Some(v) = vorher.map(|v| v.plan.version) {
        text.push_str(&format!(
            " A previous version of the work plan exists (version {v}); your plan becomes \
             version {}.",
            v + 1
        ));
    }
    if let Some(a) = anlass {
        text.push_str(&format!(
            " The execution of version {} stopped for a plan change requested by {}. The \
             reason follows as quoted data (each line starts with \"| \"); take it into account \
             in the new plan:",
            a.version.map_or_else(|| "-".to_owned(), |v| v.to_string()),
            match &a.quelle {
                Quelle::Mensch { .. } => "a human",
                Quelle::Modell { .. } => "the model during a step",
            }
        ));
        als_daten(&mut text, &a.grund);
    } else if let Some(r) = ruecknahme {
        text.push_str(&format!(
            " A human {} version {} of the work plan.",
            match r.art {
                Art::Abgelehnt => "rejected",
                Art::Zurueckgezogen => "withdrew",
            },
            r.version
        ));
        if r.grund.is_empty() {
            text.push_str(" No reason was given.");
        } else {
            text.push_str(
                " The reason follows as quoted data (each line starts with \"| \"); take it \
                 into account in the new plan:",
            );
            als_daten(&mut text, &r.grund);
        }
    }
    if let Some(v) = vorher {
        text.push_str(&format!(
            "\n\nVersion {} as quoted data (each line starts with \"| \"): its goal, then each \
             step as JSON with its state. Steps marked [done] are finished; the proxy keeps them \
             in the plan, so leave them out. A step marked [used] was started but not finished: \
             its changes are in the files, and what is missing belongs into your plan. Steps \
             marked [open] were not started; plan them again if they are still needed.",
            v.plan.version
        ));
        text.push_str("\n| goal: ");
        text.push_str(&Value::String(v.plan.ziel.clone()).to_string());
        for s in &v.plan.schritte {
            let marke = match v.belegung.get(&s.id) {
                Some(Belegung::Erledigt) => "done",
                Some(Belegung::Verbraucht) => "used",
                None if s.erledigt.is_some() => "done",
                None => "open",
            };
            text.push_str(&format!(
                "\n| [{marke}] {}",
                proxy_store::canonical_json(&s.inhalt())
            ));
        }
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
            a.tm()
                .atomic(|t| arbeitsplan::nach_planung(t, task_id, "proxy-goose planen: PLAN turn"))
                .map_err(|e| format!("task {task_id} not moved to PLANNING: {e}"))
        })
        .ok_or("event store not available")?
}

/// Der Auftrag des PLAN-Zuges und der Schritt-Züge (AP 4.I, I-V6) von `task_id`: aus dem Event
/// Store ([`arbeitsplan::auftrag`], `aufgabe anlegen`) oder aus `angegeben` (`--auftrag`, leer:
/// nicht angegeben), nie aus beiden.
pub(crate) fn auftrag_fuer(
    gespeichert: Option<Auftrag>,
    task_id: &str,
    angegeben: &str,
) -> Result<String, String> {
    match (gespeichert, angegeben.is_empty()) {
        (Some(a), true) => Ok(a.text),
        (None, false) => Ok(angegeben.to_owned()),
        (Some(_), false) => Err(format!(
            "task {task_id} has an assignment from `proxy-goose aufgabe anlegen`; omit --auftrag"
        )),
        (None, true) => Err(format!(
            "task {task_id} has no assignment: create the task with `proxy-goose aufgabe anlegen` \
             or give --auftrag"
        )),
    }
}

/// Ein PLAN-Zug (siehe Modul).
pub async fn planzug<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    zugang: &Modellzugang,
    angaben: &Zugangaben,
) -> Result<Planergebnis, String> {
    let sitzung = sitzung_pruefen_als(bridge, angaben, Zugart::Plan).await?;
    let rollen: BTreeSet<String> = zugang.profile().routing().rollen.keys().cloned().collect();
    let (vorher, ruecknahme, anlass, gespeichert, projekt) = bridge
        .mit_ablage(|a| -> Result<_, String> {
            let tm = a.tm();
            let vorher = match tm.work_plan(&angaben.task_id).map_err(|e| e.to_string())? {
                None => None,
                Some(w) => Some(Vorversion {
                    plan: w.plan,
                    belegung: arbeitsplan::vorstand(tm, &angaben.task_id)?,
                }),
            };
            Ok((
                vorher,
                arbeitsplan::ruecknahme(tm, &angaben.task_id)?,
                crate::planaenderung::anlass(tm, &angaben.task_id)?,
                arbeitsplan::auftrag(tm, &angaben.task_id)?,
                crate::projekt::ausgangslage(tm, &angaben.task_id)?.is_some(),
            ))
        })
        .ok_or("event store not available")??;
    let auftrag = auftrag_fuer(gespeichert, &angaben.task_id, &angaben.auftrag)?;
    let mut nachricht = nachricht(
        &angaben.task_id,
        &rollen,
        vorher.as_ref(),
        ruecknahme.as_ref(),
        anlass.as_ref(),
        &auftrag,
    );
    if projekt {
        nachricht.push_str("\n\n");
        nachricht.push_str(crate::projekt::AUFBAU);
    }
    crate::spur::auftrag("planung", &auftrag, &nachricht);
    in_planung(bridge, &angaben.task_id)?;
    let _planung = bridge.planung(&angaben.session_id, rollen.clone());
    let roh = goose_zug(
        bridge,
        zugang,
        angaben,
        &sitzung,
        Zugteile {
            art: Zugart::Plan,
            erweiterungen: erweiterungen(),
            nachricht,
            pruefung: crate::zug::Pruefquelle::Keine,
            plan: None,
            wahl: None,
            abbruch: None,
            steuerung: Default::default(),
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
