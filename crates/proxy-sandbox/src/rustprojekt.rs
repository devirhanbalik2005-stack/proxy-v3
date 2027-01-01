//! T-1b Schritt 2 (ADR-047): was ein Rust-Rezept übersetzt und in welcher Reihenfolge.
//!
//! Der Kern liest aus jeder `Cargo.toml` nur, was `rustc` als Schalter braucht: Name, Version, Ausgabe
//! der Sprache, die Quelldateien der Ziele und die **Namen der benötigten Pakete**. `cargo` und
//! Bauskripte laufen nie, und nichts aus der Datei kommt als Text in einen Aufruf: Schlüssel ohne
//! Bedeutung für `rustc` werden übergangen, alles andere wird geprüft oder hält das Paket an.
//!
//! Drei Ausgänge je Paket: Es wird übersetzt, es hat Fehler, oder es ist **nicht prüfbar** (fremdes
//! Paket ohne Gegenstück im Rust-Paket, Bauskript, eigenes Makro-Paket, eingeschaltete
//! Zusatzfunktionen, zu tiefe Ordner). Nicht prüfbar ist kein Fehler des Modells und kein Bestehen: Der
//! Grund steht im Ergebnis, in der Warnung und im Bericht. Was auf ein solches Paket aufbaut, ist
//! ebenfalls nicht prüfbar.
//!
//! In der Kette heißt der Ordner eines Pakets nur noch nach seinem letzten Teil (`crates/a/src/x.rs`
//! wird `a/src/x.rs`), denn Namen in der Kette haben höchstens vier Ebenen. Meldungen nennen wieder die
//! Namen im Arbeitsordner ([`Projekt::echter_name`]).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use crate::protokoll::{dateiname_gueltig, eingabename_rust_gueltig, RustUmgebung, Sha256Hex};
use crate::pruefplan::muster_passt;
use crate::rustpaket::{Paketliste, RustOrt};
use crate::rustregeln::REGELDATEIEN;

/// Muster für Paketordner je Rezept.
pub const MAX_PAKETMUSTER: usize = 32;
/// Ebenen eines Paketordners.
const MAX_ORDNER_EBENEN: usize = 8;
/// Schalter für Hinweise des Compilers je Rezept.
const MAX_HINWEISE: usize = 32;
/// Datei mit den Angaben zu einem Paket oder Arbeitsbereich.
pub const CARGO_TOML: &str = "Cargo.toml";
/// Ausgaben der Sprache, die der feste Schalter `--edition` nennen darf.
const AUSGABEN: [&str; 3] = ["2018", "2021", "2024"];

/// Der Rust-Teil eines Rezepts (Planversion 6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RustRezept {
    /// Ordner der Pakete relativ zum Arbeitsordner (`crates/a`), im letzten Teil höchstens ein `*`
    /// (`crates/*`); `.` ist der Arbeitsordner selbst.
    pub pakete: Vec<String>,
    /// SHA-256 der Liste des Rust-Pakets ([`crate::rustpaket`]); fehlt er, sind nur Pakete ohne
    /// fremde Abhängigkeiten prüfbar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rust_paket: Option<String>,
}

fn paketmuster_gueltig(m: &str) -> bool {
    let teile: Vec<&str> = m.split('/').collect();
    let (letzter, davor) = teile.split_last().expect("split liefert mindestens einen");
    m == "."
        || (teile.len() <= MAX_ORDNER_EBENEN
            && davor.iter().all(|t| dateiname_gueltig(t, 1))
            && letzter.matches('*').count() <= 1
            && dateiname_gueltig(&letzter.replace('*', "x"), 1))
}

impl RustRezept {
    /// Prüft das Rezept ohne Dateisystem.
    pub fn pruefen(&self) -> Result<(), String> {
        if self.pakete.is_empty() || self.pakete.len() > MAX_PAKETMUSTER {
            return Err(format!("1..{MAX_PAKETMUSTER} Ordner in rust.pakete"));
        }
        let mut gesehen = BTreeSet::new();
        for m in &self.pakete {
            if !paketmuster_gueltig(m) {
                return Err(format!(
                    "Ordner {m:?} in rust.pakete ungueltig (relativ, ohne `..`, hoechstens ein `*` \
                     im letzten Teil, `.` fuer den Arbeitsordner)"
                ));
            }
            if !gesehen.insert(m.as_str()) {
                return Err(format!("Ordner {m:?} doppelt in rust.pakete"));
            }
        }
        if let Some(h) = &self.rust_paket {
            Sha256Hex::neu(h)
                .map_err(|_| "rust.rust_paket ist kein SHA-256 in Hex (klein)".to_owned())?;
        }
        Ok(())
    }

    /// Paketordner (`""` für den Arbeitsordner) und Rest des Namens einer Datei, die das Rezept
    /// liest: `Cargo.toml` und `build.rs` eines Pakets, `.rs` unter `src` und `tests`; `None`: Es
    /// liest sie nicht. `egal`: Groß- und Kleinschreibung zählt nicht (Windows).
    fn einordnen<'a>(&self, name: &'a str, egal: bool) -> Option<(&'a str, &'a str)> {
        let form = |t: &str| {
            if egal {
                t.to_ascii_lowercase()
            } else {
                t.to_owned()
            }
        };
        let gelesen = |rest: &str| {
            let r = form(rest);
            r == form(CARGO_TOML)
                || r == "build.rs"
                || ((r.starts_with("src/") || r.starts_with("tests/")) && r.ends_with(".rs"))
        };
        self.pakete
            .iter()
            .filter_map(|m| {
                if m == "." {
                    return gelesen(name).then_some(("", name));
                }
                let (ende, _) = name.match_indices('/').nth(m.matches('/').count())?;
                let (ordner, rest) = (&name[..ende], &name[ende + 1..]);
                (muster_passt(&form(m), &form(ordner)) && gelesen(rest)).then_some((ordner, rest))
            })
            .max_by_key(|(ordner, _)| ordner.len())
    }

    /// Liest das Rezept diese Datei des Arbeitsordners (Name mit `/`)? Die `Cargo.toml` des
    /// Arbeitsordners gehört immer dazu: Sie trägt die gemeinsamen Angaben. Ebenso die Dateien der
    /// Projektregeln ([`REGELDATEIEN`]).
    pub fn liest(&self, name: &str, egal: bool) -> bool {
        std::iter::once(CARGO_TOML)
            .chain(REGELDATEIEN)
            .any(|n| name == n || (egal && name.eq_ignore_ascii_case(n)))
            || self.einordnen(name, egal).is_some()
    }
}

/// Schalter für Hinweise des Compilers: `-D<name>`, `-W<name>`, `-A<name>`, `-F<name>`. Alles andere
/// (`-C`, `-Z`, `--cfg`, `--extern`, `-L`) setzt nur der Kern.
pub fn optionen_pruefen(optionen: &[String]) -> Result<(), String> {
    if optionen.len() > MAX_HINWEISE {
        return Err(format!("hoechstens {MAX_HINWEISE} Optionen fuer rustc"));
    }
    for o in optionen {
        let name = ["-D", "-W", "-A", "-F"]
            .iter()
            .find_map(|p| o.strip_prefix(p))
            .unwrap_or_default();
        if !(1..=48).contains(&name.len())
            || !name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        {
            return Err(format!("Option {o:?} ist fuer rustc nicht erlaubt"));
        }
    }
    Ok(())
}

