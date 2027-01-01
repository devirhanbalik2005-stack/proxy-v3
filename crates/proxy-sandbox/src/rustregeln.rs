//! Regeln des Projekts, die `rustc` nicht kennt (ADR-052): der Abgleich mit `Cargo.lock` und das Verbot
//! von `unwrap()` und `expect()` aus `[lints.clippy]`.
//!
//! `cargo` und Clippy laufen nie im Container; Clippy startet dort auch nicht (ADR-048, Belege). Der Kern
//! liest darum selbst, was sich ohne Typen sicher sagen lässt. Ein Verstoß ist ein Fehler wie einer von
//! `rustc` und steht mit ihm in derselben Antwort.
//!
//! - **`Cargo.lock`:** Fehlt die Datei, gilt die Regel nicht. Sonst müssen für jedes eigene Paket Version
//!   und Namen der Abhängigkeiten stimmen, sortiert wie bei Cargo: Daran scheitert `cargo --locked`.
//!   Versionen fremder Pakete vergleicht der Kern nicht.
//! - **`unwrap_used`, `expect_used`:** nur, wenn `Cargo.toml` sie nennt, mit `deny` oder `forbid` oder mit
//!   `warn` zusammen mit `-Dwarnings` im Rezept. Im Zweifel meldet die Regel nichts: wenn das Paket sie irgendwo
//!   ausnimmt, wenn eine `clippy.toml` sie nennt, oder wenn das Projekt eine eigene Funktion dieses Namens hat.

use std::collections::{BTreeMap, BTreeSet};

use toml::{Table, Value};

use crate::diagnose::{Diagnose, Schwere};
use crate::rustprojekt::{Projekt, CARGO_TOML};

/// Datei mit den genauen Versionen aller Pakete.
pub const CARGO_LOCK: &str = "Cargo.lock";
/// Dateien im Arbeitsordner, die das Rezept nur für diese Regeln liest.
pub const REGELDATEIEN: [&str; 3] = [CARGO_LOCK, "clippy.toml", ".clippy.toml"];

/// Ein Verstoß: Index in [`Projekt::pakete`] und die Meldung für das Modell.
pub type Verstoss = (usize, Diagnose);

fn fehler(datei: &str, stelle: Option<(u32, u32)>, text: &str) -> Diagnose {
    Diagnose::neu(
        Some(datei),
        stelle.map(|s| s.0),
        stelle.map(|s| s.1),
        Schwere::Fehler,
        text,
    )
}

fn tabelle(inhalt: Option<&[u8]>) -> Option<Table> {
    std::str::from_utf8(inhalt?).ok()?.parse().ok()
}

fn mit_ordner(ordner: &str, rest: &str) -> String {
    if ordner.is_empty() {
        rest.to_owned()
    } else {
        format!("{ordner}/{rest}")
    }
}

/// Die Dateien eines Laufs, nach Namen im Arbeitsordner.
pub struct Regeln<'a> {
    projekt: &'a Projekt,
    inhalt: BTreeMap<&'a str, &'a [u8]>,
    wurzel: Table,
    /// `Cargo.toml` je Paket.
    angaben: Vec<Option<Table>>,
}

