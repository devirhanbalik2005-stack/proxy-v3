//! C und C++ mit tree-sitter (D-F2): Definitionen, Deklarationen, Includes und Aufrufe einer
//! Datei. Rust (T-1a) wertet `rust.rs` aus, mit Suchmustern aus Goose; das Ergebnis hat dieselbe
//! Form.
//!
//! tree-sitter erholt sich von Syntaxfehlern (etwa Windows-Makros wie `WINAPI`, die es nicht
//! kennt): Der Baum hat dann Fehlerknoten, die Definitionen darum herum werden trotzdem erkannt.
//! Die Zeilen der Fehlerknoten stehen in [`Quelle::fehler_zeilen`], damit die Antwort sagen kann,
//! dass dort etwas fehlen kann.

use tree_sitter::{Language, Node, Parser};

/// Höchstens so viele Zeilen mit Fehlerknoten werden je Datei gemerkt.
pub const MAX_FEHLER_ZEILEN: usize = 10;

/// Sprache einer Datei, aus der Endung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sprache {
    C,
    Cpp,
    Rust,
}

/// Endungen für C (Header `.h` wie in `clib` und im Broker als C).
const ENDUNGEN_C: [&str; 2] = ["c", "h"];
/// Endungen für C++.
const ENDUNGEN_CPP: [&str; 13] = [
    "cc", "cp", "cpp", "cxx", "c++", "hh", "hpp", "hxx", "h++", "inl", "ipp", "tcc", "tpp",
];

/// Endung des Dateinamens, klein geschrieben; `None` ohne Endung und bei `.name`.
fn endung(pfad: &str) -> Option<String> {
    let name = pfad.rsplit(['/', '\\']).next().unwrap_or(pfad);
    let (stamm, endung) = name.rsplit_once('.')?;
    (!stamm.is_empty()).then(|| endung.to_ascii_lowercase())
}

impl Sprache {
    /// C oder C++ aus der Endung des Pfades (ohne Groß-/Kleinschreibung); `None`: weder C noch C++.
    /// Danach richten sich `includes`, `check_usage`, die Formprüfung und der Kontext, die alle nur
    /// C und C++ kennen; für `symbols` und `callers` gilt [`Sprache::im_index`].
    pub fn aus_pfad(pfad: &str) -> Option<Sprache> {
        let e = endung(pfad)?;
        if ENDUNGEN_C.contains(&e.as_str()) {
            Some(Sprache::C)
        } else if ENDUNGEN_CPP.contains(&e.as_str()) {
            Some(Sprache::Cpp)
        } else {
            None
        }
    }

    /// Wie [`Sprache::aus_pfad`], dazu Rust (`.rs`): was `symbols` und `callers` lesen.
    pub fn im_index(pfad: &str) -> Option<Sprache> {
        if endung(pfad)? == "rs" {
            Some(Sprache::Rust)
        } else {
            Sprache::aus_pfad(pfad)
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Sprache::C => "C",
            Sprache::Cpp => "C++",
            Sprache::Rust => "Rust",
        }
    }