/// Was ein Aufruf von `rustc` übersetzt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zielart {
    Bibliothek,
    Programm,
    /// Mit `--test`: Der Code der Tests wird übersetzt, kein Test läuft.
    Tests,
    /// Testdatei mit eigenem `main` (`harness = false`).
    EigenerTest,
}

impl Zielart {
    pub(crate) fn text(self) -> &'static str {
        match self {
            Zielart::Bibliothek => "bibliothek",
            Zielart::Programm => "programm",
            Zielart::Tests | Zielart::EigenerTest => "tests",
        }
    }
}

/// Ein Aufruf von `rustc`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aufruf {
    /// Index in [`Projekt::pakete`].
    pub paket: usize,
    pub art: Zielart,
    /// Quelldatei (Name in der Kette).
    pub quelle: String,
    /// Eigene Pakete (Index), deren Bibliothek fertig sein muss.
    pub braucht: Vec<usize>,
    pub argv: Vec<String>,
    pub umgebung: RustUmgebung,
}

/// Ein Paket des Projekts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paket {
    /// Ordner im Arbeitsordner (`""`: der Arbeitsordner selbst).
    pub ordner: String,
    /// Name in `Cargo.toml`; bei nicht lesbaren Angaben der Ordner.
    pub name: String,
    /// Warum es nicht prüfbar ist.
    pub hindernis: Option<String>,
    /// Warum nur seine Tests nicht prüfbar sind.
    pub hindernis_tests: Option<String>,
}

/// Das ausgewertete Projekt: Pakete und Aufrufe in Reihenfolge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Projekt {
    pub pakete: Vec<Paket>,
    pub aufrufe: Vec<Aufruf>,
    pub dateien: Vec<Kettendatei>,
}

/// Eine Quelle in der Kette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kettendatei {
    /// Name in der Kette.
    pub name: String,
    /// Name im Arbeitsordner.
    pub echt: String,
    /// Index in [`Projekt::pakete`].
    pub paket: usize,
}

/// Eine Abhängigkeit, wie `Cargo.toml` sie nennt (mit den Angaben des Arbeitsbereichs).
#[derive(Debug, Clone, Default)]
struct Bedarf {
    /// Name im Quelltext.
    krate: String,
    /// Name des Pakets.
    paket: String,
    version: Option<String>,
    features: Vec<String>,
    vorgabe: bool,
    /// Ordner im Arbeitsordner.
    pfad: Option<String>,
    /// Quelle, die der Kern nicht kennt (`git`, anderes Register).
    fremde_quelle: bool,
}

#[derive(Debug, Clone)]
struct Ziel {
    art: Zielart,
    krate: String,
    /// Rest des Namens unter dem Paketordner.
    quelle: String,
}

/// Alles aus einer `Cargo.toml`, noch ohne die anderen Pakete.
#[derive(Debug, Clone)]
struct Angaben {
    name: String,
    krate: String,
    version: String,
    ausgabe: String,
    ziele: Vec<Ziel>,
    bedarf: Vec<Bedarf>,
    bedarf_tests: Vec<Bedarf>,
}

fn krate(name: &str) -> String {
    name.replace('-', "_")
}

/// `crates/a` und `../b` ergeben `crates/b`; `None`: außerhalb des Arbeitsordners oder absolut.
fn pfad_dazu(basis: &str, rel: &str) -> Option<String> {
    let rel = rel.replace('\\', "/");
    if rel.starts_with('/') || rel.contains(':') {
        return None;
    }
    let mut teile: Vec<&str> = basis.split('/').filter(|t| !t.is_empty()).collect();
    for t in rel.split('/') {
        match t {
            "" | "." => {}
            ".." => {
                teile.pop()?;
            }
            t => teile.push(t),
        }
    }
    Some(teile.join("/"))
}

/// Gilt eine Bedingung `[target.<text>.dependencies]`? `None`: Der Kern versteht sie nicht.
fn bedingung_gilt(text: &str, windows: bool) -> Option<bool> {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let Some(innen) = t.strip_prefix("cfg(").and_then(|t| t.strip_suffix(')')) else {
        // Zielname wie `x86_64-pc-windows-msvc`
        return (!t.contains(['(', '"'])).then_some(t.contains("-windows-") == windows);
    };
    let (innen, nicht) = match innen.strip_prefix("not(").and_then(|t| t.strip_suffix(')')) {
        Some(t) => (t, true),
        None => (innen, false),
    };
    let gilt = match innen {
        "windows" | "target_os=\"windows\"" | "target_family=\"windows\"" => windows,
        "unix" | "target_family=\"unix\"" => !windows,
        _ => return None,
    };
    Some(gilt != nicht)
}

fn texte(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::to_owned))
        .collect()
}

/// Ein Eintrag aus `[dependencies]`. `None`: eine wahlweise Abhängigkeit, die nicht eingeschaltet ist.
fn bedarf(
    schluessel: &str,
    wert: &Value,
    ordner: &str,
    gemeinsam: Option<&Table>,
) -> Result<Option<Bedarf>, String> {
    let mut b = Bedarf {
        krate: krate(schluessel),
        paket: schluessel.to_owned(),
        vorgabe: true,
        ..Bedarf::default()
    };
    let t = match wert {
        Value::String(v) => {
            b.version = Some(v.clone());
            return Ok(Some(b));
        }
        Value::Table(t) => t,
        _ => return Err(format!("dependency `{schluessel}` is not valid")),
    };
    if t.get("optional").and_then(Value::as_bool) == Some(true) {
        return Ok(None);
    }
    if t.get("workspace").and_then(Value::as_bool) == Some(true) {
        let w = gemeinsam.and_then(|g| g.get(schluessel)).ok_or_else(|| {
            format!("dependency `{schluessel}` is not in [workspace.dependencies]")
        })?;
        // Pfade des Arbeitsbereichs gelten ab dem Arbeitsordner
        b = bedarf(schluessel, w, "", None)?
            .ok_or_else(|| format!("dependency `{schluessel}` is not valid"))?;
    } else {
        b.version = t.get("version").and_then(Value::as_str).map(str::to_owned);
        if let Some(p) = t.get("path") {
            let p = p.as_str().unwrap_or_default();
            b.pfad = Some(pfad_dazu(ordner, p).ok_or_else(|| {
                format!("dependency `{schluessel}` is outside of the working directory")
            })?);
        }
        b.fremde_quelle = ["git", "registry", "registry-index"]
            .iter()
            .any(|k| t.contains_key(*k));
        if let Some(p) = t.get("package").and_then(Value::as_str) {
            b.paket = p.to_owned();
        }
        b.vorgabe = t.get("default-features").and_then(Value::as_bool) != Some(false);
    }
    b.features.extend(texte(t.get("features")));
    Ok(Some(b))
}

