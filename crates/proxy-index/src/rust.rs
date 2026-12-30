//! Rust mit tree-sitter: Definitionen und Aufrufe einer Datei für `symbols` und `callers` (T-1a,
//! ADR-045).
//!
//! **Herkunft:** Die Suchmuster [`GOOSE_FUNKTIONEN`], [`GOOSE_TYPEN`] und [`GOOSE_AUFRUFE`] stehen
//! unverändert in Goose, Commit `250d77def390b48065d22aa8841e1404361b69d8`,
//! `crates/goose/src/agents/platform_extensions/analyze/languages.rs` (Apache License 2.0). Das
//! Auswerten der Muster ([`treffer`]) und die Suche nach dem umgebenden Element ([`umgebend`]) sind
//! aus `parser.rs` im selben Ordner übernommen und angepasst: nur Rust, Ergebnis als
//! [`Quelle`], Zeilenbereich des ganzen Elements, Muster nur einmal übersetzt, der Typ eines `impl`
//! aus den Feldern der Grammatik.
//!
//! **Ergänzt** ([`EIGENE_FUNKTIONEN`] und folgende): Methoden ohne Rumpf, Makros, Typnamen, Unions,
//! `impl` für Typen mit Parametern, Aufrufe mit `::<T>`, Makros mit Pfad. In den Argumenten eines
//! Makros gibt es keine Aufrufknoten, dort stehen nur einzelne Zeichen: Ein Name direkt vor einer
//! runden Klammer kommt getrennt nach [`Quelle::in_makros`].

use std::sync::OnceLock;

use tree_sitter::{Language, Node, Query, QueryCursor, StreamingIterator};

use crate::quelle::{bis_zeile, text, zeile, Art, Aufruf, Quelle, Sprache, Symbol};

// Aus Goose, unverändert
const GOOSE_FUNKTIONEN: &str = r#"
                (function_item name: (identifier) @name)
            "#;
const GOOSE_TYPEN: &str = r#"
                (impl_item type: (type_identifier) @name)
                (struct_item name: (type_identifier) @name)
                (trait_item name: (type_identifier) @name)
                (enum_item name: (type_identifier) @name)
            "#;
const GOOSE_AUFRUFE: &str = r#"
                (call_expression function: (identifier) @name)
                (call_expression function: (field_expression field: (field_identifier) @name))
                (call_expression function: (scoped_identifier) @name)
                (macro_invocation macro: (identifier) @name)
            "#;

// Eigene Ergänzungen
const EIGENE_FUNKTIONEN: &str = "(function_signature_item name: (identifier) @name)
(macro_definition name: (identifier) @name)";
const EIGENE_TYPEN: &str = "(impl_item type: (generic_type) @name)
(impl_item type: (scoped_type_identifier) @name)
(union_item name: (type_identifier) @name)
(type_item name: (type_identifier) @name)";
const EIGENE_AUFRUFE: &str = "(call_expression function: (generic_function function: (identifier) @name))
(call_expression function: (generic_function function: (field_expression field: (field_identifier) @name)))
(call_expression function: (generic_function function: (scoped_identifier) @name))
(macro_invocation macro: (scoped_identifier) @name)";

struct Muster {
    funktionen: Query,
    typen: Query,
    aufrufe: Query,
}

pub(crate) fn grammatik() -> Language {
    tree_sitter_rust::LANGUAGE.into()
}

/// Die übersetzten Muster. `None`: Grammatik und Muster passen nicht zusammen (ein Test prüft es).
fn muster() -> Option<&'static Muster> {
    static MUSTER: OnceLock<Option<Muster>> = OnceLock::new();
    MUSTER
        .get_or_init(|| {
            let g = grammatik();
            let q = |a: &str, b: &str| Query::new(&g, &format!("{a}\n{b}")).ok();
            Some(Muster {
                funktionen: q(GOOSE_FUNKTIONEN, EIGENE_FUNKTIONEN)?,
                typen: q(GOOSE_TYPEN, EIGENE_TYPEN)?,
                aufrufe: q(GOOSE_AUFRUFE, EIGENE_AUFRUFE)?,
            })
        })
        .as_ref()
}

/// Alle Stellen eines Musters (Schleife aus Goose, `extract_functions` und folgende).
fn treffer(query: &Query, wurzel: Node, quelle: &[u8], mut fuer: impl FnMut(Node)) {
    let mut cursor = QueryCursor::new();
    let mut gefunden = cursor.matches(query, wurzel, quelle);
    while let Some(m) = gefunden.next() {
        for c in m.captures() {
            fuer(c.node);
        }
    }
}

/// Nächstes umgebendes Element einer der `arten` (aus Goose, `find_enclosing_fn`).
fn umgebend<'a>(n: Node<'a>, arten: &[&str]) -> Option<Node<'a>> {
    let mut k = n;
    while let Some(eltern) = k.parent() {
        if arten.contains(&eltern.kind()) {
            return Some(eltern);
        }
        k = eltern;
    }
    None
}

