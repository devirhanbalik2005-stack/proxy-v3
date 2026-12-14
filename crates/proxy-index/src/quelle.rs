//! C und C++ mit tree-sitter (D-F2): Definitionen, Deklarationen, Includes und Aufrufe einer
//! Datei.
//!
//! tree-sitter erholt sich von Syntaxfehlern (etwa Windows-Makros wie `WINAPI`, die es nicht
//! kennt): Der Baum hat dann Fehlerknoten, die Definitionen darum herum werden trotzdem erkannt.
//! Die Zeilen der Fehlerknoten stehen in [`Quelle::fehler_zeilen`], damit die Antwort sagen kann,
//! dass dort etwas fehlen kann. Rust-Symbole gibt es nicht (D-F2: die Textsuche deckt sie ab).

use tree_sitter::{Language, Node, Parser};

/// Höchstens so viele Zeilen mit Fehlerknoten werden je Datei gemerkt.
pub const MAX_FEHLER_ZEILEN: usize = 10;

/// Sprache einer Datei, aus der Endung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sprache {
    C,
    Cpp,
}

/// Endungen für C (Header `.h` wie in `clib` und im Broker als C).
const ENDUNGEN_C: [&str; 2] = ["c", "h"];
/// Endungen für C++.
const ENDUNGEN_CPP: [&str; 13] = [
    "cc", "cp", "cpp", "cxx", "c++", "hh", "hpp", "hxx", "h++", "inl", "ipp", "tcc", "tpp",
];

impl Sprache {
    /// Sprache aus der Endung des Pfades (ohne Groß-/Kleinschreibung); `None`: weder C noch C++.
    pub fn aus_pfad(pfad: &str) -> Option<Sprache> {
        let name = pfad.rsplit(['/', '\\']).next().unwrap_or(pfad);
        let (stamm, endung) = name.rsplit_once('.')?;
        if stamm.is_empty() {
            return None;
        }
        let e = endung.to_ascii_lowercase();
        if ENDUNGEN_C.contains(&e.as_str()) {
            Some(Sprache::C)
        } else if ENDUNGEN_CPP.contains(&e.as_str()) {
            Some(Sprache::Cpp)
        } else {
            None
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Sprache::C => "C",
            Sprache::Cpp => "C++",
        }
    }

    fn grammatik(self) -> Language {
        match self {
            Sprache::C => tree_sitter_c::LANGUAGE.into(),
            Sprache::Cpp => tree_sitter_cpp::LANGUAGE.into(),
        }
    }
}

/// Art eines Symbols.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Art {
    Funktion,
    Makro,
    Typ,
    Struktur,
    Union,
    Aufzaehlung,
    Klasse,
}

impl Art {
    /// Englisch, wie die Antworten an das Modell.
    pub fn name(self) -> &'static str {
        match self {
            Art::Funktion => "function",
            Art::Makro => "macro",
            Art::Typ => "typedef",
            Art::Struktur => "struct",
            Art::Union => "union",
            Art::Aufzaehlung => "enum",
            Art::Klasse => "class",
        }
    }
}

/// Ein Symbol der Datei. Zeilen ab 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub art: Art,
    pub von: usize,
    pub bis: usize,
    /// Definition (mit Rumpf) oder nur Deklaration (Prototyp).
    pub definition: bool,
}

/// Eine `#include`-Anweisung.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Include {
    /// Text zwischen `"…"` oder `<…>`.
    pub ziel: String,
    /// `<…>`.
    pub system: bool,
    pub zeile: usize,
}

/// Ein Funktionsaufruf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aufruf {
    /// Name der gerufenen Funktion (bei `a->f(x)` und `a.f(x)`: `f`).
    pub name: String,
    pub zeile: usize,
    /// Funktion, in der der Aufruf steht.
    pub in_funktion: Option<String>,
}

/// Ergebnis für eine Datei.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quelle {
    pub sprache: Sprache,
    /// In Reihenfolge der Datei.
    pub symbole: Vec<Symbol>,
    pub includes: Vec<Include>,
    pub aufrufe: Vec<Aufruf>,
    /// Zeilen mit Fehlerknoten (höchstens [`MAX_FEHLER_ZEILEN`]).
    pub fehler_zeilen: Vec<usize>,
}