/// Abhängigkeiten aus `[<art>]` und `[target.'…'.<art>]`.
fn alle_bedarfe(
    t: &Table,
    art: &str,
    ordner: &str,
    gemeinsam: Option<&Table>,
    windows: bool,
) -> Result<Vec<Bedarf>, String> {
    let mut quellen: Vec<&Table> = t.get(art).and_then(Value::as_table).into_iter().collect();
    for (bedingung, v) in t
        .get("target")
        .and_then(Value::as_table)
        .into_iter()
        .flatten()
    {
        let Some(d) = v.get(art).and_then(Value::as_table) else {
            continue;
        };
        match bedingung_gilt(bedingung, windows) {
            Some(true) => quellen.push(d),
            Some(false) => {}
            None => {
                return Err(format!(
                    "the condition `{bedingung}` of a dependency is not supported"
                ))
            }
        }
    }
    let mut aus = Vec::new();
    for (k, v) in quellen.into_iter().flatten() {
        // Der Name wird ein Schalter von `rustc` (`--extern <name>=<datei>`)
        if !wort_gueltig(k) {
            return Err(format!("the dependency name `{k}` is not valid"));
        }
        aus.extend(bedarf(k, v, ordner, gemeinsam)?);
    }
    Ok(aus)
}

/// Ziele `[[bin]]` und `[[test]]` und die, die Cargo selbst findet.
fn ziele(t: &Table, name: &str, da: &BTreeSet<&str>) -> Result<Vec<Ziel>, String> {
    let mut aus = Vec::new();
    let lib = t.get("lib").and_then(Value::as_table);
    if lib.is_some_and(|l| {
        ["proc-macro", "proc_macro"]
            .iter()
            .any(|k| l.get(*k).and_then(Value::as_bool) == Some(true))
    }) {
        return Err(
            "it is a macro package, and code of the project never runs in the compiler".into(),
        );
    }
    let text = |t: Option<&Table>, k: &str| {
        t.and_then(|t| t.get(k))
            .and_then(Value::as_str)
            .map(|p| p.replace('\\', "/"))
    };
    let lib_quelle = text(lib, "path").unwrap_or_else(|| "src/lib.rs".into());
    if lib.is_some() || da.contains(lib_quelle.as_str()) {
        aus.push(Ziel {
            art: Zielart::Bibliothek,
            krate: krate(&text(lib, "name").unwrap_or_else(|| name.to_owned())),
            quelle: lib_quelle,
        });
    }
    let paket = t.get("package").and_then(Value::as_table);
    for (art, ordner, auto) in [
        ("bin", "src/bin", "autobins"),
        ("test", "tests", "autotests"),
    ] {
        let mut belegt = BTreeSet::new();
        let mut neu = |art: Zielart, name: &str, quelle: String| {
            belegt.insert(quelle.clone());
            aus.push(Ziel {
                art,
                krate: krate(name),
                quelle,
            });
        };
        let standard = match art {
            "bin" => Zielart::Programm,
            _ => Zielart::Tests,
        };
        for z in t.get(art).and_then(Value::as_array).into_iter().flatten() {
            let z = z.as_table();
            let zname = text(z, "name").ok_or_else(|| format!("[[{art}]] has no name"))?;
            if z.is_some_and(|z| z.contains_key("required-features")) {
                return Err(format!("[[{art}]] `{zname}` needs features"));
            }
            let quelle = text(z, "path").or_else(|| {
                let mut orte = vec![
                    format!("{ordner}/{zname}.rs"),
                    format!("{ordner}/{zname}/main.rs"),
                ];
                if art == "bin" && zname == name {
                    orte.push("src/main.rs".into());
                }
                orte.into_iter().find(|o| da.contains(o.as_str()))
            });
            let quelle = quelle.ok_or_else(|| format!("no source file for [[{art}]] `{zname}`"))?;
            let ohne = z.and_then(|z| z.get("harness")).and_then(Value::as_bool) == Some(false);
            let a = match standard {
                Zielart::Tests if ohne => Zielart::EigenerTest,
                a => a,
            };
            neu(a, &zname, quelle);
        }
        if paket.and_then(|p| p.get(auto)).and_then(Value::as_bool) == Some(false) {
            continue;
        }
        let gefunden: Vec<(String, String)> = da
            .iter()
            .filter_map(|d| {
                if art == "bin" && *d == "src/main.rs" {
                    return Some((name.to_owned(), (*d).to_owned()));
                }
                let rest = d.strip_prefix(ordner)?.strip_prefix('/')?;
                let stamm = match rest.split_once('/') {
                    None => rest.strip_suffix(".rs")?,
                    Some((o, "main.rs")) => o,
                    Some(_) => return None,
                };
                Some((stamm.to_owned(), (*d).to_owned()))
            })
            .collect();
        for (n, quelle) in gefunden {
            if !belegt.contains(&quelle) {
                belegt.insert(quelle.clone());
                aus.push(Ziel {
                    art: standard,
                    krate: krate(&n),
                    quelle,
                });
            }
        }
    }
    if aus.is_empty() {
        return Err("it has no source file in src".into());
    }
    if let Some(z) = aus.iter().find(|z| !da.contains(z.quelle.as_str())) {
        return Err(format!(
            "the source file {} was not found in src or tests",
            z.quelle
        ));
    }
    Ok(aus)
}

/// Zeile und Spalte eines Fehlers in `Cargo.toml`, im Format der Compiler-Meldungen.
fn toml_lesen(name: &str, inhalt: &[u8]) -> Result<Table, String> {
    let text = std::str::from_utf8(inhalt).map_err(|_| format!("{name}: not valid UTF-8"))?;
    text.parse::<Table>().map_err(|e| {
        let vor = e.span().map_or("", |s| &text[..s.start.min(text.len())]);
        let zeile = vor.matches('\n').count() + 1;
        let spalte = vor.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        format!("{name}:{zeile}:{spalte}: error: {}", e.message())
    })
}

