//! Abbildung eines Goose-Werkzeugaufrufs auf Aktionen von `proxy-policy`.
//!
//! Jeder Aufruf wird zur Aktion `mcp` mit dem Werkzeugnamen. Die Datei-Werkzeuge
//! der Goose-Erweiterung `developer` (Stand `9cb35ed`: `write`, `edit`, `tree`,
//! `read_image`) bekommen zusätzlich eine Aktion `write` bzw. `read` mit dem
//! Pfad, den Goose selbst verwenden würde (relativ zum Arbeitsordner der
//! Sitzung, wie `developer::edit::resolve_path`). Erlaubt ist ein Aufruf nur,
//! wenn **alle** Aktionen erlaubt sind.
//!
//! Unabhängig von jeder Regel gesperrt (Invarianten der Bridge):
//! - `shell` (auch mit Erweiterungspräfix): Prozessstarts für Projektcode
//!   laufen nur über den Broker (ADR-012, Architektur Abschnitt 1.4);
//! - `execute_javascript` (Code-Modus): ruft andere Werkzeuge innerhalb von
//!   Goose auf, an den Inspectors vorbei;
//! - `read_image` mit einer URL statt eines Pfades (Netzzugriff).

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

/// Werkzeuge, die in Proxy-Sitzungen nie laufen.
const GESPERRT: [&str; 2] = ["shell", "execute_javascript"];

/// Name ohne Erweiterungspräfix (`developer__shell` -> `shell`).
fn basisname(name: &str) -> &str {
    name.rsplit("__").next().unwrap_or(name)
}

/// Datei-Werkzeug der Erweiterung `developer`: Kategorie und Argument mit dem Pfad.
fn datei_werkzeug(name: &str) -> Option<(Category, &'static str)> {
    let basis = basisname(name);
    if name != basis && name != format!("developer__{basis}") {
        return None;
    }
    Some(match basis {
        "write" | "edit" => (Category::Write, "path"),
        "tree" => (Category::Read, "path"),
        "read_image" => (Category::Read, "source"),
        _ => return None,
    })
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

/// Bildet einen Werkzeugaufruf auf Aktionen ab.
pub fn planen(
    name: &str,
    argumente: Option<&Map<String, Value>>,
    sitzung: &Sitzung,
    task_state: Option<&str>,
) -> Plan {
    let basis = basisname(name);
    if GESPERRT.iter().any(|g| basis.eq_ignore_ascii_case(g)) {
        return Plan::Gesperrt(format!(
            "invariant: Goose-Werkzeug {basis} ist in Proxy-Sitzungen gesperrt"
        ));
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
    if let Some((kategorie, feld)) = datei_werkzeug(name) {
        let Some(roh) = argumente.and_then(|a| a.get(feld)).and_then(Value::as_str) else {
            return Plan::Gesperrt(format!("Argument {feld:?} fehlt oder ist kein Text"));
        };
        if feld == "source" && roh.contains("://") {
            return Plan::Gesperrt("invariant: read_image mit URL ist gesperrt".into());
        }
        let pfad = aufloesen(roh, &sitzung.arbeitsordner);
        let Some(pfad) = pfad.to_str() else {
            return Plan::Gesperrt("Pfad ist kein gültiges Unicode".into());
        };
        aktionen.push(Action {
            category: kategorie,
            path: Some(pfad.to_owned()),
            ..grund
        });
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
