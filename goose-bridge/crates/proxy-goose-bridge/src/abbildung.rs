//! Abbildung eines Goose-Werkzeugaufrufs auf Aktionen von `proxy-policy`.
//!
//! Jeder Aufruf wird zur Aktion `mcp` mit dem Werkzeugnamen. Die Datei-Werkzeuge
//! der Goose-Erweiterung `developer` (Stand `9cb35ed`: `write`, `edit`, `tree`,
//! `read_image`) bekommen zusätzlich eine Aktion `write` bzw. `read` mit dem
//! Pfad, den Goose selbst verwenden würde (relativ zum Arbeitsordner der
//! Sitzung, wie `developer::edit::resolve_path`). Erlaubt ist ein Aufruf nur,
//! wenn **alle** Aktionen erlaubt sind.
//!
//! `analyze` (Plattform-Erweiterung `analyze`) bekommt ebenso eine Aktion
//! `read` mit dem Pfad.
//!
//! `proxy_verify__build` (AP 4.E V-4, [`crate::pruefung`]) bekommt eine Aktion
//! `read` auf den Arbeitsordner der Sitzung: das Werkzeug liest die Dateien des
//! Rezepts dort (jede Datei prüft es beim Lesen noch einmal einzeln).
//!
//! Die Werkzeuge von `proxy_index` (AP 4.F, [`crate::lesewerkzeuge`]: `read`,
//! `search`, `symbols`, `includes`, `callers`) und `proxy_knowledge__check_usage`
//! bekommen eine Aktion `read` mit dem Pfad, wie das Werkzeug ihn auflöst
//! ([`proxy_index::Arbeitsordner::aufloesen`]: relativ zum Arbeitsordner, führender
//! Trenner relativ gelesen); `search`, `symbols` und `callers` ohne Pfad: der
//! Arbeitsordner. Lässt sich der Pfad nicht auflösen (`..`, außerhalb), gilt der
//! Arbeitsordner: das Werkzeug lehnt den Pfad dann selbst ab und liest nichts. Die
//! übrigen Werkzeuge von `proxy_knowledge` lesen keine Dateien des Projekts und
//! bekommen nur die Aktion `mcp`.
//!
//! `proxy_index__artifact` (AP 4.H, H-V6, [`crate::artefakte`]) bekommt nur die
//! Aktion `mcp`: Es liest keine Datei des Projekts, sondern ein Artefakt des eigenen
//! Task aus der Ablage im Ordner des Event Store, benannt nur mit SHA-256 (kein
//! Pfad). Ohne erlaubende Regel für das Werkzeug wird es abgelehnt.
//!
//! `proxy_verify__start` (ADR-041, [`crate::start`]) bekommt dieselben Aktionen wie `build`, aber nur in
//! `RUNNING`.
//!
//! `proxy_files__delete` (ADR-041, [`crate::dateien`]) bekommt eine Aktion `write` mit dem Pfad im
//! Arbeitsordner. Ein Pfad außerhalb, der Ordner selbst und jeder Zustand außer `RUNNING` sind ohne
//! Regelprüfung gesperrt. Ob das Modell die Datei selbst angelegt hat, prüft das Werkzeug.
//!
//! Unabhängig von jeder Regel gesperrt ([`werkzeugregel`]):
//! - Invarianten der Bridge:
//!   - `shell` (auch mit Erweiterungspräfix): Prozessstarts für Projektcode
//!     laufen nur über den Broker (ADR-012, Architektur Abschnitt 1.4). Nur der volle Name
//!     `proxy_shell__shell` ist die Shell des Brokers (ADR-049, [`crate::shell`]); der Inspector
//!     lässt sie nur in der Arbeitskopie eines Auftrags und nur als einzigen Aufruf einer Antwort zu;
//!   - `execute_javascript` (Code-Modus): ruft andere Werkzeuge innerhalb von
//!     Goose auf, an den Inspectors vorbei;
//!   - `read_image` mit einer URL statt eines Pfades (Netzzugriff);
//!   - `manage_extensions` (Erweiterungsverwaltung): aktiviert Erweiterungen,
//!     darunter Stdio-Server mit eigenem Prozess (Abnahme 4.C, 11.12.2026);
//!   - `manage_schedule` (Zeitplaner): legt Aufträge an, die außerhalb des
//!     Task und seiner Sitzung laufen (Abnahme 4.C, 11.12.2026);
//!   - `load_skill` (Skill-System von Goose): lädt Skill-Inhalte und deren
//!     Zusatzdateien außerhalb der Pfadregeln (Entscheidung 15.12.2026, S-1 bis
//!     S-3). Die Bridge lässt das Skill-System schon ganz weg (P-C,
//!     `Bridge::dienste`); die Invariante sperrt das Werkzeug zusätzlich, auch
//!     gegen eine Regel, die es erlauben würde.
//!   - die Werkzeuge der Goose-Erweiterungen `memory` und `chatrecall` (AP 4.J-b,
//!     F-M7, Freigabe 22.12.2026): `remember_memory`, `retrieve_memories`,
//!     `remove_memory_category`, `remove_specific_memory`, `chatrecall` und alles
//!     mit dem Präfix `memory__`. Sie schrieben oder läsen dauerhaftes Wissen am
//!     Nachweis vorbei ([`crate::gedaechtnis`]). Die Erweiterungen lädt kein Zug;
//!     die Invariante sperrt sie auch gegen eine Regel wie `categories = ["mcp"]`
//!     ohne `tools`. `proxy_knowledge__memory` ist davon nicht betroffen.
//! - Werkzeugregeln aus den K1-Fehlbedienungen (IK-5, Analyse 4.C-1 M-03, M-05):
//!   - `read_image` auf Dateien, die keine Bilder sind (K1: 34 Aufrufe);
//!   - `analyze` auf C/C++-Dateien, die Goose `9cb35ed` nicht kennt (K1: 41 Fehler).
//!
//! - Phasen-Invariante (AP 4.I, I-V4, D-I5, [`phasenregel`]): Ist der Task in
//!   `PLANNING`, sind nur die lesenden Werkzeuge des PLAN-Zuges zulässig
//!   ([`crate::planung::plan_werkzeug`]: `proxy_index__*`, `proxy_knowledge__*`,
//!   `tree`, `proxy_plan__submit_plan`); in `AWAITING_APPROVAL` und `NEEDS_REVIEW`
//!   (Plan eingereicht oder zu viele ungültige Pläne) gar keines;
//!   `proxy_plan__submit_plan` nur in `PLANNING`; `proxy_plan__request_replan`
//!   nur in `RUNNING` (AP 4.I, I-V7). Die Richtlinie entscheidet über die
//!   zulässigen Werkzeuge zusätzlich wie bisher.
//!
//! Zu jeder der Sperren außer der Phasen-Invariante gibt es einen Hinweis an das Modell
//! ([`Werkzeugregel::hinweis`]), den [`crate::hinweis::HinweisOperation`]
//! nach der Ablehnung einspielt.