    fn grammatik(self) -> Language {
        match self {
            Sprache::C => tree_sitter_c::LANGUAGE.into(),
            Sprache::Cpp => tree_sitter_cpp::LANGUAGE.into(),
            Sprache::Rust => crate::rust::grammatik(),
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
    /// Rust: `trait`.
    Merkmal,
    /// Rust: `impl`-Block.
    Umsetzung,
    /// Rust: `type A = …`.
    Typname,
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
            Art::Merkmal => "trait",
            Art::Umsetzung => "impl",
            Art::Typname => "type",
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
    /// Nur Rust: der Typ oder das Merkmal einer Methode, bei `impl A for B` das Merkmal `A`.
    pub zu: Option<String>,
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
    /// Nur Rust: ein Name vor einer runden Klammer in den Argumenten eines Makros. Dort gibt es
    /// keine Aufrufknoten; meist ist es ein Aufruf, sicher ist es nicht.
    pub in_makros: Vec<Aufruf>,
    /// Zeilen mit Fehlerknoten (höchstens [`MAX_FEHLER_ZEILEN`]).
    pub fehler_zeilen: Vec<usize>,
}

pub(crate) fn text(n: Node, quelle: &[u8]) -> String {
    n.utf8_text(quelle).unwrap_or_default().to_owned()
}

pub(crate) fn zeile(n: Node) -> usize {
    n.start_position().row + 1
}

/// Letzte Zeile eines Knotens; endet er am Anfang einer Zeile (Zeilenende von `#define`), die
/// Zeile davor.
pub(crate) fn bis_zeile(n: Node) -> usize {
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
        in_makros: Vec::new(),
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
        // Die Knoten von Rust wertet `rust.rs` aus; hier zählen nur die Fehlerknoten
        let kind = if sprache == Sprache::Rust {
            ""
        } else {
            n.kind()
        };
        match kind {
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
                        zu: None,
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
                                zu: None,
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
                        zu: None,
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
                            zu: None,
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
                        zu: None,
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
    if sprache == Sprache::Rust {
        crate::rust::auswerten(baum.root_node(), quelle, &mut q);
    }
    q.symbole
        .sort_by(|a, b| (a.von, &a.name, a.art).cmp(&(b.von, &b.name, b.art)));
    q.includes.sort_by_key(|i| i.zeile);
    for v in [&mut q.aufrufe, &mut q.in_makros] {
        v.sort_by(|a, b| a.zeile.cmp(&b.zeile).then_with(|| a.name.cmp(&b.name)));
    }
    q.fehler_zeilen.sort_unstable();
    q
}

/// Eine Klammer ohne Gegenstück ([`klammern`]). Zeilen und Spalten ab 1, Spalten in Zeichen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Klammerfehler {
    /// Bis zum Ende der Datei nicht geschlossen.
    Offen {
        klammer: char,
        zeile: usize,
        spalte: usize,
    },
    /// Schließt nichts, oder schließt eine andere Klammer, als zuletzt geöffnet wurde (`statt`:
    /// diese und ihre Zeile).
    Unpassend {
        klammer: char,
        zeile: usize,
        spalte: usize,
        statt: Option<(char, usize)>,
    },
}

/// Erste Klammer `(`, `[` oder `{` ohne Gegenstück. Klammern in Strings, Zeichen, Kommentaren und
/// Makrotexten zählen nicht; das entscheidet die Grammatik.
///
/// Die Fehlerknoten von tree-sitter ([`Quelle::fehler_zeilen`]) taugen dafür nicht: Makros wie
/// `CLIB_TEST(name) { … }` ergeben sie auch in fehlerfreiem Code (42 von 94 Dateien, ADR-042).
/// Mit `#else` oder `#elif` darf dieselbe Klammer zweimal dastehen: Dann zählt ein Befund nur, wenn
/// die Datei weder mit den ersten noch mit den letzten Zweigen allein aufgeht.
pub fn klammern(text_der_datei: &str, sprache: Sprache) -> Option<Klammerfehler> {
    // Header von C++ enden oft auf `.h`; nur diese Grammatik kennt Raw-Strings
    let sprache = if text_der_datei.contains("R\"") {
        Sprache::Cpp
    } else {
        sprache
    };
    let befund = klammern_zaehlen(text_der_datei, sprache)?;
    let Some((erste, letzte)) = zweige(text_der_datei) else {
        return Some(befund);
    };
    klammern_zaehlen(&letzte, sprache)?;
    klammern_zaehlen(&erste, sprache)
}

/// Der Text nur mit dem ersten und nur mit dem letzten Zweig jeder Bedingung des Präprozessors; die
/// Zeilen der anderen sind leer, damit die Nummern stimmen. `None`: Es gibt keine zweiten Zweige.
fn zweige(text_der_datei: &str) -> Option<(String, String)> {
    // Je Bedingung die Zahl ihrer Zweige; je Zeile die offenen Bedingungen mit dem Zweig, in dem sie steht
    let mut zahl: Vec<usize> = Vec::new();
    let mut offen: Vec<(usize, usize)> = Vec::new();
    let mut zeilen: Vec<(&str, Vec<(usize, usize)>)> = Vec::new();
    for z in text_der_datei.split('\n') {
        let direktive = z.trim_start().strip_prefix('#').map_or("", str::trim_start);
        if direktive.starts_with("if") {
            offen.push((zahl.len(), 0));
            zahl.push(1);
        } else if direktive.starts_with("el") {
            if let Some((bedingung, zweig)) = offen.last_mut() {
                *zweig += 1;
                zahl[*bedingung] += 1;
            }
        }
        // Die Direktiven selbst bleiben weg: Ohne ihre Zweige ergäben sie keinen Sinn
        let sichtbar = if ["if", "el", "endif"]
            .iter()
            .any(|d| direktive.starts_with(d))
        {
            ""
        } else {
            z
        };
        zeilen.push((sichtbar, offen.clone()));
        if direktive.starts_with("endif") {
            offen.pop();
        }
    }
    if zahl.iter().all(|n| *n == 1) {
        return None;
    }
    let nur = |letzter: bool| {
        zeilen
            .iter()
            .map(|(z, in_zweigen)| {
                let da = in_zweigen
                    .iter()
                    .all(|(b, zweig)| *zweig == if letzter { zahl[*b] - 1 } else { 0 });
                if da {
                    *z
                } else {
                    ""
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    Some((nur(false), nur(true)))
}

fn klammern_zaehlen(text_der_datei: &str, sprache: Sprache) -> Option<Klammerfehler> {
    let mut p = Parser::new();
    p.set_language(&sprache.grammatik()).ok()?;
    let baum = p.parse(text_der_datei, None)?;
    let stelle = |n: Node| {
        let anfang = n.start_byte() - n.start_position().column;
        let spalte = text_der_datei
            .get(anfang..n.start_byte())
            .map_or(0, |v| v.chars().count());
        (zeile(n), spalte + 1)
    };
    let mut offen: Vec<(char, Node)> = Vec::new();
    let mut stapel = vec![baum.root_node()];
    while let Some(n) = stapel.pop() {
        let zahl = n.child_count();
        if zahl > 0 {
            stapel.extend((0..zahl).rev().filter_map(|i| n.child(i)));
            continue;
        }
        if n.is_missing() {
            continue;
        }
        let (klammer, auf) = match n.kind() {
            "(" => ('(', None),
            "[" => ('[', None),
            "{" => ('{', None),
            ")" => (')', Some('(')),
            "]" => (']', Some('[')),
            "}" => ('}', Some('{')),
            _ => continue,
        };
        let Some(auf) = auf else {
            offen.push((klammer, n));
            continue;
        };
        let zuletzt = offen.pop();
        if zuletzt.is_none_or(|(k, _)| k != auf) {
            let (zeile, spalte) = stelle(n);
            return Some(Klammerfehler::Unpassend {
                klammer,
                zeile,
                spalte,
                statt: zuletzt.map(|(k, o)| (k, self::zeile(o))),
            });
        }
    }
    let (klammer, n) = offen.pop()?;
    let (zeile, spalte) = stelle(n);
    Some(Klammerfehler::Offen {
        klammer,
        zeile,
        spalte,
    })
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

    fn offen(klammer: char, zeile: usize, spalte: usize) -> Option<Klammerfehler> {
        Some(Klammerfehler::Offen {
            klammer,
            zeile,
            spalte,
        })
    }

    #[test]
    fn klammern_ohne_gegenstueck() {
        assert_eq!(klammern(C, Sprache::C), None);
        assert_eq!(
            klammern("int f(void)\n{\n    return 1;\n", Sprache::C),
            offen('{', 2, 1)
        );
        assert_eq!(
            klammern("int f(void)\n{\n    return 1;\n}\n}\n", Sprache::C),
            Some(Klammerfehler::Unpassend {
                klammer: '}',
                zeile: 5,
                spalte: 1,
                statt: None
            })
        );
        // Spalte in Zeichen, nicht in Bytes
        assert_eq!(
            klammern("int f(void)\n{\n    /* äö */ g(1;\n}\n", Sprache::C),
            Some(Klammerfehler::Unpassend {
                klammer: '}',
                zeile: 4,
                spalte: 1,
                statt: Some(('(', 3))
            })
        );
        assert_eq!(klammern("/* äö */ int a[3;", Sprache::C), offen('[', 1, 15));
    }

    #[test]
    fn klammern_ohne_fehlalarm() {
        for (text, sprache) in [
            ("", Sprache::C),
            (
                "/* ({[ */ // )]}\nconst char *s = \"({[\"; char c = '{';\n",
                Sprache::C,
            ),
            ("#define AUF {\n#define ZU }\nint a;\n", Sprache::C),
            (
                "CLIB_TEST(name)\n{\n    CLIB_CHECK(1 == 1);\n}\n",
                Sprache::C,
            ),
            ("extern \"C\" {\nint f(void);\n}\n", Sprache::C),
            // Beide Zweige öffnen dieselbe Klammer
            (
                "#ifdef A\nint f(void) {\n#else\nint f(int a) {\n#endif\n    return 1;\n}\n",
                Sprache::C,
            ),
            // Nur ein Zweig ist Code
            (
                "#if 0\nalt (\n#elif 1\nint a[2];\n#else\nint b;\n#endif\n",
                Sprache::C,
            ),
            (
                "template <typename T> struct S { std::vector<std::vector<int>> v{}; };\n\
                 auto l = [](int a) { return a; };\n",
                Sprache::Cpp,
            ),
            // Ein Header von C++ heißt oft `.h`
            ("const char *r = R\"x(({[)x\";\n", Sprache::C),
        ] {
            assert_eq!(klammern(text, sprache), None, "{text}");
        }
        assert_eq!(
            klammern("auto l = [](int a) { return a; ;\n", Sprache::Cpp),
            offen('{', 1, 20)
        );
        assert_eq!(
            klammern(
                "#ifdef A\nint a;\n#else\nint b;\n#endif\nint f(void)\n{\n",
                Sprache::C
            ),
            offen('{', 7, 1)
        );
    }

    /// Der Broker als Bestand aus echtem C: kein Befund; fehlt eine Klammer, fast immer einer.
    #[test]
    fn klammern_im_quelltext_des_brokers() {
        let mut ordner =
            vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../broker")];
        let (mut dateien, mut entfernt, mut gefunden) = (0, 0, 0);
        while let Some(o) = ordner.pop() {
            for e in std::fs::read_dir(&o).expect("broker") {
                let p = e.expect("Eintrag").path();
                if p.is_dir() {
                    ordner.push(p);
                    continue;
                }
                let Some(s) = Sprache::aus_pfad(&p.to_string_lossy()) else {
                    continue;
                };
                let Ok(text) = std::fs::read_to_string(&p) else {
                    continue;
                };
                assert_eq!(klammern(&text, s), None, "{}", p.display());
                dateien += 1;
                for zu in ['}', ')'] {
                    let stellen: Vec<usize> = text.match_indices(zu).map(|(i, _)| i).collect();
                    let Some(&i) = stellen.get(stellen.len() / 2) else {
                        continue;
                    };
                    let mut kaputt = text.clone();
                    kaputt.remove(i);
                    entfernt += 1;
                    let befund = klammern(&kaputt, s).is_some();
                    gefunden += usize::from(befund);
                    if !befund {
                        let zeile = text[..i].matches('\n').count();
                        println!("{zu} {}: {:?}", p.display(), text.lines().nth(zeile));
                    }
                }
            }
        }
        assert!(dateien >= 10, "{dateien}");
        assert!(gefunden * 100 >= entfernt * 80, "{gefunden} von {entfernt}");
    }
}