impl<'a> Regeln<'a> {
    pub fn neu(dateien: &'a [(String, Vec<u8>)], projekt: &'a Projekt) -> Regeln<'a> {
        let inhalt: BTreeMap<&str, &[u8]> = dateien
            .iter()
            .map(|(n, d)| (n.as_str(), d.as_slice()))
            .collect();
        let lesen = |n: &str| tabelle(inhalt.get(n).copied());
        Regeln {
            projekt,
            wurzel: lesen(CARGO_TOML).unwrap_or_default(),
            angaben: projekt
                .pakete
                .iter()
                .map(|p| lesen(&mit_ordner(&p.ordner, CARGO_TOML)))
                .collect(),
            inhalt,
        }
    }

    /// Passt `Cargo.lock` zu den `Cargo.toml` der Pakete des Rezepts?
    pub fn lock(&self) -> Vec<Verstoss> {
        let Some(roh) = self.inhalt.get(CARGO_LOCK).copied() else {
            return Vec::new();
        };
        let text = std::str::from_utf8(roh).unwrap_or_default();
        let Some(lock) = tabelle(Some(roh)) else {
            return vec![(0, fehler(CARGO_LOCK, None, "the file is not valid TOML"))];
        };
        let eintraege: Vec<&Table> = lock
            .get("package")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_table)
            .collect();
        let mut versionen: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for e in &eintraege {
            if let (Some(n), Some(v)) = (feld(e, "name"), feld(e, "version")) {
                versionen.entry(n).or_default().push(v);
            }
        }
        let mut aus = Vec::new();
        for (i, t) in self.angaben.iter().enumerate() {
            let Some(t) = t else { continue };
            let p = &self.projekt.pakete[i];
            let eintrag = eintraege
                .iter()
                .find(|e| !e.contains_key("source") && feld(e, "name") == Some(&p.name));
            let Some(eintrag) = eintrag else {
                let text = format!(
                    "the package `{}` has no [[package]] entry, and `cargo --locked` fails without it",
                    p.name
                );
                aus.push((i, fehler(CARGO_LOCK, None, &text)));
                continue;
            };
            let stelle = zeile_des_pakets(text, &p.name).map(|z| (z, 1));
            let mut melden = |text: String| aus.push((i, fehler(CARGO_LOCK, stelle, &text)));
            if let (Some(soll), Some(ist)) = (self.version(t), feld(eintrag, "version")) {
                if soll != ist {
                    melden(format!(
                        "package `{}` has version {soll} in its {CARGO_TOML}, but {ist} here",
                        p.name
                    ));
                }
            }
            let Some(soll) = self.abhaengigkeiten(t) else {
                continue;
            };
            let zeilen: Vec<&str> = eintrag
                .get("dependencies")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let namen: Vec<&str> = zeilen
                .iter()
                .map(|z| z.split(' ').next().unwrap_or(z))
                .collect();
            let ist: BTreeSet<&str> = namen.iter().copied().collect();
            for n in soll.iter().filter(|n| !ist.contains(n.as_str())) {
                match versionen.get(n.as_str()).map(Vec::as_slice) {
                    None => melden(format!(
                        "package `{}` needs `{n}`, and this file has no package `{n}`; use a package \
                         that is already in it",
                        p.name
                    )),
                    Some(v) => {
                        let zeile = match v {
                            [_] => n.clone(),
                            _ => format!("{n} <one of {}>", v.join(", ")),
                        };
                        melden(format!(
                            "package `{}` needs `{n}` in its {CARGO_TOML}; add the line \"{zeile}\", to \
                             the dependencies of this entry, in alphabetical order",
                            p.name
                        ));
                    }
                }
            }
            for n in ist.iter().filter(|n| !soll.contains(**n)) {
                melden(format!(
                    "package `{}` does not need `{n}` any more; remove the line \"{n}\" from the \
                     dependencies of this entry",
                    p.name
                ));
            }
            if !namen.is_sorted() {
                melden(format!(
                    "the dependencies of package `{}` are not in alphabetical order",
                    p.name
                ));
            }
        }
        aus
    }

    fn version<'t>(&'t self, t: &'t Table) -> Option<&'t str> {
        let v = t.get("package")?.get("version")?;
        if v.get("workspace").and_then(Value::as_bool) == Some(true) {
            return self
                .wurzel
                .get("workspace")?
                .get("package")?
                .get("version")?
                .as_str();
        }
        v.as_str()
    }

    /// Namen aller Abhängigkeiten, auch der wahlweisen und der für andere Systeme: Alle stehen in
    /// `Cargo.lock`. `None`: eine Angabe, die der Kern nicht versteht.
    fn abhaengigkeiten(&self, t: &Table) -> Option<BTreeSet<String>> {
        let gemeinsam = self
            .wurzel
            .get("workspace")
            .and_then(|w| w.get("dependencies"));
        let ziele = t.get("target").and_then(Value::as_table);
        let orte = std::iter::once(t).chain(
            ziele
                .into_iter()
                .flat_map(|z| z.values())
                .filter_map(Value::as_table),
        );
        let mut aus = BTreeSet::new();
        for ort in orte {
            for (art, wert) in ort {
                if !art.ends_with("dependencies") {
                    continue;
                }
                for (name, wert) in wert.as_table()? {
                    let geerbt = wert.get("workspace").and_then(Value::as_bool) == Some(true);
                    let wert = if geerbt { gemeinsam?.get(name)? } else { wert };
                    let paket = wert
                        .get("package")
                        .map_or(Some(name.as_str()), Value::as_str)?;
                    aus.insert(paket.to_owned());
                }
            }
        }
        Some(aus)
    }

    /// Stellen, an denen das Projekt `unwrap()` oder `expect()` verbietet, in den Quellen, für die
    /// `gelesen` gilt (Name in der Kette).
    pub fn verbotene_aufrufe(
        &self,
        optionen: &[String],
        gelesen: impl Fn(&str) -> bool,
    ) -> Vec<Verstoss> {
        let warnung_ist_fehler = optionen
            .iter()
            .any(|o| o == "-Dwarnings" || o == "-Fwarnings");
        let verbietet = |i: usize, regel: &str| {
            let l = self.angaben[i].as_ref().and_then(|t| t.get("lints"));
            let geerbt = l.and_then(|l| l.get("workspace")).and_then(Value::as_bool) == Some(true);
            let l = if geerbt {
                self.wurzel.get("workspace").and_then(|w| w.get("lints"))
            } else {
                l
            };
            let stufe = l.and_then(|l| l.get("clippy")).and_then(|c| c.get(regel));
            match stufe.and_then(|s| s.as_str().or_else(|| s.get("level")?.as_str())) {
                Some("deny" | "forbid") => true,
                Some("warn") => warnung_ist_fehler,
                _ => false,
            }
        };
        let eingestellt = |familie: &str| {
            REGELDATEIEN[1..]
                .iter()
                .filter_map(|n| self.inhalt.get(n))
                .any(|d| String::from_utf8_lossy(d).contains(familie))
        };
        let regeln: Vec<(&str, &[&str], bool)> = [
            ("unwrap_used", &["unwrap", "unwrap_err"][..], true),
            ("expect_used", &["expect", "expect_err"][..], false),
        ]
        .into_iter()
        .filter(|(_, namen, _)| !eingestellt(namen[0]))
        .collect();
        if !(0..self.angaben.len()).any(|i| regeln.iter().any(|(r, ..)| verbietet(i, r))) {
            return Vec::new();
        }

        let quellen: Vec<(usize, &str, &str, Vec<Wort>)> = self
            .projekt
            .dateien
            .iter()
            .filter_map(|d| {
                let text = std::str::from_utf8(self.inhalt.get(d.echt.as_str())?).ok()?;
                Some((d.paket, d.name.as_str(), d.echt.as_str(), woerter(text)))
            })
            .collect();
        let mut aus = Vec::new();
        for (regel, namen, leer) in regeln {
            let eigene = quellen.iter().any(|(.., w)| {
                w.windows(2)
                    .any(|p| p[0].text == "fn" && namen.contains(&p[1].text))
            });
            if eigene {
                continue;
            }
            for i in (0..self.angaben.len()).filter(|i| verbietet(*i, regel)) {
                let eigene_quellen = || quellen.iter().filter(move |q| q.0 == i);
                if eigene_quellen()
                    .any(|(.., w)| w.iter().any(|w| w.text == regel || w.text == "restriction"))
                {
                    continue;
                }
                for (_, _, echt, w) in eigene_quellen().filter(|(_, n, ..)| gelesen(n)) {
                    for p in w.windows(4) {
                        let aufruf = p[0].text == "."
                            && namen.contains(&p[1].text)
                            && p[2].text == "("
                            && (!leer || p[3].text == ")");
                        if !aufruf {
                            continue;
                        }
                        let rat = if leer && !verbietet(i, "expect_used") {
                            "use `expect(\"reason\")`, `?` or a `match`"
                        } else {
                            "use `?` or a `match`"
                        };
                        let text = format!(
                            "`{}()` is not allowed in this project, also not in tests \
                             (clippy::{regel} in {CARGO_TOML}); {rat}",
                            p[1].text
                        );
                        let stelle = Some((p[1].zeile, p[1].spalte));
                        aus.push((i, fehler(echt, stelle, &text)));
                    }
                }
            }
        }
        aus
    }
}

