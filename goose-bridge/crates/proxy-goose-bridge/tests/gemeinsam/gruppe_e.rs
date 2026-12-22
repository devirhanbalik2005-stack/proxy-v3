//! AP 4.J-a, J-V5 (Plan `ap4/AP4_4J_PLAN.md`): Szenario „Gruppe E“ ohne Modell in der Form von E01
//! (Funktion, Test, Registry-Eintrag, Changelog) mit eigenem Testinhalt; das eingefrorene
//! Aufgabenpaket bleibt unberührt. Alle Dateien liegen im Rezept des Prüfplans (`src/*.c`,
//! `include/*.h`), damit jeder Schritt mit einem Bau abschließt; der Changelog ist deshalb ein
//! Kommentar in einem Header.

use serde_json::{json, Value};

use super::ablaufhilfe::{plan_mit, schritt_json};

pub const E_C: &str = "int e(int x){return x + 1;}\n";
pub const E_TEST_C: &str = "int e(int x);\nint e_test(void){return e(1) == 2 ? 0 : 1;}\n";
pub const REGISTRY_C: &str = "int e(int x);\nint (*const registry_e)(int) = e;\n";
pub const CHANGELOG_H: &str =
    "/* Changelog: added e(x) (returns x + 1), its test e_test() and its registry entry. */\n";

/// Schritt, Datei, Inhalt am Ende.
pub const SCHRITTE: [(&str, &str, &str); 4] = [
    ("s1", "src/e.c", E_C),
    ("s2", "src/e_test.c", E_TEST_C),
    ("s3", "src/registry.c", REGISTRY_C),
    ("s4", "include/changelog.h", CHANGELOG_H),
];

const TITEL: [&str; 4] = ["Implement e", "Test e", "Register e", "Changelog for e"];

fn plan(abh: [&[&str]; 4]) -> Value {
    let mut p = plan_mit(
        SCHRITTE
            .iter()
            .zip(TITEL)
            .zip(abh)
            .map(|(((id, datei, _), titel), dep)| schritt_json(id, titel, datei, dep))
            .collect(),
    );
    p["ziel"] = json!("Add e with a test, a registry entry and a changelog");
    p
}

/// Vier Schritte in Reihe (K = 1).
pub fn plan_e() -> Value {
    plan([&[], &["s1"], &["s2"], &["s3"]])
}

/// `parallel` 2: Funktion und Test unabhängig (nur Objekte, kein Binden), Registry nach beiden,
/// Changelog zuletzt.
pub fn plan_e_k2() -> Value {
    let mut p = plan([&[], &[], &["s1", "s2"], &["s3"]]);
    p["parallel"] = json!(2);
    p
}

/// Marke eines Schritts in jeder Anfrage seines Zuges (Nachricht des Schritt-Zuges).
pub fn marke(id: &str) -> String {
    format!("(step task wf.schritt-{id})")
}

/// Datei und Inhalt des Schritts `id`.
pub fn datei_von(id: &str) -> (&'static str, &'static str) {
    SCHRITTE
        .iter()
        .find(|(s, _, _)| *s == id)
        .map(|(_, d, i)| (*d, *i))
        .unwrap_or_else(|| panic!("kein Schritt {id}"))
}