/// Pfad ohne Typargumente und Leerraum: `Vec::<u8>::new` wird `Vec::new`.
fn pfad(n: Node, quelle: &[u8]) -> String {
    match n.kind() {
        "scoped_identifier" | "scoped_type_identifier" => {
            let feld = |f: &str| {
                n.child_by_field_name(f)
                    .map(|x| pfad(x, quelle))
                    .unwrap_or_default()
            };
            match (feld("path"), feld("name")) {
                (p, name) if p.is_empty() => name,
                (p, name) => format!("{p}::{name}"),
            }
        }
        "generic_type" => n
            .child_by_field_name("type")
            .map(|x| pfad(x, quelle))
            .unwrap_or_default(),
        // `<T as Merkmal>::f`
        "bracketed_type" => String::new(),
        _ => text(n, quelle),
    }
}

/// Typ oder Merkmal, zu dem eine Methode gehört. Eine Funktion in einer Funktion gehört zu keinem.
fn zugehoerig(n: Node, quelle: &[u8]) -> Option<String> {
    let e = umgebend(n, &["impl_item", "trait_item", "function_item"])?;
    let typ = match e.kind() {
        "impl_item" => e.child_by_field_name("type")?,
        "trait_item" => e.child_by_field_name("name")?,
        _ => return None,
    };
    Some(pfad(typ, quelle)).filter(|t| !t.is_empty())
}

fn umgebende_funktion(n: Node, quelle: &[u8]) -> Option<String> {
    let f = umgebend(n, &["function_item"])?;
    f.child_by_field_name("name").map(|x| text(x, quelle))
}

fn art(kind: &str) -> Option<Art> {
    Some(match kind {
        "function_item" | "function_signature_item" => Art::Funktion,
        "macro_definition" => Art::Makro,
        "struct_item" => Art::Struktur,
        "union_item" => Art::Union,
        "enum_item" => Art::Aufzaehlung,
        "trait_item" => Art::Merkmal,
        "impl_item" => Art::Umsetzung,
        "type_item" => Art::Typname,
        _ => return None,
    })
}

/// Name direkt vor einer runden Klammer in den Argumenten eines Makros, mit seinem Pfad davor.
fn aufruf_im_makro(kinder: &[Node], i: usize, quelle: &[u8]) -> Option<Aufruf> {
    let n = *kinder.get(i).filter(|n| n.kind() == "identifier")?;
    kinder
        .get(i + 1)
        .filter(|k| k.kind() == "token_tree" && quelle.get(k.start_byte()) == Some(&b'('))?;
    let mut name = text(n, quelle);
    let mut davor = &kinder[..i];
    while let [rest @ .., teil, trenner] = davor {
        if trenner.kind() != "::"
            || !matches!(teil.kind(), "identifier" | "self" | "super" | "crate")
        {
            break;
        }
        name = format!("{}::{name}", text(*teil, quelle));
        davor = rest;
    }
    Some(Aufruf {
        name,
        zeile: zeile(n),
        in_funktion: umgebende_funktion(n, quelle),
    })
}

/// Füllt `q` aus dem Baum einer Rust-Datei (Fehlerknoten zählt [`crate::quelle::analysieren`]).
pub(crate) fn auswerten(wurzel: Node, quelle: &[u8], q: &mut Quelle) {
    debug_assert_eq!(q.sprache, Sprache::Rust);
    let Some(m) = muster() else {
        q.fehler_zeilen.push(1);
        return;
    };
    for query in [&m.funktionen, &m.typen] {
        treffer(query, wurzel, quelle, |n| {
            let Some(ganz) = n.parent() else { return };
            let Some(art) = art(ganz.kind()) else { return };
            let zu = match art {
                Art::Funktion => zugehoerig(ganz, quelle),
                Art::Umsetzung => ganz.child_by_field_name("trait").map(|t| {
                    text(t, quelle)
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                }),
                _ => None,
            };
            q.symbole.push(Symbol {
                name: pfad(n, quelle),
                art,
                von: zeile(ganz),
                bis: bis_zeile(ganz),
                definition: ganz.kind() != "function_signature_item",
                zu,
            });
        });
    }
    treffer(&m.aufrufe, wurzel, quelle, |n| {
        q.aufrufe.push(Aufruf {
            name: pfad(n, quelle),
            zeile: zeile(n),
            in_funktion: umgebende_funktion(n, quelle),
        });
    });
    // Argumente von Makros, ohne Attribute (`#[cfg(all(…))]`)
    let mut stapel = vec![wurzel];
    while let Some(n) = stapel.pop() {
        if matches!(n.kind(), "attribute_item" | "inner_attribute_item") {
            continue;
        }
        let kinder: Vec<Node> = n.children(&mut n.walk()).collect();
        if n.kind() == "token_tree" {
            q.in_makros
                .extend((0..kinder.len()).filter_map(|i| aufruf_im_makro(&kinder, i, quelle)));
        }
        stapel.extend(kinder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quelle::analysieren;

    const R: &str = r#"use std::fmt;

macro_rules! doppelt {
    ($x:expr) => {
        verdoppeln($x)
    };
}

pub trait Regel {
    fn name(&self) -> String;
    fn passt(&self, s: &str) -> bool {
        s == self.name()
    }
}

#[derive(Debug, Clone)]
pub struct Satz<T> {
    werte: Vec<T>,
}

type Kurz = Satz<u8>;

impl<T> Satz<T> {
    pub fn neu() -> Self {
        fn innen() -> usize {
            grenze()
        }
        let werte = Vec::<T>::with_capacity(innen());
        Self { werte }
    }
}

impl<T: fmt::Debug> fmt::Display for Satz<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.werte)
    }
}