fn feld<'t>(t: &'t Table, name: &str) -> Option<&'t str> {
    t.get(name)?.as_str()
}

fn zeile_des_pakets(lock: &str, name: &str) -> Option<u32> {
    let soll = format!("name = \"{name}\"");
    let nr = lock.lines().position(|z| z.trim_end() == soll)?;
    u32::try_from(nr + 1).ok()
}

/// Ein Name oder ein Zeichen im Quelltext.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Wort<'t> {
    text: &'t str,
    zeile: u32,
    spalte: u32,
}

/// Zerlegt Rust-Quelltext, ohne Kommentare, Texte und Zeichen. Der Text übersetzt schon oder scheitert an
/// `rustc`; was hier nicht aufgeht, endet am Dateiende.
fn woerter(text: &str) -> Vec<Wort<'_>> {
    let z: Vec<(usize, char)> = text.char_indices().collect();
    let ab = |i: usize| z.get(i).map_or(text.len(), |c| c.0);
    let zeichen = |i: usize| z.get(i).map_or('\0', |c| c.1);
    let namensteil = |c: char| c == '_' || c.is_alphanumeric();
    // Ende eines Textes mit Fluchtzeichen, ab dem Zeichen nach dem ersten Anführungszeichen
    let text_ende = |mut i: usize, ende: char| {
        while i < z.len() && zeichen(i) != ende {
            i += if zeichen(i) == '\\' { 2 } else { 1 };
        }
        i + 1
    };
    let mut aus = Vec::new();
    let (mut i, mut zeile, mut anfang, mut gezaehlt) = (0, 1u32, 0usize, 0usize);
    while i < z.len() {
        for (k, (_, c)) in z.iter().enumerate().take(i).skip(gezaehlt) {
            if *c == '\n' {
                zeile += 1;
                anfang = k + 1;
            }
        }
        gezaehlt = i;
        let c = zeichen(i);
        let mut j = i + 1;
        if c == '/' && zeichen(j) == '/' {
            while j < z.len() && zeichen(j) != '\n' {
                j += 1;
            }
        } else if c == '/' && zeichen(j) == '*' {
            let mut tiefe = 1;
            j += 1;
            while j < z.len() && tiefe > 0 {
                match (zeichen(j), zeichen(j + 1)) {
                    ('/', '*') => tiefe += 1,
                    ('*', '/') => tiefe -= 1,
                    _ => {
                        j += 1;
                        continue;
                    }
                }
                j += 2;
            }
        } else if c == '"' {
            j = text_ende(j, '"');
        } else if c == '\'' {
            // `'a'` und `'\n'` sind Zeichen, `'a` ist eine Lebensdauer
            if zeichen(j) == '\\' || zeichen(j + 1) == '\'' {
                j = text_ende(j, '\'');
            }
        } else if namensteil(c) {
            while namensteil(zeichen(j)) {
                j += 1;
            }
            let wort = &text[ab(i)..ab(j)];
            let rauten = (j..z.len()).take_while(|k| zeichen(*k) == '#').count();
            if matches!(wort, "r" | "br" | "cr") && zeichen(j + rauten) == '"' {
                j += rauten + 1;
                while j < z.len()
                    && !(zeichen(j) == '"' && (1..=rauten).all(|k| zeichen(j + k) == '#'))
                {
                    j += 1;
                }
                j += rauten + 1;
            } else if !matches!(wort, "b" | "c") || !matches!(zeichen(j), '"' | '\'') {
                aus.push(Wort {
                    text: wort,
                    zeile,
                    spalte: u32::try_from(i - anfang + 1).unwrap_or(u32::MAX),
                });
            }
        } else if !c.is_whitespace() {
            aus.push(Wort {
                text: &text[ab(i)..ab(j)],
                zeile,
                spalte: u32::try_from(i - anfang + 1).unwrap_or(u32::MAX),
            });
        }
        i = j;
    }
    aus
}