use std::path::{Path, PathBuf};

use proxy_policy::{Action, Category};
use proxy_tasks::Principal;
use serde_json::{Map, Value};

/// Was die Bridge über eine Goose-Sitzung weiß (G-3: dauerhaft verknüpft).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sitzung {
    /// Task im Event Store, zu dem die Sitzung gehört.
    pub task_id: String,
    /// Rolle des Agenten (`Principal::Agent`), etwa `coder`.
    pub rolle: String,
    /// Projekt für Regeln mit `projects`.
    pub projekt: Option<String>,
    /// Arbeitsordner der Goose-Sitzung (`Session::working_dir`).
    pub arbeitsordner: PathBuf,
}

/// Ergebnis der Abbildung.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Ohne Regelprüfung abgelehnt (Invariante oder unbrauchbare Argumente).
    Gesperrt(String),
    /// Diese Aktionen prüft die Policy; alle müssen erlaubt sein.
    Aktionen(Vec<Action>),
}

/// Name ohne Erweiterungspräfix (`developer__shell` -> `shell`).
fn basisname(name: &str) -> &str {
    name.rsplit("__").next().unwrap_or(name)
}

/// Datei-Werkzeug der Erweiterungen `developer` und `analyze` (beide ohne
/// Präfix, im Code-Modus mit): Kategorie und Argument mit dem Pfad. `edit` braucht dazu das Recht
/// zum Lesen ([`planen`]).
fn datei_werkzeug(name: &str) -> Option<(Category, &'static str)> {
    let basis = basisname(name);
    let erweiterung = match basis {
        "write" | "edit" | "tree" | "read_image" => "developer",
        "analyze" => "analyze",
        _ => return None,
    };
    if name != basis && name != format!("{erweiterung}__{basis}") {
        return None;
    }
    Some(match basis {
        "write" | "edit" => (Category::Write, "path"),
        "read_image" => (Category::Read, "source"),
        _ => (Category::Read, "path"),
    })
}

/// Ist das `tree` der Erweiterung `developer`?
pub(crate) fn ist_tree(name: &str) -> bool {
    datei_werkzeug(name).is_some() && basisname(name) == "tree"
}

/// Ändert dieses Werkzeug Dateien (`write` und `edit` von Goose, `proxy_files__delete`)?
pub(crate) fn schreibt(name: &str) -> bool {
    name == crate::dateien::LOESCHEN_VOLL
        || datei_werkzeug(name).is_some_and(|(k, _)| k == Category::Write)
}

/// Bildformate, die `read_image` liest (`developer/image.rs`: png, jpeg, gif, webp).
const BILDER: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];
/// C und C++: kennt `analyze` in `9cb35ed` nicht (`analyze/languages.rs`).
const C_UND_CPP: [&str; 15] = [
    "c", "h", "cc", "cp", "cpp", "cxx", "c++", "hh", "hpp", "hxx", "h++", "inl", "ipp", "tcc",
    "tpp",
];

const HINWEIS_SHELL: &str = "The shell tool is not available in this session: the proxy \
policy blocks it, so every further shell call is denied as well. Work with the other tools \
in your tool list: read files with proxy_index__read, find text with proxy_index__search and \
C/C++ functions and types with proxy_index__symbols, change files with edit or write, build and \
test with proxy_verify__build, if these tools are in your tool list.";
const HINWEIS_CODE_MODUS: &str = "execute_javascript is not available in this session: the \
proxy policy blocks it. Call the tools directly instead.";
const HINWEIS_ERWEITERUNGEN: &str = "manage_extensions is not available in this session: the \
proxy policy blocks it, extensions cannot be enabled or disabled here. Work with the tools \
in your tool list.";
const HINWEIS_ZEITPLAN: &str = "manage_schedule is not available in this session: the proxy \
policy blocks it, no scheduled jobs can be created. Finish the task within this session.";
const HINWEIS_SKILLS: &str = "load_skill is not available in this session: the proxy \
policy blocks it, skills cannot be loaded here. Work with the tools in your tool list.";
const HINWEIS_MEMORY: &str = "The memory tools of Goose are not available in this session: the \
proxy policy blocks them, nothing can be stored or recalled with them. Finish the task with the \
tools in your tool list.";
const HINWEIS_URL: &str = "read_image cannot load URLs in this session: network access is \
blocked. Only image files inside the working directory can be read.";

/// Gesperrter Aufruf mit Grund (Event Store) und Hinweis an das Modell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Werkzeugregel {
    /// Grund der Ablehnung, wie er im Event Store steht.
    pub grund: String,
    /// Hinweis für das Modell (Englisch, wie die Werkzeugtexte von Goose).
    pub hinweis: String,
}