fn wort_gueltig(t: &str) -> bool {
    (1..=64).contains(&t.len())
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// `package.name`, wenn er gültig ist.
fn paketname(t: &Table) -> Option<&str> {
    t.get("package")?
        .get("name")?
        .as_str()
        .filter(|n| wort_gueltig(n))
}

/// Liest die Angaben eines Pakets. `Err`: Grund, warum es nicht prüfbar ist.
fn angaben(
    t: &Table,
    wurzel: Option<&Table>,
    ordner: &str,
    da: &BTreeSet<&str>,
    windows: bool,
) -> Result<Angaben, String> {
    let p = t
        .get("package")
        .and_then(Value::as_table)
        .ok_or("its Cargo.toml has no [package]")?;
    let bereich = wurzel
        .and_then(|w| w.get("workspace"))
        .and_then(Value::as_table);
    let gemeinsam = bereich
        .and_then(|w| w.get("package"))
        .and_then(Value::as_table);
    let feld = |k: &str| {
        let v = p.get(k)?;
        if v.get("workspace").and_then(Value::as_bool) == Some(true) {
            return gemeinsam?.get(k)?.as_str().map(str::to_owned);
        }
        v.as_str().map(str::to_owned)
    };
    let name = paketname(t)
        .ok_or("its Cargo.toml has no valid package name")?
        .to_owned();
    if da.contains("build.rs") || p.get("build").is_some_and(|b| b.as_bool() != Some(false)) {
        return Err("it has a build script, and build scripts never run in the check".into());
    }
    let vorgabe = t
        .get("features")
        .and_then(|f| f.get("default"))
        .and_then(Value::as_array);
    if vorgabe.is_some_and(|v| !v.is_empty()) {
        return Err("it has default features, which the check does not support".into());
    }
    let ausgabe = feld("edition").unwrap_or_else(|| "2015".into());
    if !AUSGABEN.contains(&ausgabe.as_str()) {
        return Err(format!("edition {ausgabe:?} is not supported"));
    }
    let ziele = ziele(t, &name, da)?;
    if let Some(z) = ziele.iter().find(|z| !wort_gueltig(&z.krate)) {
        return Err(format!("the target name `{}` is not valid", z.krate));
    }
    let deps = bereich
        .and_then(|w| w.get("dependencies"))
        .and_then(Value::as_table);
    Ok(Angaben {
        krate: ziele
            .iter()
            .find(|z| z.art == Zielart::Bibliothek)
            .map_or_else(|| krate(&name), |z| z.krate.clone()),
        version: feld("version").unwrap_or_else(|| "0.0.0".into()),
        ausgabe,
        bedarf: alle_bedarfe(t, "dependencies", ordner, deps, windows)?,
        bedarf_tests: alle_bedarfe(t, "dev-dependencies", ordner, deps, windows)?,
        ziele,
        name,
    })
}

/// Eine aufgelöste Abhängigkeit: eigenes Paket (Index) oder Datei des Rust-Pakets.
#[derive(Debug, Clone)]
enum Quelle {
    Eigen(usize),
    Fremd(String),
}

fn aufloesen(
    b: &Bedarf,
    ordner: &BTreeMap<&str, usize>,
    liste: Option<&Paketliste>,
) -> Result<Quelle, String> {
    if let Some(p) = &b.pfad {
        let i = ordner.get(p.as_str()).ok_or_else(|| {
            format!(
                "it depends on `{}` in {p}, which this recipe does not read",
                b.paket
            )
        })?;
        if !b.features.is_empty() {
            return Err(format!(
                "it needs features of `{}`, which the check does not support",
                b.paket
            ));
        }
        return Ok(Quelle::Eigen(*i));
    }
    let version = b.version.as_deref().filter(|_| !b.fremde_quelle);
    let Some(version) = version else {
        return Err(format!(
            "external package `{}` does not come from crates.io with a version",
            b.paket
        ));
    };
    match liste {
        None => Err(format!(
            "it needs the external package `{}`, and the check plan has no Rust package",
            b.paket
        )),
        Some(l) => l
            .finden(&b.paket, version, &b.features, b.vorgabe)
            .map(|p| Quelle::Fremd(p.datei.clone())),
    }
}

/// Ordner der Pakete, je Paket seine Dateien ([`RustRezept::einordnen`]).
type Paketdateien<'a> = BTreeMap<&'a str, BTreeSet<&'a str>>;

/// Name in der Kette: der letzte Teil des Paketordners und der Rest.
fn kettenname(ordner: &str, rest: &str) -> String {
    match ordner.rsplit('/').next() {
        Some(o) if !o.is_empty() => format!("{o}/{rest}"),
        _ => rest.to_owned(),
    }
}

impl Projekt {
    /// Wertet die Dateien eines Rust-Rezepts aus (Namen im Arbeitsordner mit `/`, von
    /// [`crate::pruefplan::Rezept::auswahl`]). `Err`: So würde auch `cargo` scheitern, oder kein Paket
    /// ist prüfbar; dann startet nichts und kein Lauf wird verbraucht.
    pub fn lesen(
        dateien: &[(String, Vec<u8>)],
        rezept: &RustRezept,
        optionen: &[String],
        ort: &RustOrt,
        liste: Option<&Paketliste>,
    ) -> Result<Projekt, String> {
        let inhalt: BTreeMap<&str, &[u8]> = dateien
            .iter()
            .map(|(n, d)| (n.as_str(), d.as_slice()))
            .collect();
        let mut je_paket = Paketdateien::new();
        for n in inhalt.keys() {
            if let Some((ordner, rest)) = rezept.einordnen(n, false) {
                je_paket.entry(ordner).or_default().insert(rest);
            }
        }
        // Ein Ordner ohne Cargo.toml ist kein Paket; der Arbeitsordner nur mit [package]
        let wurzel = inhalt
            .get(CARGO_TOML)
            .map(|d| toml_lesen(CARGO_TOML, d))
            .transpose()?;
        je_paket.retain(|ordner, rest| {
            rest.contains(CARGO_TOML)
                && (!ordner.is_empty()
                    || wurzel.as_ref().is_some_and(|w| w.contains_key("package")))
        });
        if je_paket.is_empty() {
            return Err(format!(
                "no Rust package found ({} in {})",
                CARGO_TOML,
                rezept.pakete.join(", ")
            ));
        }
        let ordner: BTreeMap<&str, usize> =
            je_paket.keys().enumerate().map(|(i, o)| (*o, i)).collect();

        let mut pakete = Vec::new();
        let mut alle: Vec<Option<Angaben>> = Vec::new();
        for (o, da) in &je_paket {
            let datei = if o.is_empty() {
                CARGO_TOML.to_owned()
            } else {
                format!("{o}/{CARGO_TOML}")
            };
            let t = toml_lesen(&datei, inhalt[datei.as_str()])?;
            let tief = da
                .iter()
                .find(|r| r.ends_with(".rs") && !eingabename_rust_gueltig(&kettenname(o, r)));
            let a = match tief {
                Some(r) => Err(format!(
                    "the path {r} cannot be used in the sandbox (at most two folders below the \
                     package, plain ASCII names)"
                )),
                None => angaben(&t, wurzel.as_ref(), o, da, ort.windows()),
            };
            let (a, hindernis) = match a {
                Ok(a) => (Some(a), None),
                Err(g) => (None, Some(g)),
            };
            pakete.push(Paket {
                ordner: (*o).to_owned(),
                name: paketname(&t).unwrap_or(o).to_owned(),
                hindernis,
                hindernis_tests: None,
            });
            alle.push(a);
        }

        // Abhängigkeiten auflösen
        let mut haupt: Vec<Vec<(String, Quelle)>> = Vec::new();
        let mut tests: Vec<Vec<(String, Quelle)>> = Vec::new();
        for (i, a) in alle.iter().enumerate() {
            let loesen = |liste_b: &[Bedarf]| -> Result<Vec<(String, Quelle)>, String> {
                liste_b
                    .iter()
                    .map(|b| aufloesen(b, &ordner, liste).map(|q| (b.krate.clone(), q)))
                    .collect()
            };
            let (h, t) = match a {
                None => (Vec::new(), Vec::new()),
                Some(a) => {
                    let h = loesen(&a.bedarf).unwrap_or_else(|g| {
                        pakete[i].hindernis = Some(g);
                        Vec::new()
                    });
                    let t = loesen(&a.bedarf_tests).unwrap_or_else(|g| {
                        pakete[i].hindernis_tests = Some(g);
                        Vec::new()
                    });
                    (h, t)
                }
            };
            haupt.push(h);
            tests.push(t);
        }
        let mut namen = BTreeSet::new();
        for (i, a) in alle.iter().enumerate() {
            let Some(a) = a else { continue };
            if !namen.insert(a.krate.to_ascii_lowercase()) {
                pakete[i].hindernis = Some(format!("the package name `{}` exists twice", a.name));
            }
        }

        let reihe = reihenfolge(&pakete, &haupt)?;
        // Was auf ein nicht prüfbares Paket aufbaut, ist es auch nicht
        for &i in &reihe {
            for (q, tests_nur) in haupt[i]
                .iter()
                .map(|(_, q)| (q, false))
                .chain(tests[i].iter().map(|(_, q)| (q, true)))
            {
                let Quelle::Eigen(j) = q else { continue };
                if pakete[*j].hindernis.is_none() || pakete[i].hindernis.is_some() {
                    continue;
                }
                let grund = format!("it depends on {}, which is not checked", pakete[*j].name);
                if tests_nur {
                    pakete[i].hindernis_tests.get_or_insert(grund);
                } else {
                    pakete[i].hindernis = Some(grund);
                }
            }
        }
        if pakete.iter().all(|p| p.hindernis.is_some()) {
            let gruende: Vec<String> = pakete
                .iter()
                .map(|p| format!("{}: {}", p.name, p.hindernis.as_deref().unwrap_or_default()))
                .collect();
            return Err(format!(
                "no Rust package can be checked ({})",
                gruende.join("; ")
            ));
        }

        let mut ketten_dateien = Vec::new();
        let mut gleich = BTreeSet::new();
        for (o, da) in &je_paket {
            if pakete[ordner[o]].hindernis.is_some() {
                continue;
            }
            for r in da.iter().filter(|r| r.contains('/')) {
                let n = kettenname(o, r);
                if !gleich.insert(n.to_ascii_lowercase()) {
                    return Err(format!(
                        "two files would have the same name {n} in the sandbox"
                    ));
                }
                ketten_dateien.push(Kettendatei {
                    name: n,
                    echt: if o.is_empty() {
                        (*r).to_owned()
                    } else {
                        format!("{o}/{r}")
                    },
                    paket: ordner[o],
                });
            }
        }

        let mut bau = Aufrufbau {
            optionen,
            ort,
            paketordner: rezept.rust_paket.as_deref().map(|h| ort.paketordner(h)),
            inhalt: &inhalt,
            pakete: &pakete,
            alle: &alle,
            haupt: &haupt,
            tests: &tests,
            aufrufe: Vec::new(),
        };
        for &i in &reihe {
            bau.dazu(i, false)?;
        }
        for &i in &reihe {
            bau.dazu(i, true)?;
        }
        let aufrufe = bau.aufrufe;
        Ok(Projekt {
            aufrufe,
            pakete,
            dateien: ketten_dateien,
        })
    }

    /// Name im Arbeitsordner zu einem Namen, den `rustc` nennt (unter Windows mit `\`).
    pub fn echter_name(&self, name: &str) -> String {
        let n = name.replace('\\', "/");
        self.dateien
            .iter()
            .find(|d| d.name == n)
            .map_or(n, |d| d.echt.clone())
    }
}

/// Pakete so geordnet, dass jedes nach denen kommt, die es braucht.
fn reihenfolge(pakete: &[Paket], haupt: &[Vec<(String, Quelle)>]) -> Result<Vec<usize>, String> {
    let mut reihe: Vec<usize> = Vec::new();
    while reihe.len() < pakete.len() {
        let naechstes = (0..pakete.len()).find(|i| {
            !reihe.contains(i)
                && haupt[*i].iter().all(|(_, q)| match q {
                    Quelle::Eigen(j) => reihe.contains(j),
                    Quelle::Fremd(_) => true,
                })
        });
        let Some(i) = naechstes else {
            let kreis: Vec<&str> = (0..pakete.len())
                .filter(|i| !reihe.contains(i))
                .map(|i| pakete[i].name.as_str())
                .collect();
            return Err(format!(
                "{CARGO_TOML}: error: packages depend on each other in a circle ({})",
                kreis.join(", ")
            ));
        };
        reihe.push(i);
    }
    Ok(reihe)
}

/// Baut die Aufrufe von `rustc`; die einzige Stelle, an der seine Schalter entstehen.
struct Aufrufbau<'a> {
    optionen: &'a [String],
    ort: &'a RustOrt,
    paketordner: Option<String>,
    inhalt: &'a BTreeMap<&'a str, &'a [u8]>,
    pakete: &'a [Paket],
    alle: &'a [Option<Angaben>],
    haupt: &'a [Vec<(String, Quelle)>],
    tests: &'a [Vec<(String, Quelle)>],
    aufrufe: Vec<Aufruf>,
}