#[cfg(test)]
mod tests {
    use super::*;

    fn namen(t: &str) -> Vec<&str> {
        woerter(t).into_iter().map(|w| w.text).collect()
    }

    #[test]
    fn zerlegt_ohne_texte_und_kommentare() {
        assert_eq!(
            namen("a./* x /* y */ . */unwrap( ) // .unwrap()\n;"),
            ["a", ".", "unwrap", "(", ")", ";"]
        );
        for t in [
            "\".unwrap()\"",
            "\"\\\".unwrap()\"",
            "r#\"\".unwrap()\"#",
            "r\"\\\"",
            "b\".unwrap()\"",
            "br##\"\"#.unwrap()\"##",
            "'\"'",
            "'\\''",
            "b'\"'",
            "/* offen .unwrap()",
            "\"offen .unwrap()",
            "\"offen\\",
        ] {
            assert_eq!(namen(t), Vec::<&str>::new(), "{t}");
        }
        assert_eq!(
            namen("<'a>x"),
            ["<", "'a", ">", "x"].map(|t| t.trim_start_matches('\''))
        );
        assert_eq!(namen("r#fn.b"), ["r", "#", "fn", ".", "b"]);
    }

    #[test]
    fn stelle_zaehlt_zeichen() {
        let w = woerter("x\n  \"ä\nö\" ä.unwrap()");
        let u = w.iter().find(|w| w.text == "unwrap").expect("da");
        assert_eq!((u.zeile, u.spalte), (3, 6));
    }
}