impl Werkzeugregel {
    fn neu(grund: impl Into<String>, hinweis: impl Into<String>) -> Self {
        Werkzeugregel {
            grund: grund.into(),
            hinweis: hinweis.into(),
        }
    }
}

/// Dateiname für einen Hinweis: nur der letzte Teil, nur sichtbare Zeichen, kurz.
fn dateiname(roh: &str) -> String {
    let name = roh
        .rsplit(['/', '\\'])
        .find(|t| !t.is_empty())
        .unwrap_or(roh);
    let sauber: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
    if sauber.is_empty() {
        "(no name)".to_owned()
    } else {
        sauber
    }
}

/// Endung in Kleinbuchstaben (ohne Punkt), falls vorhanden.
fn endung(roh: &str) -> Option<String> {
    let name = dateiname(roh);
    let (stamm, endung) = name.rsplit_once('.')?;
    (!stamm.is_empty() && !endung.is_empty()).then(|| endung.to_ascii_lowercase())
}

/// Grund der Sperre der Memory-Werkzeuge von Goose (AP 4.J-b, F-M7).
pub const GRUND_MEMORY: &str =
    "invariant: Goose-Werkzeuge memory und chatrecall sind in Proxy-Sitzungen gesperrt";

/// Werkzeuge der Goose-Erweiterungen `memory` und `chatrecall` (Stand `9cb35ed`), mit jedem
/// Präfix, und alles unter dem Präfix `memory__`.
fn goose_memory(name: &str, basis: &str) -> bool {
    const WERKZEUGE: [&str; 5] = [
        "remember_memory",
        "retrieve_memories",
        "remove_memory_category",
        "remove_specific_memory",
        "chatrecall",
    ];
    WERKZEUGE.iter().any(|w| basis.eq_ignore_ascii_case(w))
        || name
            .split_once("__")
            .is_some_and(|(p, _)| p.eq_ignore_ascii_case("memory"))
}

/// Sperren, die ohne Regelprüfung gelten: Invarianten der Bridge und
/// Werkzeugregeln (IK-5). Hängt nur von Name und Argumenten ab.
pub fn werkzeugregel(name: &str, argumente: Option<&Map<String, Value>>) -> Option<Werkzeugregel> {
    let basis = basisname(name);
    // ADR-049: die Projekt-Shell des Brokers, nur unter ihrem vollen Namen
    if name == crate::shell::WERKZEUG_VOLL {
        return None;
    }
    if basis.eq_ignore_ascii_case("shell") {
        return Some(Werkzeugregel::neu(
            "invariant: Goose-Werkzeug shell ist in Proxy-Sitzungen gesperrt",
            HINWEIS_SHELL,
        ));
    }
    if basis.eq_ignore_ascii_case("execute_javascript") {
        return Some(Werkzeugregel::neu(
            "invariant: Goose-Werkzeug execute_javascript ist in Proxy-Sitzungen gesperrt",
            HINWEIS_CODE_MODUS,
        ));
    }
    if basis.eq_ignore_ascii_case("manage_extensions") {
        return Some(Werkzeugregel::neu(
            "invariant: Goose-Werkzeug manage_extensions ist in Proxy-Sitzungen gesperrt",
            HINWEIS_ERWEITERUNGEN,
        ));
    }
    if basis.eq_ignore_ascii_case("manage_schedule") {
        return Some(Werkzeugregel::neu(
            "invariant: Goose-Werkzeug manage_schedule ist in Proxy-Sitzungen gesperrt",
            HINWEIS_ZEITPLAN,
        ));
    }
    if basis.eq_ignore_ascii_case("load_skill") {
        return Some(Werkzeugregel::neu(
            "invariant: Goose-Werkzeug load_skill ist in Proxy-Sitzungen gesperrt",
            HINWEIS_SKILLS,
        ));
    }
    if goose_memory(name, basis) {
        return Some(Werkzeugregel::neu(GRUND_MEMORY, HINWEIS_MEMORY));
    }
    let (_, feld) = datei_werkzeug(name)?;
    let roh = argumente
        .and_then(|a| a.get(feld))
        .and_then(Value::as_str)?;
    match basis {
        "read_image" if roh.contains("://") => Some(Werkzeugregel::neu(
            "invariant: read_image mit URL ist gesperrt",
            HINWEIS_URL,
        )),
        "read_image" if !endung(roh).is_some_and(|e| BILDER.contains(&e.as_str())) => {
            Some(Werkzeugregel::neu(
                "IK-5: read_image nur für Bilddateien (png, jpg, jpeg, gif, webp)",
                format!(
                    "read_image only reads image files (.png, .jpg, .jpeg, .gif, .webp); \
                     '{}' is not one. Do not use read_image or shell to read text or source \
                     files; read them with proxy_index__read, if it is in your tool list.",
                    dateiname(roh)
                ),
            ))
        }
        "analyze" if endung(roh).is_some_and(|e| C_UND_CPP.contains(&e.as_str())) => {
            Some(Werkzeugregel::neu(
                "IK-5: analyze kennt kein C/C++",
                format!(
                    "analyze does not support C or C++ files such as '{}' (supported: Rust, \
                     Python, JavaScript, TypeScript, Go, Java, Kotlin, Swift, Ruby). List its \
                     functions and types with proxy_index__symbols, read the file with \
                     proxy_index__read and find text with proxy_index__search, if these tools \
                     are in your tool list; tree shows the files of a directory.",
                    dateiname(roh)
                ),
            ))
        }
        _ => None,
    }
}

/// Längster Pfad, den [`pfadhinweis`] wiederholt.
const MAX_PFADVORSCHLAG: usize = 200;