fn text(n: Node, quelle: &[u8]) -> String {
    n.utf8_text(quelle).unwrap_or_default().to_owned()
}

fn zeile(n: Node) -> usize {
    n.start_position().row + 1
}

/// Letzte Zeile eines Knotens; endet er am Anfang einer Zeile (Zeilenende von `#define`), die
/// Zeile davor.
fn bis_zeile(n: Node) -> usize {
    let e = n.end_position();
    if e.column == 0 && e.row > n.start_position().row {
        e.row
    } else {
        e.row + 1
    }
}

const NAMEN: [&str; 6] = [
    "identifier",
    "field_identifier",
    "type_identifier",
    "qualified_identifier",
    "destructor_name",
    "operator_name",
];

/// Name am Ende einer Deklaratorkette (`*f`, `f[3]`, `(f)`, `f(int)` …).
fn name_aus(n: Node, quelle: &[u8]) -> Option<String> {
    let mut d = n;
    for _ in 0..64 {
        if NAMEN.contains(&d.kind()) {
            return Some(text(d, quelle));
        }
        d = match d.child_by_field_name("declarator") {
            Some(i) => i,
            None if d.kind() == "parenthesized_declarator" => d.named_child(0)?,
            None => return None,
        };
    }
    None
}

/// Der `function_declarator` einer Kette, wenn sie eine Funktion deklariert (nicht einen
/// Funktionszeiger wie `int (*fp)(int)`: dort steht vor dem Namen eine Klammer).
fn funktions_deklarator(n: Node) -> Option<Node> {
    let mut d = n;
    for _ in 0..64 {
        match d.kind() {
            "function_declarator" => {
                let innen = d.child_by_field_name("declarator")?;
                return NAMEN.contains(&innen.kind()).then_some(d);
            }
            "pointer_declarator" | "reference_declarator" | "attributed_declarator" => {
                d = d.child_by_field_name("declarator").or_else(|| {
                    // reference_declarator hat kein Feld
                    let n = d.named_child_count();
                    (n > 0).then(|| d.named_child((n - 1) as u32)).flatten()
                })?;
            }
            _ => return None,
        }
    }
    None
}

