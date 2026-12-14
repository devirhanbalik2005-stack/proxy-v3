//! Die `clib`-Registry (D-F7): `clib_registry.json`, erzeugt von `clib_meta registry`.
//!
//! Maßgeblich ist allein diese Datei (`phase0/EXTENSION_INTERFACE_DESIGN.md` §1); Proxy liest
//! sie nur. Angenommen wird `kind: clib-registry` mit `schema_version` 2; die Funktionen tragen
//! alle Felder ihrer `library.json` (Schema v2, bei v3 zusätzlich `platforms`, `tests`,
//! `known_issues`). Alles andere ist `NOT_SUPPORTED` (fail closed). Die Sperrliste sind die
//! `known_issues` mit `severity: high`.

use std::collections::BTreeMap;
use std::io::Read;

use serde::Deserialize;

/// Größte Registry-Datei, die gelesen wird.
pub const MAX_REGISTRY_BYTES: u64 = 16 * 1024 * 1024;

/// Fehler beim Laden. Der Text geht an das Modell, wenn ein Werkzeug ohne Registry gerufen wird.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryFehler {
    #[error("NOT_SUPPORTED: {0}")]
    NichtUnterstuetzt(String),
    #[error("the clib registry is invalid: {0}")]
    Ungueltig(String),
    #[error("the clib registry cannot be read: {0}")]
    NichtLesbar(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Bibliothek {
    pub library: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub include: String,
    #[serde(default)]
    pub headers: Vec<String>,
    #[serde(default)]
    pub source_dir: String,
    #[serde(default)]
    pub cmake_target: String,
    #[serde(default)]
    pub depends: Vec<String>,
    #[serde(default)]
    pub system_libs: Vec<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub prefixes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Parameter {
    pub name: String,
    #[serde(rename = "type")]
    pub typ: String,
    #[serde(default)]
    pub direction: String,
    #[serde(default)]
    pub ownership: Option<String>,
    #[serde(default)]
    pub nullable: Option<serde_json::Value>,
    #[serde(default)]
    pub constraints: Option<String>,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Rueckgabe {
    #[serde(rename = "type", default)]
    pub typ: String,
    #[serde(default)]
    pub meaning: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Fehlercode {
    pub code: String,
    #[serde(default)]
    pub when: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Lebenszyklus {
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub release_with: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Komplexitaet {
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub space: String,
}

/// Bekannter Fehler (Schema v3).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BekannterFehler {
    pub id: String,
    pub severity: String,
    pub summary: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Funktion {
    #[serde(default)]
    pub qualified_name: String,
    pub library: String,
    pub name: String,
    #[serde(default)]
    pub signature: String,
    #[serde(default)]
    pub header: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub params: Vec<Parameter>,
    #[serde(default)]
    pub returns: Rueckgabe,
    #[serde(default)]
    pub errors: Vec<Fehlercode>,
    #[serde(default)]
    pub preconditions: Vec<String>,
    #[serde(default)]
    pub postconditions: Vec<String>,
    #[serde(default)]
    pub side_effects: Vec<String>,
    #[serde(default)]
    pub complexity: Option<Komplexitaet>,
    #[serde(default)]
    pub use_when: Vec<String>,
    #[serde(default)]
    pub avoid_when: Vec<String>,
    #[serde(default)]
    pub lifecycle: Option<Lebenszyklus>,
    #[serde(default)]
    pub thread_safety: String,
    #[serde(default)]
    pub stability: String,
    #[serde(default)]
    pub since: String,
    #[serde(default)]
    pub deprecated: Option<String>,
    #[serde(default)]
    pub replaced_by: Option<String>,
    #[serde(default)]
    pub legacy_names: Vec<String>,
    #[serde(default)]
    pub see_also: Vec<String>,
    #[serde(default)]
    pub example: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub platforms: BTreeMap<String, String>,
    #[serde(default)]
    pub tests: Vec<String>,
    #[serde(default)]
    pub known_issues: Vec<BekannterFehler>,
}

impl Funktion {
    /// Auf der Sperrliste: ein bekannter Fehler mit Schwere `high`.
    pub fn gesperrt(&self) -> Vec<&BekannterFehler> {
        self.known_issues
            .iter()
            .filter(|k| k.severity == "high")
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Roh {
    schema_version: serde_json::Value,
    kind: serde_json::Value,
    #[serde(default)]
    generator: String,
    #[serde(default)]
    clib_version: String,
    #[serde(default)]
    dependency_order: Vec<String>,
    #[serde(default)]
    libraries: Vec<Bibliothek>,
    #[serde(default)]
    functions: Vec<Funktion>,
}

/// Eine geprüfte Registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registry {
    pub generator: String,
    pub clib_version: String,
    pub dependency_order: Vec<String>,
    pub libraries: Vec<Bibliothek>,
    pub functions: Vec<Funktion>,
}

const SCHWEREN: [&str; 3] = ["high", "medium", "low"];
const PLATTFORMEN: [&str; 3] = ["windows", "linux", "macos"];
const PLATTFORM_STAND: [&str; 3] = ["supported", "untested", "unsupported"];

impl Registry {
    /// Aus dem JSON-Text (Prüfung von Art, Version und Verweisen).
    pub fn aus_json(text: &str) -> Result<Self, RegistryFehler> {
        let wert: serde_json::Value = serde_json::from_str(text)
            .map_err(|e| RegistryFehler::Ungueltig(format!("not JSON: {e}")))?;
        let kind = wert.get("kind").and_then(|k| k.as_str()).unwrap_or("");
        let version = wert.get("schema_version").and_then(|v| v.as_u64());
        if kind != "clib-registry" {
            return Err(RegistryFehler::NichtUnterstuetzt(format!(
                "kind {kind:?} is not \"clib-registry\""
            )));
        }
        if version != Some(2) {
            return Err(RegistryFehler::NichtUnterstuetzt(format!(
                "registry schema_version {} (supported: 2)",
                wert.get("schema_version")
                    .map_or("missing".to_owned(), |v| v.to_string())
            )));
        }
        let roh: Roh =
            serde_json::from_value(wert).map_err(|e| RegistryFehler::Ungueltig(e.to_string()))?;
        let r = Registry {
            generator: roh.generator,
            clib_version: roh.clib_version,
            dependency_order: roh.dependency_order,
            libraries: roh.libraries,
            functions: roh.functions,
        };
        r.pruefen()?;
        Ok(r)
    }

    fn pruefen(&self) -> Result<(), RegistryFehler> {
        let ungueltig = |s: String| Err(RegistryFehler::Ungueltig(s));
        let mut namen = std::collections::BTreeSet::new();
        for b in &self.libraries {
            if b.library.is_empty() || !namen.insert(b.library.as_str()) {
                return ungueltig(format!("library name {:?} empty or twice", b.library));
            }
        }
        let mut funktionen = std::collections::BTreeSet::new();
        for f in &self.functions {
            if f.name.is_empty() || !namen.contains(f.library.as_str()) {
                return ungueltig(format!(
                    "function {:?} without name or of an unknown library {:?}",
                    f.name, f.library
                ));
            }
            if !funktionen.insert((f.library.as_str(), f.name.as_str())) {
                return ungueltig(format!("function {}::{} twice", f.library, f.name));
            }
            for k in &f.known_issues {
                if !SCHWEREN.contains(&k.severity.as_str()) {
                    return ungueltig(format!(
                        "{}: known issue {} with unknown severity {:?}",
                        f.name, k.id, k.severity
                    ));
                }
            }
            for (p, s) in &f.platforms {
                if !PLATTFORMEN.contains(&p.as_str()) || !PLATTFORM_STAND.contains(&s.as_str()) {
                    return ungueltig(format!("{}: unknown platform entry {p:?}: {s:?}", f.name));
                }
            }
        }
        Ok(())
    }

    /// Aus einer Datei: absoluter Pfad, kein Link in keinem Bestandteil, eine normale Datei mit
    /// einem Hardlink (dieselben Prüfungen wie die Richtlinie und [`proxy_policy::fs::open_regular_file`]).
    pub fn laden(pfad: &str) -> Result<Self, RegistryFehler> {
        use proxy_policy::fs::FsCheck;
        let c = proxy_policy::path::canonicalize(pfad, proxy_policy::path::PathFlavor::native())
            .map_err(|e| RegistryFehler::NichtLesbar(format!("path {pfad:?}: {e}")))?;
        let info = proxy_policy::fs::RealFs
            .inspect(&c.prefixes())
            .map_err(|e| RegistryFehler::NichtLesbar(format!("{pfad}: {e}")))?;
        if let Some(l) = info.link_component {
            return Err(RegistryFehler::NichtLesbar(format!(
                "{pfad}: path goes through a link or reparse point at {l}"
            )));
        }
        if let Some(c) = info.misspelled_component {
            return Err(RegistryFehler::NichtLesbar(format!(
                "{pfad}: {c} is spelled differently on disk"
            )));
        }
        let datei = proxy_policy::fs::open_regular_file(&c.to_string())
            .map_err(|e| RegistryFehler::NichtLesbar(format!("{pfad}: {e}")))?;
        let mut daten = Vec::new();
        datei
            .take(MAX_REGISTRY_BYTES + 1)
            .read_to_end(&mut daten)
            .map_err(|e| RegistryFehler::NichtLesbar(format!("{pfad}: {e}")))?;
        if daten.len() as u64 > MAX_REGISTRY_BYTES {
            return Err(RegistryFehler::NichtLesbar(format!(
                "{pfad} is larger than {MAX_REGISTRY_BYTES} bytes"
            )));
        }
        let text =
            String::from_utf8(daten).map_err(|_| RegistryFehler::Ungueltig("not UTF-8".into()))?;
        Self::aus_json(&text)
    }

    /// Funktion nach Name (`Clib_Allocate`) oder qualifiziertem Namen (`core::Clib_Allocate`);
    /// auch über `legacy_names`.
    pub fn funktion(&self, name: &str) -> Option<&Funktion> {
        let n = name.trim();
        let (bib, kurz) = match n.split_once("::") {
            Some((b, k)) => (Some(b), k),
            None => (None, n),
        };
        let passt = |f: &&Funktion| bib.is_none_or(|b| f.library == b);
        self.functions
            .iter()
            .filter(passt)
            .find(|f| f.name == kurz)
            .or_else(|| {
                self.functions
                    .iter()
                    .filter(passt)
                    .find(|f| f.legacy_names.iter().any(|l| l == kurz))
            })
    }

    /// Bibliothek nach Name.
    pub fn bibliothek(&self, name: &str) -> Option<&Bibliothek> {
        self.libraries.iter().find(|b| b.library == name)
    }

    /// Die Sperrliste: Funktionen mit einem bekannten Fehler der Schwere `high`.
    pub fn sperrliste(&self) -> Vec<&Funktion> {
        self.functions
            .iter()
            .filter(|f| !f.gesperrt().is_empty())
            .collect()
    }
}