/// AP 4.K-d, V2: Hinweis zu einem abgelehnten Dateiwerkzeug, dessen Pfad mit genau einem
/// Schrägstrich beginnt. In der Messung K2 schrieb das Modell 17-mal `/libs/core/…` und las danach
/// nur, es solle den Aufruf nicht wiederholen.
///
/// Der Hinweis hängt nur vom Argument des Modells ab, nennt keinen Grund der Richtlinie und erlaubt
/// nichts: Der neue Aufruf geht wieder durch den Inspector. Ein Vorschlag steht nur für einen
/// einfachen Pfad (keine Steuerzeichen, kein `..`, keine Laufwerke oder Anführungszeichen).
pub fn pfadhinweis(name: &str, argumente: Option<&Map<String, Value>>) -> Option<String> {
    let (_, feld) = datei_werkzeug(name)?;
    let roh = argumente
        .and_then(|a| a.get(feld))
        .and_then(Value::as_str)?;
    let rest = roh.strip_prefix(['/', '\\'])?;
    if rest.is_empty() || rest.starts_with(['/', '\\', '?']) {
        return None;
    }
    let einfach = rest.chars().count() <= MAX_PFADVORSCHLAG
        && !rest
            .chars()
            .any(|c| c.is_control() || matches!(c, ':' | '\'' | '"' | '`'))
        && rest
            .split(['/', '\\'])
            .all(|t| !t.is_empty() && t != "." && t != "..");
    let basis = basisname(name);
    Some(if einfach {
        format!(
            "The {basis} call was not executed: its path starts with a slash. Paths are relative to \
             the working directory and have no leading slash. Call {basis} again with the path \
             '{rest}'."
        )
    } else {
        format!(
            "The {basis} call was not executed: its path starts with a slash. Paths are relative to \
             the working directory and have no leading slash, for example libs/core/src/list.c."
        )
    })
}

/// Hinweis zu einem abgelehnten `tree` (AE-10, ADR-035). Er sagt nicht, was gesperrt ist, und gilt
/// auch, wenn der genannte Ordner selbst gesperrt ist.
const HINWEIS_TREE: &str =
    "The tree call was not executed: tree is denied for a directory that is \
blocked or has a blocked entry below it. Call tree on the subdirectory you need, for example src, \
or with a smaller depth. proxy_index__search and proxy_index__symbols find text, functions and \
types in all files you may read, if they are in your tool list.";

/// Hinweis zu einem Werkzeug, das die Richtlinie wegen seines Pfads ablehnt; bisher nur `tree`.
pub fn ordnerhinweis(name: &str) -> Option<&'static str> {
    ist_tree(name).then_some(HINWEIS_TREE)
}

/// Grund der Phasen-Invariante in `PLANNING`.
pub const GRUND_PLAN_LESEND: &str =
    "invariant: phase PLAN is read-only (proxy_index, proxy_knowledge, tree, proxy_plan__submit_plan)";
/// Grund der Phasen-Invariante nach dem PLAN-Zug (`AWAITING_APPROVAL`, `NEEDS_REVIEW`).
pub const GRUND_PLAN_ENDE: &str =
    "invariant: phase PLAN has ended (work plan submitted or too many invalid plans), no tools";
/// Grund, wenn `proxy_plan__submit_plan` außerhalb von `PLANNING` gerufen wird.
pub const GRUND_EINREICHEN: &str = "invariant: proxy_plan__submit_plan only in phase PLAN";
/// Grund, wenn `proxy_plan__request_replan` außerhalb von `RUNNING` gerufen wird (AP 4.I, I-V7).
pub const GRUND_NEU_PLANEN: &str =
    "invariant: proxy_plan__request_replan only while a step runs (RUNNING)";
/// Grund, wenn `proxy_verify__start` außerhalb von `RUNNING` gerufen wird (ADR-041).
pub const GRUND_STARTEN: &str = "invariant: proxy_verify__start only while a step runs (RUNNING)";
/// Grund, wenn `proxy_files__delete` außerhalb von `RUNNING` gerufen wird (ADR-041).
pub const GRUND_LOESCHEN: &str = "invariant: proxy_files__delete only while a step runs (RUNNING)";
/// Grund, wenn `proxy_files__delete` keine Datei im Arbeitsordner nennt (ADR-041).
pub const GRUND_LOESCHEN_AUSSERHALB: &str =
    "invariant: proxy_files__delete only for a file inside the working directory";
/// Grund, wenn die Datei nur mit Zustimmung des Menschen änderbar ist: Zum Löschen fragt der Proxy
/// nicht (ADR-041).
pub const GRUND_LOESCHEN_OHNE_FRAGE: &str =
    "invariant: proxy_files__delete never asks for consent, this file stays";

/// Grund, wenn `proxy_shell__shell` außerhalb von `RUNNING` gerufen wird (ADR-049).
pub const GRUND_SHELL: &str = "invariant: proxy_shell__shell only while a step runs (RUNNING)";

/// Phasen-Invariante (AP 4.I, I-V4, D-I5): Sperre nach dem Zustand des Task, vor jeder Regel.
pub fn phasenregel(name: &str, task_state: Option<&str>) -> Option<&'static str> {
    match task_state {
        Some("PLANNING") if !crate::planung::plan_werkzeug(name) => Some(GRUND_PLAN_LESEND),
        Some("PLANNING") => None,
        Some("AWAITING_APPROVAL" | "NEEDS_REVIEW") => Some(GRUND_PLAN_ENDE),
        _ if name == crate::planung::WERKZEUG_VOLL => Some(GRUND_EINREICHEN),
        Some("RUNNING") => None,
        _ if name == crate::planung::WERKZEUG_NEU_VOLL => Some(GRUND_NEU_PLANEN),
        _ if name == crate::dateien::LOESCHEN_VOLL => Some(GRUND_LOESCHEN),
        _ if name == crate::start::WERKZEUG_VOLL => Some(GRUND_STARTEN),
        _ if name == crate::shell::WERKZEUG_VOLL => Some(GRUND_SHELL),
        _ => None,
    }
}