/// Name der Datei, die ein Aufruf schreibt: Bibliotheken brauchen die späteren Aufrufe, alles andere
/// überschreibt dieselbe Datei.
fn ausgabedatei(art: Zielart, krate: &str) -> String {
    match art {
        Zielart::Bibliothek => format!("lib{krate}.rmeta"),
        _ => "x.rmeta".to_owned(),
    }
}

impl Aufrufbau<'_> {
    /// Aufrufe eines Pakets: zuerst Bibliothek und Programme, im zweiten Durchgang (`tests`) dieselben
    /// Quellen mit `--test`, wenn sie Tests enthalten, und die Testdateien.
    fn dazu(&mut self, i: usize, tests: bool) -> Result<(), String> {
        let p = &self.pakete[i];
        let Some(a) = self.alle[i].as_ref().filter(|_| p.hindernis.is_none()) else {
            return Ok(());
        };
        if tests && p.hindernis_tests.is_some() {
            return Ok(());
        }
        let hat_lib = a.ziele.iter().any(|z| z.art == Zielart::Bibliothek);
        for z in &a.ziele {
            let ist_test = matches!(z.art, Zielart::Tests | Zielart::EigenerTest);
            let art = match (tests, ist_test) {
                (false, false) => z.art,
                (true, true) => z.art,
                // Tests im Quelltext selbst
                (true, false) if self.erwaehnt_tests(&p.ordner) => Zielart::Tests,
                _ => continue,
            };
            let eigene_lib = hat_lib && z.art != Zielart::Bibliothek;
            self.aufruf(i, a, z, art, eigene_lib)?;
        }
        Ok(())
    }

    /// Steht in einer Quelle unter `src` das Wort `test`? Ohne es ändert `--test` nichts.
    fn erwaehnt_tests(&self, ordner: &str) -> bool {
        let anfang = if ordner.is_empty() {
            "src/".to_owned()
        } else {
            format!("{ordner}/src/")
        };
        self.inhalt
            .iter()
            .filter(|(n, _)| n.starts_with(&anfang))
            .any(|(_, d)| d.windows(4).any(|w| w == b"test"))
    }

    fn aufruf(
        &mut self,
        i: usize,
        a: &Angaben,
        z: &Ziel,
        art: Zielart,
        eigene_lib: bool,
    ) -> Result<(), String> {
        let p = &self.pakete[i];
        let quelle = kettenname(&p.ordner, &z.quelle);
        let mut argv: Vec<String> = vec![
            "--crate-name".into(),
            z.krate.clone(),
            format!("--edition={}", a.ausgabe),
            quelle.clone(),
            "--error-format=json".into(),
            "--json=diagnostic-short".into(),
            "--sysroot".into(),
            self.ort.ordner().to_owned(),
        ];
        match art {
            Zielart::Bibliothek => argv.extend(["--crate-type".into(), "lib".into()]),
            Zielart::Programm => argv.extend(["--crate-type".into(), "bin".into()]),
            Zielart::Tests => argv.push("--test".into()),
            Zielart::EigenerTest => {
                argv.extend(["--crate-type", "bin", "--cfg", "test"].map(str::to_owned))
            }
        }
        // Nur Übersetzen; die Liste der gelesenen Dateien steht in der Ausgabe
        argv.push(format!(
            "--emit=metadata={},dep-info=-",
            ausgabedatei(art, &z.krate)
        ));
        argv.push(format!("-Cmetadata={}-{}", art.text(), self.aufrufe.len()));
        if let Some(o) = &self.paketordner {
            argv.extend(["-L".into(), format!("dependency={o}")]);
        }
        argv.extend(["-L".into(), "dependency=.".into()]);
        let mit_tests = matches!(art, Zielart::Tests | Zielart::EigenerTest);
        let mut externe: BTreeMap<String, String> = BTreeMap::new();
        let mut braucht = Vec::new();
        let zusatz: &[(String, Quelle)] = if mit_tests { &self.tests[i] } else { &[] };
        for (k, q) in self.haupt[i].iter().chain(zusatz) {
            let datei = match q {
                Quelle::Eigen(j) => {
                    let lib = self.alle[*j]
                        .as_ref()
                        .filter(|a| a.ziele.iter().any(|z| z.art == Zielart::Bibliothek));
                    let Some(lib) = lib else {
                        continue;
                    };
                    braucht.push(*j);
                    ausgabedatei(Zielart::Bibliothek, &lib.krate)
                }
                Quelle::Fremd(d) => {
                    let o = self.paketordner.as_deref().unwrap_or_default();
                    format!("{o}{}{d}", if self.ort.windows() { '\\' } else { '/' })
                }
            };
            externe.insert(k.clone(), datei);
        }
        if eigene_lib {
            braucht.push(i);
            externe.insert(a.krate.clone(), ausgabedatei(Zielart::Bibliothek, &a.krate));
        }
        for (k, d) in externe {
            argv.extend(["--extern".into(), format!("{k}={d}")]);
        }
        argv.extend(self.optionen.iter().cloned());
        braucht.sort_unstable();
        braucht.dedup();
        let ordner = kettenname(&p.ordner, "");
        let ordner = match ordner.trim_end_matches('/') {
            "" => ".",
            o => o,
        };
        let umgebung = RustUmgebung::neu(ordner, &a.version)
            .map_err(|e| format!("package {}: {e}", a.name))?;
        self.aufrufe.push(Aufruf {
            paket: i,
            art,
            quelle,
            braucht,
            argv,
            umgebung,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rezept(pakete: &[&str]) -> RustRezept {
        RustRezept {
            pakete: pakete.iter().map(|p| (*p).to_owned()).collect(),
            rust_paket: None,
        }
    }

    fn ort() -> RustOrt {
        RustOrt::aus_rustc("/opt/rust/bin/rustc").expect("ort")
    }

    fn lesen(liste: &[(&str, &str)], muster: &[&str]) -> Result<Projekt, String> {
        lesen_mit(liste, muster, &ort())
    }

    fn lesen_mit(
        liste: &[(&str, &str)],
        muster: &[&str],
        ort: &RustOrt,
    ) -> Result<Projekt, String> {
        let d: Vec<(String, Vec<u8>)> = liste
            .iter()
            .map(|(n, t)| ((*n).to_owned(), t.as_bytes().to_vec()))
            .collect();
        Projekt::lesen(&d, &rezept(muster), &["-Dunsafe_code".into()], ort, None)
    }

    fn paket(name: &str, mehr: &str) -> String {
        format!("[package]\nname = \"{name}\"\nversion = \"1.2.3\"\nedition = \"2021\"\n{mehr}")
    }

    /// Grund, warum das einzige andere Paket neben einem guten nicht prüfbar ist.
    fn hindernis(cargo: &str, dateien: &[(&str, &str)]) -> String {
        let gut = paket("gut", "");
        let mut alle = vec![
            ("p/gut/Cargo.toml", gut.as_str()),
            ("p/gut/src/lib.rs", ""),
            ("p/x/Cargo.toml", cargo),
        ];
        alle.extend(dateien);
        let p = lesen(&alle, &["p/*"]).expect("ein Paket ist prüfbar");
        assert_eq!(p.pakete[0].hindernis, None);
        assert!(p.aufrufe.iter().all(|a| a.paket == 0), "{:?}", p.aufrufe);
        p.pakete[1].hindernis.clone().expect("Hindernis")
    }

    #[test]
    fn rezept_nennt_nur_ordner_im_arbeitsordner() {
        for m in ["crates/*", "a", ".", "a/b/c/x-*", "libs/core_*"] {
            rezept(&[m]).pruefen().expect(m);
        }
        for m in [
            "", "..", "../a", "a/../b", "/a", "a/", "a//b", r"a\b", "C:/a", "*/a", "a/**",
            "a/b*c*", "a b", "con", "a/./b",
        ] {
            assert!(rezept(&[m]).pruefen().is_err(), "{m:?}");
        }
        assert!(rezept(&[]).pruefen().is_err());
        assert!(rezept(&["a", "a"]).pruefen().is_err());
        let viele: Vec<String> = (0..=MAX_PAKETMUSTER).map(|i| format!("p{i}")).collect();
        let viele: Vec<&str> = viele.iter().map(String::as_str).collect();
        assert!(rezept(&viele).pruefen().is_err());
        rezept(&viele[1..]).pruefen().expect("genau die Grenze");
        for (h, gut) in [
            ("a".repeat(64), true),
            ("A".repeat(64), false),
            ("a".repeat(63), false),
        ] {
            let r = RustRezept {
                rust_paket: Some(h),
                ..rezept(&["a"])
            };
            assert_eq!(r.pruefen().is_ok(), gut);
        }
    }

    #[test]
    fn welche_dateien_ein_rezept_liest() {
        let r = rezept(&["crates/*", "."]);
        for n in [
            "Cargo.toml",
            "Cargo.lock",
            "clippy.toml",
            "build.rs",
            "src/lib.rs",
            "tests/a.rs",
            "crates/a/Cargo.toml",
            "crates/a/build.rs",
            "crates/a/src/b/c.rs",
            "crates/a/tests/b.rs",
        ] {
            assert!(r.liest(n, false), "{n}");
        }
        for n in [
            "crates/a/Cargo.lock",
            "src/x.json",
            "crates/a/README.md",
            "crates/a/benches/b.rs",
            "crates/a/examples/b.rs",
            "crates/a/b/src/x.rs",
            "crates/src.rs",
            "anders/a/src/lib.rs",
            "CRATES/a/src/lib.rs",
        ] {
            assert!(!r.liest(n, false), "{n}");
        }
        assert!(r.liest("CRATES/a/SRC/Lib.RS", true));
        // Die gemeinsame Datei gehört dazu, auch wenn das Rezept den Arbeitsordner nicht nennt
        assert!(rezept(&["crates/*"]).liest("Cargo.toml", false));
        assert!(!rezept(&["crates/*"]).liest("src/lib.rs", false));
    }

    /// Angriff: Ein Rezept kann keine Schalter einschleusen, die etwas ausführen oder lesen.
    #[test]
    fn angriff_nur_hinweise_des_compilers_als_option() {
        let pruefen = |o: &str| optionen_pruefen(&[o.to_owned()]);
        for o in ["-Dunsafe_code", "-Wunused", "-Adead_code", "-Fwarnings"] {
            pruefen(o).expect(o);
        }
        for o in [
            "-Clinker=x",
            "-Zunstable-options",
            "--cfg=x",
            "--extern=a=b.dll",
            "-Lx",
            "@datei",
            "-D",
            "-Da b",
            "-Dclippy::all",
            "-DA",
            "x.rs",
            "",
        ] {
            assert!(pruefen(o).is_err(), "{o:?}");
        }
        let viele = vec!["-Dwarnings".to_owned(); MAX_HINWEISE + 1];
        assert!(optionen_pruefen(&viele).is_err());
        assert!(optionen_pruefen(&viele[1..]).is_ok());
    }

    #[test]
    fn aufrufe_in_der_reihenfolge_der_abhaengigkeiten() {
        let p = lesen(
            &[
                ("Cargo.toml", "[workspace]\n[workspace.dependencies]\nzz = { path = \"p/zz\" }\n"),
                (
                    "p/aa/Cargo.toml",
                    &paket("aa", "[dependencies]\nzz.workspace = true\n[dev-dependencies]\nm-m = { path = \"../mm\" }\n"),
                ),
                ("p/aa/src/main.rs", "fn main() {}"),
                ("p/aa/src/bin/zwei.rs", "fn main() {}"),
                ("p/aa/tests/t.rs", ""),
                ("p/mm/Cargo.toml", &paket("m-m", "")),
                ("p/mm/src/lib.rs", ""),
                ("p/zz/Cargo.toml", &paket("zz", "[lib]\nname = \"zett\"\n")),
                ("p/zz/src/lib.rs", "#[test] fn t() {}"),
            ],
            &["p/*"],
        )
        .expect("projekt");
        let reihe: Vec<(&str, &str)> = p
            .aufrufe
            .iter()
            .map(|a| (a.quelle.as_str(), a.art.text()))
            .collect();
        assert_eq!(
            reihe,
            [
                ("mm/src/lib.rs", "bibliothek"),
                ("zz/src/lib.rs", "bibliothek"),
                ("aa/src/bin/zwei.rs", "programm"),
                ("aa/src/main.rs", "programm"),
                ("zz/src/lib.rs", "tests"),
                ("aa/tests/t.rs", "tests"),
            ]
        );
        let a = &p.aufrufe[5];
        assert_eq!(
            a.argv,
            [
                "--crate-name",
                "t",
                "--edition=2021",
                "aa/tests/t.rs",
                "--error-format=json",
                "--json=diagnostic-short",
                "--sysroot",
                "/opt/rust",
                "--test",
                "--emit=metadata=x.rmeta,dep-info=-",
                "-Cmetadata=tests-5",
                "-L",
                "dependency=.",
                "--extern",
                "m_m=libm_m.rmeta",
                "--extern",
                "zz=libzett.rmeta",
                "-Dunsafe_code",
            ]
        );
        assert_eq!(p.echter_name("aa/tests/t.rs"), "p/aa/tests/t.rs");
    }

    #[test]
    fn angaben_je_plattform() {
        let cargo = paket(
            "x",
            "[target.'cfg(windows)'.dependencies]\nw = { path = \"../w\" }\n\
             [target.'cfg(not(windows))'.dependencies]\nu = { path = \"../u\" }\n",
        );
        let (w, u) = (paket("w", ""), paket("u", ""));
        let d = [
            ("p/x/Cargo.toml", cargo.as_str()),
            ("p/x/src/lib.rs", ""),
            ("p/w/Cargo.toml", w.as_str()),
            ("p/w/src/lib.rs", ""),
            ("p/u/Cargo.toml", u.as_str()),
            ("p/u/src/lib.rs", ""),
        ];
        let windows = RustOrt::aus_rustc(r"C:\r\bin\rustc.exe").expect("ort");
        for (ort, da) in [(ort(), "u=libu.rmeta"), (windows, "w=libw.rmeta")] {
            let p = lesen_mit(&d, &["p/*"], &ort).expect("projekt");
            let x = p.aufrufe.iter().find(|a| a.quelle == "x/src/lib.rs");
            let externe: Vec<&String> = x
                .expect("x")
                .argv
                .iter()
                .filter(|a| a.contains(".rmeta") && !a.starts_with("--"))
                .collect();
            assert_eq!(externe, [da]);
        }
    }

    #[test]
    fn nicht_pruefbar_mit_grund() {
        let lib = [("p/x/src/lib.rs", "")];
        for (mehr, grund) in [
            ("build = \"b.rs\"\n", "build script"),
            ("[lib]\nproc-macro = true\n", "macro package"),
            (
                "[features]\ndefault = [\"a\"]\na = []\n",
                "default features",
            ),
            (
                "[dependencies]\nserde = \"1\"\n",
                "external package `serde`",
            ),
            ("[dependencies]\ny = { git = \"https://x\" }\n", "crates.io"),
            (
                "[dependencies]\ny = { path = \"../../../y\" }\n",
                "outside of the working",
            ),
            (
                "[dependencies]\ny = { path = \"/etc\" }\n",
                "outside of the working",
            ),
            (
                "[dependencies]\ny = { path = \"../y\" }\n",
                "this recipe does not read",
            ),
            (
                "[dependencies]\ngut = { path = \"../gut\", features = [\"a\"] }\n",
                "needs features of `gut`",
            ),
            ("[dependencies]\n\"a=b --cfg\" = \"1\"\n", "dependency name"),
            (
                "[dependencies]\ny.workspace = true\n",
                "[workspace.dependencies]",
            ),
            (
                "[target.'cfg(feature = \"a\")'.dependencies]\ny = \"1\"\n",
                "condition",
            ),
            (
                "[[bin]]\nname = \"b\"\nrequired-features = [\"a\"]\n",
                "needs features",
            ),
            (
                "[[bin]]\nname = \"b\"\npath = \"../../geheim.rs\"\n",
                "not found",
            ),
            ("[lib]\npath = \"../gut/src/lib.rs\"\n", "not found"),
            ("[lib]\nname = \"a --cfg b\"\n", "target name"),
        ] {
            let g = hindernis(&paket("x", mehr), &lib);
            assert!(g.contains(grund), "{mehr}: {g}");
        }
        for (cargo, dateien, grund) in [
            (
                paket("x", ""),
                vec![("p/x/build.rs", ""), lib[0]],
                "build script",
            ),
            (
                paket("x", ""),
                vec![("p/x/tests/t.rs", ""), ("p/x/src/a/b/c.rs", ""), lib[0]],
                "a/b/c.rs",
            ),
            (paket("x", ""), Vec::new(), "no source file"),
            (
                paket("x", "").replace("2021", "2015"),
                lib.to_vec(),
                "edition",
            ),
            (paket("x y", ""), lib.to_vec(), "package name"),
            (paket("gut", ""), lib.to_vec(), "exists twice"),
            ("[lib]\n".to_owned(), lib.to_vec(), "no [package]"),
        ] {
            let g = hindernis(&cargo, &dateien);
            assert!(g.contains(grund), "{cargo}: {g}");
        }
    }

    /// Was auf ein nicht prüfbares Paket aufbaut, ist es auch nicht, auch über mehrere Ebenen; brauchen
    /// es nur die Tests, dann nur sie.
    #[test]
    fn abhaengige_eines_nicht_pruefbaren_pakets() {
        let dep = |n: &str| format!("[dependencies]\n{n} = {{ path = \"../{n}\" }}\n");
        let (a, b, c, d) = (
            paket("a", "[dependencies]\nserde = \"1\"\n"),
            paket("b", &dep("a")),
            paket("c", &dep("b")),
            paket("d", &dep("a").replace("[dep", "[dev-dep")),
        );
        let p = lesen(
            &[
                ("p/a/Cargo.toml", &a),
                ("p/a/src/lib.rs", ""),
                ("p/b/Cargo.toml", &b),
                ("p/b/src/lib.rs", ""),
                ("p/c/Cargo.toml", &c),
                ("p/c/src/lib.rs", ""),
                ("p/d/Cargo.toml", &d),
                ("p/d/src/lib.rs", ""),
                ("p/d/tests/t.rs", ""),
            ],
            &["p/*"],
        )
        .expect("d ist prüfbar");
        let grund = |i: usize| p.pakete[i].hindernis.as_deref().unwrap_or_default();
        assert_eq!(grund(1), "it depends on a, which is not checked");
        assert_eq!(grund(2), "it depends on b, which is not checked");
        assert_eq!(p.pakete[3].hindernis, None);
        assert_eq!(
            p.pakete[3].hindernis_tests.as_deref(),
            Some("it depends on a, which is not checked")
        );
        assert_eq!(p.aufrufe.len(), 1);
    }

    /// Nur was wahlweise und ausgeschaltet ist, zählt nicht.
    #[test]
    fn wahlweise_abhaengigkeit_zaehlt_nicht() {
        let c = paket(
            "x",
            "[dependencies]\nserde = { version = \"1\", optional = true }\n",
        );
        let p = lesen(&[("p/x/Cargo.toml", &c), ("p/x/src/lib.rs", "")], &["p/*"]).expect("gut");
        assert_eq!(p.pakete[0].hindernis, None);
    }

    /// Nur die Tests brauchen das fremde Paket: Der Code selbst wird geprüft.
    #[test]
    fn hindernis_nur_in_den_tests() {
        let c = paket("x", "[dev-dependencies]\ntempfile = \"3\"\n");
        let p = lesen(
            &[
                ("p/x/Cargo.toml", &c),
                ("p/x/src/lib.rs", "#[test] fn t() {}"),
                ("p/x/tests/t.rs", ""),
            ],
            &["p/*"],
        )
        .expect("gut");
        assert_eq!(p.pakete[0].hindernis, None);
        assert!(p.pakete[0]
            .hindernis_tests
            .as_deref()
            .expect("grund")
            .contains("tempfile"));
        assert_eq!(p.aufrufe.len(), 1);
    }

    /// Daran scheitert auch `cargo`, oder es gibt nichts zu prüfen: kein Lauf.
    #[test]
    fn fehler_vor_dem_lauf() {
        let (a, b) = (
            paket("a", "[dependencies]\nb = { path = \"../b\" }\n"),
            paket("b", "[dependencies]\na = { path = \"../a\" }\n"),
        );
        let kreis = lesen(
            &[
                ("p/a/Cargo.toml", &a),
                ("p/a/src/lib.rs", ""),
                ("p/b/Cargo.toml", &b),
                ("p/b/src/lib.rs", ""),
            ],
            &["p/*"],
        );
        assert!(kreis.expect_err("kreis").contains("circle (a, b)"));
        let g = lesen(
            &[
                ("p/a/Cargo.toml", "[package]\nname = \n"),
                ("p/a/src/lib.rs", ""),
            ],
            &["p/*"],
        );
        let g = g.expect_err("syntax");
        assert!(g.starts_with("p/a/Cargo.toml:2:"), "{g}");
        assert!(lesen(&[("p/a/src/lib.rs", "")], &["p/*"])
            .expect_err("ohne Cargo.toml")
            .contains("no Rust package found"));
        let c = paket("a", "[dependencies]\nserde = \"1\"\n");
        assert!(
            lesen(&[("p/a/Cargo.toml", &c), ("p/a/src/lib.rs", "")], &["p/*"])
                .expect_err("nichts prüfbar")
                .contains("no Rust package can be checked")
        );
        // Gleiche Ordnernamen an zwei Stellen fielen in der Kette zusammen
        let (a, b) = (paket("a", ""), paket("b", ""));
        assert!(lesen(
            &[
                ("p/a/Cargo.toml", &a),
                ("p/a/src/lib.rs", ""),
                ("q/a/Cargo.toml", &b),
                ("q/a/src/lib.rs", ""),
            ],
            &["p/*", "q/*"],
        )
        .expect_err("gleicher Name")
        .contains("same name"));
    }

    #[test]
    fn paket_im_arbeitsordner_selbst() {
        let c = paket("wurzel", "[[test]]\nname = \"e\"\nharness = false\n");
        let p = lesen(
            &[
                ("Cargo.toml", &c),
                ("src/lib.rs", ""),
                ("tests/e.rs", "fn main() {}"),
            ],
            &["."],
        )
        .expect("projekt");
        assert_eq!(p.pakete[0].ordner, "");
        assert_eq!(p.aufrufe[0].quelle, "src/lib.rs");
        assert_eq!(p.aufrufe[1].art, Zielart::EigenerTest);
        assert!(p.aufrufe[1]
            .argv
            .contains(&"wurzel=libwurzel.rmeta".to_owned()));
        assert_eq!(
            p.aufrufe[1].umgebung.werte().into_iter().next(),
            Some(("CARGO_MANIFEST_DIR", "."))
        );
    }
}