/// Analysiert eine Datei. Ohne Baum (tree-sitter gibt auf): leeres Ergebnis mit Fehler in Zeile 1.
pub fn analysieren(text_der_datei: &str, sprache: Sprache) -> Quelle {
    let mut q = Quelle {
        sprache,
        symbole: Vec::new(),
        includes: Vec::new(),
        aufrufe: Vec::new(),
        fehler_zeilen: Vec::new(),
    };
    let mut p = Parser::new();
    if p.set_language(&sprache.grammatik()).is_err() {
        q.fehler_zeilen.push(1);
        return q;
    }
    let Some(baum) = p.parse(text_der_datei, None) else {
        q.fehler_zeilen.push(1);
        return q;
    };
    let quelle = text_der_datei.as_bytes();
    // Tiefe zuerst mit der umgebenden Funktion je Knoten
    let mut stapel: Vec<(Node, Option<usize>)> = vec![(baum.root_node(), None)];
    let mut funktionen: Vec<String> = Vec::new();
    while let Some((n, umgebend)) = stapel.pop() {
        let mut innen = umgebend;
        if n.is_error() || n.is_missing() {
            let z = zeile(n);
            if q.fehler_zeilen.len() < MAX_FEHLER_ZEILEN && !q.fehler_zeilen.contains(&z) {
                q.fehler_zeilen.push(z);
            }
        }
        match n.kind() {
            "function_definition" => {
                if let Some(name) = n
                    .child_by_field_name("declarator")
                    .and_then(|d| name_aus(d, quelle))
                {
                    q.symbole.push(Symbol {
                        name: name.clone(),
                        art: Art::Funktion,
                        von: zeile(n),
                        bis: bis_zeile(n),
                        definition: true,
                    });
                    funktionen.push(name);
                    innen = Some(funktionen.len() - 1);
                }
            }
            "declaration" | "field_declaration" => {
                let mut c = n.walk();
                for d in n.children_by_field_name("declarator", &mut c) {
                    if let Some(f) = funktions_deklarator(d) {
                        if let Some(name) = name_aus(f, quelle) {
                            q.symbole.push(Symbol {
                                name,
                                art: Art::Funktion,
                                von: zeile(n),
                                bis: bis_zeile(n),
                                definition: false,
                            });
                        }
                    }
                }
            }
            "preproc_def" | "preproc_function_def" => {
                if let Some(name) = n.child_by_field_name("name") {
                    q.symbole.push(Symbol {
                        name: text(name, quelle),
                        art: Art::Makro,
                        von: zeile(n),
                        bis: bis_zeile(n),
                        definition: true,
                    });
                }
            }
            "type_definition" => {
                let mut c = n.walk();
                for d in n.children_by_field_name("declarator", &mut c) {
                    if let Some(name) = name_aus(d, quelle) {
                        q.symbole.push(Symbol {
                            name,
                            art: Art::Typ,
                            von: zeile(n),
                            bis: bis_zeile(n),
                            definition: true,
                        });
                    }
                }
            }
            "struct_specifier" | "union_specifier" | "enum_specifier" | "class_specifier" => {
                if let (Some(name), Some(_)) =
                    (n.child_by_field_name("name"), n.child_by_field_name("body"))
                {
                    let art = match n.kind() {
                        "struct_specifier" => Art::Struktur,
                        "union_specifier" => Art::Union,
                        "enum_specifier" => Art::Aufzaehlung,
                        _ => Art::Klasse,
                    };
                    q.symbole.push(Symbol {
                        name: text(name, quelle),
                        art,
                        von: zeile(n),
                        bis: bis_zeile(n),
                        definition: true,
                    });
                }
            }
            "preproc_include" => {
                if let Some(pfad) = n.child_by_field_name("path") {
                    let roh = text(pfad, quelle);
                    let system = pfad.kind() == "system_lib_string";
                    let ziel = roh
                        .trim()
                        .trim_start_matches(['"', '<'])
                        .trim_end_matches(['"', '>'])
                        .to_owned();
                    if !ziel.is_empty() {
                        q.includes.push(Include {
                            ziel,
                            system,
                            zeile: zeile(n),
                        });
                    }
                }
            }
            "call_expression" => {
                if let Some(f) = n.child_by_field_name("function") {
                    let name = match f.kind() {
                        "identifier" | "qualified_identifier" => Some(text(f, quelle)),
                        "field_expression" => {
                            f.child_by_field_name("field").map(|x| text(x, quelle))
                        }
                        "template_function" => {
                            f.child_by_field_name("name").map(|x| text(x, quelle))
                        }
                        _ => None,
                    };
                    if let Some(name) = name {
                        q.aufrufe.push(Aufruf {
                            name,
                            zeile: zeile(n),
                            in_funktion: umgebend.map(|i| funktionen[i].clone()),
                        });
                    }
                }
            }
            _ => {}
        }
        let anzahl = n.child_count();
        for i in (0..anzahl).rev() {
            if let Some(k) = n.child(i) {
                stapel.push((k, innen));
            }
        }
    }
    q.symbole
        .sort_by(|a, b| (a.von, &a.name, a.art).cmp(&(b.von, &b.name, b.art)));
    q.includes.sort_by_key(|i| i.zeile);
    q.aufrufe
        .sort_by(|a, b| a.zeile.cmp(&b.zeile).then_with(|| a.name.cmp(&b.name)));
    q.fehler_zeilen.sort_unstable();
    q
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: &str = r#"#include "psb.h"
#include <windows.h>
#define PSB_MAX_ARGV 128
#define MIN(a, b) ((a) < (b) ? (a) : (b))

typedef struct Kette { int n; } Kette;
struct Eintrag { const char *name; };
enum Zustand { AN, AUS };
typedef int (*Rueckruf)(int);

int pruefen(const char *pfad);
static int *zeiger(void), zweite(int x);
int (*fp)(int);

static int pruefen_intern(Kette *k)
{
    return pruefen("x") + k->rueckruf(1) + MIN(1, 2);
}

int pruefen(const char *pfad)
{
    Kette k = { 0 };
    return pruefen_intern(&k) + strlen(pfad);
}
"#;

    #[test]
    fn c_symbole_includes_aufrufe() {
        let q = analysieren(C, Sprache::C);
        let s: Vec<(&str, &str, usize, bool)> = q
            .symbole
            .iter()
            .map(|s| (s.name.as_str(), s.art.name(), s.von, s.definition))
            .collect();
        assert_eq!(
            s,
            vec![
                ("PSB_MAX_ARGV", "macro", 3, true),
                ("MIN", "macro", 4, true),
                ("Kette", "typedef", 6, true),
                ("Kette", "struct", 6, true),
                ("Eintrag", "struct", 7, true),
                ("Zustand", "enum", 8, true),
                ("Rueckruf", "typedef", 9, true),
                ("pruefen", "function", 11, false),
                ("zeiger", "function", 12, false),
                ("zweite", "function", 12, false),
                ("pruefen_intern", "function", 15, true),
                ("pruefen", "function", 20, true),
            ]
        );
        assert_eq!(q.symbole[10].bis, 18);
        assert_eq!(
            q.includes,
            vec![
                Include {
                    ziel: "psb.h".into(),
                    system: false,
                    zeile: 1
                },
                Include {
                    ziel: "windows.h".into(),
                    system: true,
                    zeile: 2
                },
            ]
        );
        let a: Vec<(&str, usize, Option<&str>)> = q
            .aufrufe
            .iter()
            .map(|a| (a.name.as_str(), a.zeile, a.in_funktion.as_deref()))
            .collect();
        assert_eq!(
            a,
            vec![
                ("MIN", 17, Some("pruefen_intern")),
                ("pruefen", 17, Some("pruefen_intern")),
                ("rueckruf", 17, Some("pruefen_intern")),
                ("pruefen_intern", 23, Some("pruefen")),
                ("strlen", 23, Some("pruefen")),
            ]
        );
        assert!(q.fehler_zeilen.is_empty(), "{:?}", q.fehler_zeilen);
    }

    #[test]
    fn windows_makros_und_fehlerknoten() {
        let t = "static BOOL WINAPI Handler(DWORD art)\n{\n    return Stop(art);\n}\n\nint ok(void) { return 1 }\n";
        let q = analysieren(t, Sprache::C);
        let namen: Vec<&str> = q.symbole.iter().map(|s| s.name.as_str()).collect();
        assert!(namen.contains(&"ok"), "{namen:?}");
        assert!(!q.fehler_zeilen.is_empty());
        assert!(q.aufrufe.iter().any(|a| a.name == "Stop"));
    }

    #[test]
    fn cpp_klassen_und_methoden() {
        let t = "namespace n {\nclass Liste {\npublic:\n  int groesse() const { return z.size(); }\n  void neu();\n};\n}\nvoid n::Liste::neu() { std::sort(a, b); }\n";
        let q = analysieren(t, Sprache::Cpp);
        let s: Vec<(&str, &str, bool)> = q
            .symbole
            .iter()
            .map(|s| (s.name.as_str(), s.art.name(), s.definition))
            .collect();
        assert_eq!(
            s,
            vec![
                ("Liste", "class", true),
                ("groesse", "function", true),
                ("neu", "function", false),
                ("n::Liste::neu", "function", true),
            ]
        );
        assert!(q
            .aufrufe
            .iter()
            .any(|a| a.name == "std::sort" && a.in_funktion.as_deref() == Some("n::Liste::neu")));
    }

    #[test]
    fn sprache_aus_endung() {
        assert_eq!(Sprache::aus_pfad("a/b.c"), Some(Sprache::C));
        assert_eq!(Sprache::aus_pfad("B.H"), Some(Sprache::C));
        assert_eq!(Sprache::aus_pfad("x.hpp"), Some(Sprache::Cpp));
        assert_eq!(Sprache::aus_pfad(r"d\y.CPP"), Some(Sprache::Cpp));
        for p in ["a.rs", "Makefile", ".c", "c", "a.c.txt"] {
            assert_eq!(Sprache::aus_pfad(p), None, "{p}");
        }
    }
}