enum Farbe { Rot }
union Bits { a: u32, b: f32 }

#[cfg(all(test, not(windows)))]
fn pruefe(s: &str) {
    let v = serde_json::from_str::<u8>(s);
    let w: Vec<u8> = s.bytes().collect::<Vec<_>>();
    std::println!("{}", s);
    assert_eq!(crate::farbe::lesen(s), Some(v.unwrap()));
    <u8 as Regel>::name(&w[0]);
    s.lines().for_each(drucken);
}
"#;

    fn aufrufe(v: &[Aufruf]) -> Vec<(&str, usize, Option<&str>)> {
        v.iter()
            .map(|a| (a.name.as_str(), a.zeile, a.in_funktion.as_deref()))
            .collect()
    }

    #[test]
    fn muster_passen_zur_grammatik() {
        assert!(muster().is_some());
        let q = analysieren(R, Sprache::Rust);
        assert!(q.fehler_zeilen.is_empty(), "{:?}", q.fehler_zeilen);
        assert!(q.includes.is_empty());
    }

    #[test]
    fn symbole() {
        let q = analysieren(R, Sprache::Rust);
        type Zeile<'a> = (&'a str, &'a str, Option<&'a str>, usize, usize, bool);
        let s: Vec<Zeile> = q
            .symbole
            .iter()
            .map(|s| {
                let zu = s.zu.as_deref();
                (
                    s.name.as_str(),
                    s.art.name(),
                    zu,
                    s.von,
                    s.bis,
                    s.definition,
                )
            })
            .collect();
        assert_eq!(
            s,
            vec![
                ("doppelt", "macro", None, 3, 7, true),
                ("Regel", "trait", None, 9, 14, true),
                ("name", "function", Some("Regel"), 10, 10, false),
                ("passt", "function", Some("Regel"), 11, 13, true),
                ("Satz", "struct", None, 17, 19, true),
                ("Kurz", "type", None, 21, 21, true),
                ("Satz", "impl", None, 23, 31, true),
                ("neu", "function", Some("Satz"), 24, 30, true),
                // eine Funktion in einer Methode gehört nicht zum Typ
                ("innen", "function", None, 25, 27, true),
                ("Satz", "impl", Some("fmt::Display"), 33, 37, true),
                ("fmt", "function", Some("Satz"), 34, 36, true),
                ("Farbe", "enum", None, 39, 39, true),
                ("Bits", "union", None, 40, 40, true),
                ("pruefe", "function", None, 43, 50, true),
            ]
        );
    }

    #[test]
    fn aufrufe_und_makros() {
        let q = analysieren(R, Sprache::Rust);
        assert_eq!(
            aufrufe(&q.aufrufe),
            vec![
                ("name", 12, Some("passt")),
                ("grenze", 26, Some("innen")),
                ("Vec::with_capacity", 28, Some("neu")),
                ("innen", 28, Some("neu")),
                ("write", 35, Some("fmt")),
                ("serde_json::from_str", 44, Some("pruefe")),
                ("bytes", 45, Some("pruefe")),
                ("collect", 45, Some("pruefe")),
                ("std::println", 46, Some("pruefe")),
                ("assert_eq", 47, Some("pruefe")),
                ("name", 48, Some("pruefe")),
                ("for_each", 49, Some("pruefe")),
                ("lines", 49, Some("pruefe")),
            ]
        );
        // ohne die Attribute `derive(…)` und `cfg(all(…))`
        assert_eq!(
            aufrufe(&q.in_makros),
            vec![
                ("verdoppeln", 5, None),
                ("Some", 47, Some("pruefe")),
                ("crate::farbe::lesen", 47, Some("pruefe")),
                ("unwrap", 47, Some("pruefe")),
            ]
        );
    }

    #[test]
    fn kaputter_code_nennt_die_stelle() {
        let q = analysieren(
            "fn a() {\n    b(;\n}\n\nfn c() {\n    d();\n}\n",
            Sprache::Rust,
        );
        assert!(!q.fehler_zeilen.is_empty());
        assert!(q.symbole.iter().any(|s| s.name == "c"), "{:?}", q.symbole);
        assert!(q.aufrufe.iter().any(|a| a.name == "d"));
    }
}