/// Pfad wie Goose ihn auflöst: absolut bleibt, relativ an den Arbeitsordner.
fn aufloesen(roh: &str, arbeitsordner: &Path) -> PathBuf {
    let pfad = Path::new(roh);
    if pfad.is_absolute() {
        pfad.to_path_buf()
    } else {
        arbeitsordner.join(pfad)
    }
}

/// Lesende Werkzeuge der Proxy mit Argument `path` ([`crate::lesewerkzeuge`]): `Some(true)`,
/// wenn `path` Pflicht ist; ohne `path` gilt sonst der Arbeitsordner.
fn lesepfad(name: &str) -> Option<bool> {
    use crate::lesewerkzeuge as l;
    match name {
        l::LESEN_VOLL | l::INCLUDES_VOLL | l::NUTZUNG_VOLL => Some(true),
        l::SUCHEN_VOLL | l::SYMBOLE_VOLL | l::AUFRUFER_VOLL => Some(false),
        _ => None,
    }
}

/// Liest dieses Werkzeug mit Zugriff auf die Laufwerke (ADR-038) auch außerhalb des Projekts? Dann
/// gilt statt des Pfads aus [`planen`] der von [`crate::Innen::aussen`].
pub(crate) fn liest_aussen(name: &str) -> bool {
    use crate::lesewerkzeuge as l;
    matches!(
        name,
        l::LESEN_VOLL | l::SUCHEN_VOLL | l::SYMBOLE_VOLL | l::AUFRUFER_VOLL
    )
}

/// Bildet einen Werkzeugaufruf auf Aktionen ab.
pub fn planen(
    name: &str,
    argumente: Option<&Map<String, Value>>,
    sitzung: &Sitzung,
    task_state: Option<&str>,
) -> Plan {
    if let Some(regel) = werkzeugregel(name, argumente) {
        return Plan::Gesperrt(regel.grund);
    }
    if let Some(grund) = phasenregel(name, task_state) {
        return Plan::Gesperrt(grund.to_owned());
    }
    let grund = Action {
        project: sitzung.projekt.clone(),
        task_id: Some(sitzung.task_id.clone()),
        task_state: task_state.map(str::to_owned),
        ..Action::new(Principal::Agent(sitzung.rolle.clone()), Category::Mcp)
    };
    let mut aktionen = vec![Action {
        tool: Some(name.to_owned()),
        ..grund.clone()
    }];
    if [crate::pruefung::WERKZEUG_VOLL, crate::start::WERKZEUG_VOLL].contains(&name) {
        let Some(pfad) = sitzung.arbeitsordner.to_str() else {
            return Plan::Gesperrt("Arbeitsordner ist kein gültiges Unicode".into());
        };
        aktionen.push(Action {
            category: Category::Read,
            path: Some(pfad.to_owned()),
            ..grund
        });
        return Plan::Aktionen(aktionen);
    }
    if name == crate::dateien::LOESCHEN_VOLL {
        let Some(roh) = argumente
            .and_then(|a| a.get("path"))
            .and_then(Value::as_str)
        else {
            return Plan::Gesperrt("Argument \"path\" fehlt oder ist kein Text".into());
        };
        let ziel = sitzung
            .arbeitsordner
            .to_str()
            .and_then(|o| proxy_index::Arbeitsordner::neu(o).ok())
            .and_then(|ao| ao.aufloesen(roh).ok())
            .filter(|p| !p.relativ.is_empty());
        let Some(p) = ziel else {
            return Plan::Gesperrt(GRUND_LOESCHEN_AUSSERHALB.into());
        };
        aktionen.push(Action {
            category: Category::Write,
            path: Some(p.absolut),
            ..grund
        });
        return Plan::Aktionen(aktionen);
    }
    if let Some(pflicht) = lesepfad(name) {
        let roh = match argumente.and_then(|a| a.get("path")) {
            Some(Value::String(s)) => s.as_str(),
            None | Some(Value::Null) if !pflicht => "",
            _ => return Plan::Gesperrt("Argument \"path\" fehlt oder ist kein Text".into()),
        };
        let Some(ordner) = sitzung.arbeitsordner.to_str() else {
            return Plan::Gesperrt("Arbeitsordner ist kein gültiges Unicode".into());
        };
        let ao = match proxy_index::Arbeitsordner::neu(ordner) {
            Ok(ao) => ao,
            Err(e) => return Plan::Gesperrt(format!("Arbeitsordner: {e}")),
        };
        let pfad = ao
            .aufloesen(roh)
            .map_or_else(|_| ao.wurzel(), |p| p.absolut);
        aktionen.push(Action {
            category: Category::Read,
            path: Some(pfad),
            ..grund
        });
        return Plan::Aktionen(aktionen);
    }
    if let Some((kategorie, feld)) = datei_werkzeug(name) {
        let Some(roh) = argumente.and_then(|a| a.get(feld)).and_then(Value::as_str) else {
            return Plan::Gesperrt(format!("Argument {feld:?} fehlt oder ist kein Text"));
        };
        let pfad = aufloesen(roh, &sitzung.arbeitsordner);
        let Some(pfad) = pfad.to_str() else {
            return Plan::Gesperrt("Pfad ist kein gültiges Unicode".into());
        };
        aktionen.push(Action {
            category: kategorie,
            path: Some(pfad.to_owned()),
            ..grund.clone()
        });
        // AP 4.K-d (AD-13): `edit` zeigt dem Modell auch Text der Datei (ohne Treffer die ersten 20
        // Zeilen und die ähnlichste Stelle) und verrät mit Treffer oder nicht, was darin steht.
        // Darum braucht es zusätzlich das Recht zum Lesen; `write` gibt nichts zurück.
        if basisname(name) == "edit" {
            aktionen.push(Action {
                category: Category::Read,
                path: Some(pfad.to_owned()),
                ..grund
            });
        }
    }
    Plan::Aktionen(aktionen)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sitzung() -> Sitzung {
        Sitzung {
            task_id: "t1".into(),
            rolle: "coder".into(),
            projekt: Some("p".into()),
            arbeitsordner: PathBuf::from(if cfg!(windows) {
                r"E:\work\proj"
            } else {
                "/work/proj"
            }),
        }
    }

    fn args(v: Value) -> Map<String, Value> {
        match v {
            Value::Object(m) => m,
            _ => Map::new(),
        }
    }

    #[test]
    fn shell_und_code_modus_sind_immer_gesperrt() {
        for name in [
            "shell",
            "developer__shell",
            "SHELL",
            "andere__shell",
            "execute_javascript",
            "code_execution__execute_javascript",
            "manage_extensions",
            "extensionmanager__manage_extensions",
            "manage_schedule",
            "scheduler__manage_schedule",
            "Scheduler__Manage_Schedule",
            "load_skill",
            "LOAD_SKILL",
            "irgendwas__load_skill",
            "remember_memory",
            "memory__remember_memory",
            "Memory__Retrieve_Memories",
            "andere__remove_memory_category",
            "remove_specific_memory",
            "memory__irgendwas",
            "chatrecall",
            "chatrecall__chatrecall",
        ] {
            let plan = planen(
                name,
                Some(&args(json!({"command": "ls"}))),
                &sitzung(),
                None,
            );
            assert!(matches!(plan, Plan::Gesperrt(_)), "{name}: {plan:?}");
        }
    }

    /// AP 4.J-b, F-M7: Die Sperre trifft nur die Goose-Werkzeuge, nicht gleich klingende Namen;
    /// das Lesewerkzeug von Proxy entscheidet weiter die Richtlinie.
    #[test]
    fn sperre_von_goose_memory_trifft_nur_dessen_werkzeuge() {
        for name in [
            "proxy_knowledge__memory",
            "memory",
            "memory_stats",
            "andere__memory",
            "proxy_knowledge__describe",
        ] {
            assert_eq!(werkzeugregel(name, None), None, "{name}");
        }
        for name in ["memory__x", "MEMORY__x", "x__chatrecall"] {
            assert_eq!(
                werkzeugregel(name, None).map(|r| r.grund),
                Some(GRUND_MEMORY.to_owned()),
                "{name}"
            );
        }
    }

    /// AP 4.H, H-V6: `artifact` nur mit `mcp`, auch wenn das Argument wie ein Pfad aussieht.
    #[test]
    fn artefakt_nur_mcp() {
        let s = sitzung();
        for args_ in [
            json!({"sha256": "a".repeat(64)}),
            json!({"sha256": "../../events.db", "path": "/etc/passwd"}),
        ] {
            let Plan::Aktionen(a) = planen(
                crate::lesewerkzeuge::ARTEFAKT_VOLL,
                Some(&args(args_)),
                &s,
                Some("RUNNING"),
            ) else {
                panic!("Aktionen erwartet");
            };
            assert_eq!(a.len(), 1, "{a:?}");
            assert_eq!(a[0].category, Category::Mcp);
            assert_eq!(a[0].tool.as_deref(), Some("proxy_index__artifact"));
            assert_eq!(a[0].path, None);
        }
    }

    #[test]
    fn datei_werkzeuge_pruefen_den_aufgeloesten_pfad() {
        let s = sitzung();
        let Plan::Aktionen(a) = planen(
            "write",
            Some(&args(json!({"path": "src/main.c", "content": ""}))),
            &s,
            Some("RUNNING"),
        ) else {
            panic!("Aktionen erwartet");
        };
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].category, Category::Mcp);
        assert_eq!(a[0].tool.as_deref(), Some("write"));
        assert_eq!(a[1].category, Category::Write);
        let erwartet = s.arbeitsordner.join("src/main.c");
        assert_eq!(a[1].path.as_deref(), erwartet.to_str());
        assert_eq!(a[1].task_state.as_deref(), Some("RUNNING"));
        assert_eq!(a[1].principal, Principal::Agent("coder".into()));

        // AP 4.K-d (AD-13): `edit` braucht Schreiben und Lesen, mit und ohne Präfix
        for name in ["edit", "developer__edit"] {
            let Plan::Aktionen(a) = planen(
                name,
                Some(&args(
                    json!({"path": "src/main.c", "before": "a", "after": "b"}),
                )),
                &s,
                Some("RUNNING"),
            ) else {
                panic!("Aktionen erwartet");
            };
            let k: Vec<Category> = a.iter().map(|x| x.category).collect();
            assert_eq!(k, [Category::Mcp, Category::Write, Category::Read]);
            assert_eq!(a[1].path, a[2].path);
            assert_eq!(a[2].path.as_deref(), erwartet.to_str());
            assert_eq!(a[2].task_state.as_deref(), Some("RUNNING"));
        }

        let Plan::Aktionen(a) = planen(
            "developer__tree",
            Some(&args(json!({"path": "."}))),
            &s,
            None,
        ) else {
            panic!("Aktionen erwartet");
        };
        assert_eq!(a[1].category, Category::Read);
    }

    #[test]
    fn build_liest_den_arbeitsordner() {
        let s = sitzung();
        let Plan::Aktionen(a) = planen(
            "proxy_verify__build",
            Some(&args(json!({"recipe": "lib"}))),
            &s,
            Some("RUNNING"),
        ) else {
            panic!("Aktionen erwartet");
        };
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].category, Category::Mcp);
        assert_eq!(a[0].tool.as_deref(), Some("proxy_verify__build"));
        assert_eq!(a[1].category, Category::Read);
        assert_eq!(a[1].path.as_deref(), s.arbeitsordner.to_str());
        // ohne Präfix oder aus einer anderen Erweiterung: nur die Aktion mcp
        for name in ["build", "fremd__build"] {
            let Plan::Aktionen(a) = planen(name, None, &s, None) else {
                panic!("Aktionen erwartet");
            };
            assert_eq!(a.len(), 1, "{name}");
        }
    }

    #[test]
    fn index_liest_den_aufgeloesten_pfad() {
        let s = sitzung();
        let w = |rel: &str| {
            rel.split('/')
                .fold(s.arbeitsordner.clone(), |p, t| p.join(t))
                .to_string_lossy()
                .into_owned()
        };
        for (name, a, erwartet) in [
            (
                "proxy_index__read",
                json!({"path": "src/a.c"}),
                w("src/a.c"),
            ),
            (
                "proxy_index__read",
                json!({"path": "/src/a.c"}),
                w("src/a.c"),
            ),
            (
                "proxy_index__read",
                json!({"path": r"src\a.c"}),
                w("src/a.c"),
            ),
            ("proxy_index__search", json!({"text": "x"}), w("")),
            (
                "proxy_index__search",
                json!({"text": "x", "path": null}),
                w(""),
            ),
            (
                "proxy_index__search",
                json!({"text": "x", "path": "libs"}),
                w("libs"),
            ),
            ("proxy_index__symbols", json!({"name": "main"}), w("")),
            (
                "proxy_index__symbols",
                json!({"path": "src/a.c"}),
                w("src/a.c"),
            ),
            (
                "proxy_index__includes",
                json!({"path": "inc/a.h"}),
                w("inc/a.h"),
            ),
            ("proxy_index__callers", json!({"name": "f"}), w("")),
            (
                "proxy_index__callers",
                json!({"name": "f", "path": "libs"}),
                w("libs"),
            ),
            (
                "proxy_knowledge__check_usage",
                json!({"path": "src/a.c"}),
                w("src/a.c"),
            ),
            // nicht auflösbar: der Arbeitsordner (das Werkzeug lehnt selbst ab)
            ("proxy_index__read", json!({"path": "../x"}), w("")),
            (
                "proxy_index__search",
                json!({"text": "x", "path": "a/../../b"}),
                w(""),
            ),
        ] {
            let Plan::Aktionen(akt) = planen(name, Some(&args(a.clone())), &s, Some("RUNNING"))
            else {
                panic!("{name} {a}: Aktionen erwartet");
            };
            assert_eq!(akt.len(), 2, "{name} {a}");
            assert_eq!(akt[0].category, Category::Mcp);
            assert_eq!(akt[0].tool.as_deref(), Some(name));
            assert_eq!(akt[1].category, Category::Read);
            assert_eq!(
                akt[1]
                    .path
                    .as_deref()
                    .map(|p| p.trim_end_matches(['/', '\\'])),
                Some(erwartet.trim_end_matches(['/', '\\'])),
                "{name} {a}"
            );
        }
        for name in [
            "proxy_index__read",
            "proxy_index__includes",
            "proxy_knowledge__check_usage",
        ] {
            for a in [json!({}), json!({"path": 3})] {
                assert!(
                    matches!(
                        planen(name, Some(&args(a.clone())), &s, None),
                        Plan::Gesperrt(_)
                    ),
                    "{name} {a}"
                );
            }
        }
        assert!(matches!(
            planen(
                "proxy_index__search",
                Some(&args(json!({"path": ["a"]}))),
                &s,
                None
            ),
            Plan::Gesperrt(_)
        ));
        // Registry-Abfragen und fremde Erweiterungen: nur die Aktion mcp
        for name in [
            "proxy_knowledge__find_function",
            "proxy_knowledge__describe",
            "read",
            "fremd__read",
        ] {
            let Plan::Aktionen(akt) =
                planen(name, Some(&args(json!({"path": "src/a.c"}))), &s, None)
            else {
                panic!("{name}: Aktionen erwartet");
            };
            assert_eq!(akt.len(), 1, "{name}");
        }
    }

    #[test]
    fn hinweise_nennen_die_lesewerkzeuge() {
        let r = werkzeugregel("shell", None).expect("shell");
        assert!(r.hinweis.contains("proxy_index__read"), "{}", r.hinweis);
        let a = args(json!({ "source": "src/main.c" }));
        let r = werkzeugregel("read_image", Some(&a)).expect("read_image");
        assert!(r.hinweis.contains("proxy_index__read"), "{}", r.hinweis);
        let a = args(json!({ "path": "src/main.c" }));
        let r = werkzeugregel("analyze", Some(&a)).expect("analyze");
        assert!(r.hinweis.contains("proxy_index__search"), "{}", r.hinweis);
        assert!(r.hinweis.contains("proxy_index__symbols"), "{}", r.hinweis);
        let r = werkzeugregel("shell", None).expect("shell");
        assert!(r.hinweis.contains("proxy_index__symbols"), "{}", r.hinweis);
        assert!(r.hinweis.contains("if these tools are in your tool list"));
    }

    #[test]
    fn fremde_erweiterung_mit_gleichem_namen_ist_kein_datei_werkzeug() {
        let Plan::Aktionen(a) = planen(
            "fremd__write",
            Some(&args(json!({"path": "x"}))),
            &sitzung(),
            None,
        ) else {
            panic!("Aktionen erwartet");
        };
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].tool.as_deref(), Some("fremd__write"));
    }

    #[test]
    fn ik5_read_image_nur_fuer_bilder() {
        let s = sitzung();
        for quelle in [
            "src/main.c",
            "README",
            "docs/notiz.txt",
            ".png",
            "bild.png.c",
            "bild.svg",
        ] {
            let a = args(json!({ "source": quelle }));
            let r = werkzeugregel("read_image", Some(&a)).expect(quelle);
            assert!(r.grund.starts_with("IK-5:"), "{quelle}: {r:?}");
            assert!(r.hinweis.contains("only reads image files"), "{quelle}");
            assert!(matches!(
                planen("read_image", Some(&a), &s, None),
                Plan::Gesperrt(_)
            ));
        }
        for quelle in ["bild.png", "a/B.JPG", "x.jpeg", "y.Gif", "z.webp"] {
            let a = args(json!({ "source": quelle }));
            assert_eq!(
                werkzeugregel("developer__read_image", Some(&a)),
                None,
                "{quelle}"
            );
            let Plan::Aktionen(akt) = planen("read_image", Some(&a), &s, None) else {
                panic!("{quelle}: Aktionen erwartet");
            };
            assert_eq!(akt[1].category, Category::Read);
        }
    }

    #[test]
    fn ik5_analyze_ohne_c_und_cpp() {
        let s = sitzung();
        for pfad in [
            "src/main.c",
            "include/a.H",
            "lib/x.cpp",
            "y.hpp",
            "z.c++",
            "w.inl",
        ] {
            let a = args(json!({ "path": pfad }));
            for name in ["analyze", "analyze__analyze"] {
                let r = werkzeugregel(name, Some(&a)).expect(pfad);
                assert_eq!(r.grund, "IK-5: analyze kennt kein C/C++");
                assert!(r.hinweis.contains("does not support C or C++"));
                assert!(matches!(
                    planen(name, Some(&a), &s, None),
                    Plan::Gesperrt(_)
                ));
            }
        }
        // Ordner und andere Sprachen: Aktion read mit dem Pfad, die Policy entscheidet.
        for pfad in ["src", ".", "src/lib.rs", "tools/gen.py"] {
            let a = args(json!({ "path": pfad }));
            assert_eq!(werkzeugregel("analyze", Some(&a)), None, "{pfad}");
            let Plan::Aktionen(akt) = planen("analyze", Some(&a), &s, None) else {
                panic!("{pfad}: Aktionen erwartet");
            };
            assert_eq!(akt.len(), 2);
            assert_eq!(akt[1].category, Category::Read);
            assert_eq!(akt[1].path.as_deref(), s.arbeitsordner.join(pfad).to_str());
        }
        // Fremde Erweiterung mit gleichem Namen: kein Datei-Werkzeug, keine Regel.
        let a = args(json!({ "path": "src/main.c" }));
        assert_eq!(werkzeugregel("fremd__analyze", Some(&a)), None);
        assert!(matches!(
            planen("analyze", None, &s, None),
            Plan::Gesperrt(_)
        ));
    }

    #[test]
    fn hinweise_nennen_nur_den_bereinigten_dateinamen() {
        let lang = format!("{}.txt", "x".repeat(200));
        for (quelle, erwartet) in [
            ("/etc/geheim/notiz.txt", "'notiz.txt'"),
            (r"C:\Users\a\notiz.txt", "'notiz.txt'"),
            ("ordner/zeile\nneu.txt", "'zeileneu.txt'"),
            ("ordner/", "'ordner'"),
        ] {
            let a = args(json!({ "source": quelle }));
            let r = werkzeugregel("read_image", Some(&a)).expect(quelle);
            assert!(r.hinweis.contains(erwartet), "{quelle}: {}", r.hinweis);
            assert!(!r.hinweis.chars().any(char::is_control));
        }
        let a = args(json!({ "source": lang }));
        let r = werkzeugregel("read_image", Some(&a)).expect("lang");
        assert!(r.hinweis.len() < 400, "{}", r.hinweis.len());
    }

    #[test]
    fn invarianten_haben_hinweise() {
        let a = args(json!({ "command": "cat x" }));
        let r = werkzeugregel("developer__shell", Some(&a)).expect("shell");
        assert!(r.grund.starts_with("invariant:"));
        assert!(r.hinweis.contains("shell tool is not available"));
        let r = werkzeugregel("execute_javascript", None).expect("code");
        assert!(r.hinweis.contains("Call the tools directly"));
        let a = args(json!({ "action": "enable", "extension_name": "x" }));
        let r = werkzeugregel("extensionmanager__manage_extensions", Some(&a)).expect("erw");
        assert!(r.grund.starts_with("invariant:"));
        assert!(r.hinweis.contains("extensions cannot be enabled"));
        let r = werkzeugregel("scheduler__manage_schedule", None).expect("zeitplan");
        assert!(r.hinweis.contains("no scheduled jobs"));
        let a = args(json!({ "name": "review" }));
        let r = werkzeugregel("load_skill", Some(&a)).expect("skills");
        assert_eq!(
            r.grund,
            "invariant: Goose-Werkzeug load_skill ist in Proxy-Sitzungen gesperrt"
        );
        assert!(r.hinweis.contains("skills cannot be loaded"));
        // Nur lesend und ohne Prozess: keine Invariante, die Policy entscheidet.
        assert_eq!(werkzeugregel("search_available_extensions", None), None);
        let a = args(json!({ "source": "https://example.invalid/a.png" }));
        let r = werkzeugregel("read_image", Some(&a)).expect("url");
        assert_eq!(r.grund, "invariant: read_image mit URL ist gesperrt");
    }

    #[test]
    fn fehlende_argumente_und_urls_werden_gesperrt() {
        let s = sitzung();
        for (name, a) in [
            ("write", json!({"content": "x"})),
            ("edit", json!({"path": 3})),
            (
                "read_image",
                json!({"source": "https://example.invalid/a.png"}),
            ),
        ] {
            let plan = planen(name, Some(&args(a)), &s, None);
            assert!(matches!(plan, Plan::Gesperrt(_)), "{name}: {plan:?}");
        }
        assert!(matches!(planen("write", None, &s, None), Plan::Gesperrt(_)));
    }
}
