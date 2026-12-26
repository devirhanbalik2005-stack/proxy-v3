//! Format der Spur (AP 4.L, L-1): eine JSON-Zeile je Eintrag. Die erste Zeile einer Datei ist der
//! [`Kopf`], die letzte bei geordnetem Ende der [`Schluss`]; dazwischen stehen [`Eintrag`]e.
//!
//! **Keine Inhalte.** Freie Texte kommen nur über [`kennung`] hinein: Was nicht wie eine technische
//! Kennung aussieht, wird durch Hash und Länge ersetzt. Daten stehen als [`Verweis`] (Art, Hash,
//! Zeichen). Jeder Wert steht in [`FELDER`] mit Einheit, Herkunft und Kennzeichen.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Version des Formats.
pub const VERSION: u32 = 1;

/// Längste Kennung in Zeichen.
pub const KENNUNG_MAX: usize = 128;

/// Was eine Zeile festhält.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Art {
    /// Ein Abschnitt beginnt. Fehlt das Ende, wurde er unterbrochen.
    Beginn,
    /// Ein Abschnitt endet (gleiche `nr` wie der Beginn, mit `dauer_us`).
    Ende,
    /// Ein einzelnes Ereignis; mit `dauer_us` ein Abschnitt, der zu diesem Zeitpunkt schon fertig war.
    Punkt,
}

/// Status eines Eintrags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Nur bei [`Art::Beginn`].
    Begonnen,
    Ok,
    Fehler,
    Abgelehnt,
    Abgebrochen,
    Frist,
    /// Vergibt nur die Auswertung: Das Ende fehlt.
    Unterbrochen,
    /// Vergibt nur die Auswertung: Die Quelle nennt keinen Status.
    Unbekannt,
}

impl Status {
    pub fn als_str(self) -> &'static str {
        match self {
            Status::Begonnen => "begonnen",
            Status::Ok => "ok",
            Status::Fehler => "fehler",
            Status::Abgelehnt => "abgelehnt",
            Status::Abgebrochen => "abgebrochen",
            Status::Frist => "frist",
            Status::Unterbrochen => "unterbrochen",
            Status::Unbekannt => "unbekannt",
        }
    }
}

/// Verweis auf Daten, die ein Schritt bekommt oder weitergibt: nie der Inhalt selbst.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verweis {
    /// Art der Daten (`nachricht`, `systemprompt`, `neu:tool`, …).
    pub art: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub sha256: String,
    /// Länge in Zeichen (Unicode-Skalarwerte), bei Daten ohne gültiges UTF-8 in Bytes.
    pub zeichen: u64,
    /// Nur wenn Inhalte abgelegt werden: `false`, wenn dieser nicht abgelegt wurde (Zugangsdaten
    /// darin oder Schreibfehler).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abgelegt: Option<bool>,
}

/// Technischer Wert eines Eintrags. Texte nur als Kennung.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Wert {
    Ja(bool),
    Zahl(i64),
    Kommazahl(f64),
    Name(String),
}

impl Wert {
    pub fn zahl(&self) -> Option<i64> {
        match self {
            Wert::Zahl(z) => Some(*z),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Wert::Name(n) => Some(n),
            _ => None,
        }
    }

    pub fn ja(&self) -> Option<bool> {
        match self {
            Wert::Ja(b) => Some(*b),
            _ => None,
        }
    }
}

impl From<bool> for Wert {
    fn from(v: bool) -> Self {
        Wert::Ja(v)
    }
}

impl From<i64> for Wert {
    fn from(v: i64) -> Self {
        Wert::Zahl(v)
    }
}

impl From<u64> for Wert {
    fn from(v: u64) -> Self {
        Wert::Zahl(i64::try_from(v).unwrap_or(i64::MAX))
    }
}

impl From<usize> for Wert {
    fn from(v: usize) -> Self {
        Wert::Zahl(i64::try_from(v).unwrap_or(i64::MAX))
    }
}

impl From<f64> for Wert {
    fn from(v: f64) -> Self {
        Wert::Kommazahl(v)
    }
}

impl From<&str> for Wert {
    fn from(v: &str) -> Self {
        Wert::Name(kennung(v))
    }
}

/// Eine Zeile der Spur.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Eintrag {
    pub v: u32,
    /// Eine Trace-ID je Aufgabe, in jeder Zeile ([`trace_id`]).
    pub trace: String,
    /// Prozess (`p1`, `p2`, … je Ordner). `prozess` und `nr` zusammen sind die Ereignis-ID.
    pub prozess: String,
    /// Laufende Nummer im Prozess; Beginn und Ende eines Abschnitts tragen dieselbe.
    pub nr: u64,
    /// Laufende Nummer der Zeile; eine Lücke zeigt verlorene Einträge.
    pub zeile: u64,
    /// Übergeordneter Abschnitt im selben Prozess.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eltern: Option<u64>,
    /// Ausführungszweig: Nummer des Zuges; parallele Züge haben verschiedene Zweige.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zweig: Option<u64>,
    pub art: Art,
    /// Mikrosekunden seit dem Kopf der Datei (monotone Uhr).
    pub t_us: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dauer_us: Option<u64>,
    pub modul: String,
    pub funktion: String,
    pub schritt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sitzung: Option<String>,
    /// ID des Werkzeugaufrufs (wie im Event Store).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aufruf: Option<String>,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ein: Vec<Verweis>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aus: Vec<Verweis>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub werte: BTreeMap<String, Wert>,
    /// Felder, die hier hätten stehen können, aber nicht verfügbar sind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nv: Vec<String>,
}

/// Erste Zeile einer Datei.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kopf {
    pub v: u32,
    pub art: String,
    pub trace: String,
    /// Hauptaufgabe (Wurzel über `parent_id`).
    pub task: String,
    pub prozess: String,
    pub pid: u32,
    pub programm: String,
    pub version: String,
    pub befehl: String,
    pub os: String,
    /// UTC zum Zeitpunkt `t_us` = 0.
    pub utc_us: i64,
    /// Ob Inhalte getrennt abgelegt werden.
    pub inhalte: bool,
}

/// Letzte Zeile bei geordnetem Ende; fehlt sie, endete der Prozess vorher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schluss {
    pub v: u32,
    pub art: String,
    pub trace: String,
    pub prozess: String,
    pub status: Status,
    pub zeile: u64,
    pub t_us: u64,
    /// UTC beim Ende; der Unterschied zu Anker plus `t_us` zeigt eine verstellte Uhr.
    pub utc_us: i64,
    pub bytes: u64,
    /// Zeilen, die wegen der Obergrenze der Datei fehlen.
    pub verworfen: u64,
    /// Zeilen, die nicht geschrieben werden konnten.
    pub schreibfehler: u64,
    /// Zeit in den Funktionen der Aufnahme (gemessen, Summe über alle Threads).
    pub eigen_us: u64,
}

/// Kennung für die Spur: technische Zeichen, höchstens [`KENNUNG_MAX`]. Alles andere (Leerraum,
/// Umlaute, Satzzeichen, lange Texte) könnte Inhalt sein und wird zu `~<Hash>:<Zeichen>`.
pub fn kennung(text: &str) -> String {
    let erlaubt = |c: char| c.is_ascii_alphanumeric() || "._:/-+#@".contains(c);
    if !text.is_empty() && text.len() <= KENNUNG_MAX && text.chars().all(erlaubt) {
        return text.to_owned();
    }
    let h = sha256_hex(text.as_bytes());
    format!("~{}:{}", &h[..16], text.chars().count())
}

/// SHA-256 als Hexzahl.
pub fn sha256_hex(daten: &[u8]) -> String {
    hex(&Sha256::digest(daten))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut aus = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(aus, "{b:02x}");
    }
    aus
}

/// Trace-ID einer Hauptaufgabe: die ersten 16 Bytes von SHA-256 über einen festen Vorsatz, den Hash
/// des ersten Ereignisses im Event Store und die Task-ID (32 Hexzeichen wie in W3C Trace Context).
/// Berechnet statt gewürfelt: gleich bei jeder Auswertung, auch für Läufe ohne Spur.
pub fn trace_id(erster_hash: &str, haupttask: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"proxy-trace/1\0");
    h.update(erster_hash.as_bytes());
    h.update(b"\0");
    h.update(haupttask.as_bytes());
    let mut t = hex(&h.finalize());
    t.truncate(32);
    t
}

/// Wie ein Wert zustande kam.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kennzeichen {
    Gemessen,
    Abgeleitet,
}

/// Ein Feld der Spur oder der Auswertung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Feld {
    pub name: &'static str,
    pub einheit: &'static str,
    pub kennzeichen: Kennzeichen,
    pub quelle: &'static str,
}

const fn g(name: &'static str, einheit: &'static str, quelle: &'static str) -> Feld {
    Feld {
        name,
        einheit,
        kennzeichen: Kennzeichen::Gemessen,
        quelle,
    }
}

const fn a(name: &'static str, einheit: &'static str, quelle: &'static str) -> Feld {
    Feld {
        name,
        einheit,
        kennzeichen: Kennzeichen::Abgeleitet,
        quelle,
    }
}

/// Alle Felder unter `werte`. Ein Feld ohne Eintrag hier nimmt die Aufnahme nicht an.
pub const FELDER: &[Feld] = &[
    // Eingang, Vorbereitung und Kontext
    g("rolle", "Name", "Sitzung"),
    g("stufe", "Name", "Wahl der Modellstufe"),
    g("profil", "Name", "Profildatei"),
    g("server", "Name", "Profildatei"),
    g("herkunft", "Name", "Wahl der Modellstufe"),
    g("zugart", "Name", "zug"),
    g("straenge", "Anzahl", "ablauf"),
    g("kontext_tokens", "Tokens", "Profildatei"),
    g("max_schritte", "Anzahl", "Befehl"),
    g("frist_gesetzt", "ja/nein", "Befehl"),
    g("mitschrift", "ja/nein", "Befehl"),
    // Anfrage an das Modell und ihre Veränderung
    g("version", "Nummer", "Anfrage im Zug"),
    g("nachrichten", "Anzahl", "gesendete Anfrage"),
    g("werkzeuge", "Anzahl", "gesendete Anfrage"),
    g("zeichen", "Zeichen", "gesendete Anfrage"),
    g("zeichen_vorher", "Zeichen", "vorige Anfrage"),
    a(
        "zeichen_aenderung",
        "Zeichen",
        "Differenz zur vorigen Anfrage",
    ),
    a(
        "unveraendert",
        "Anzahl",
        "Vergleich mit der vorigen Anfrage",
    ),
    a("neu", "Anzahl", "Vergleich mit der vorigen Anfrage"),
    a("entfernt", "Anzahl", "Vergleich mit der vorigen Anfrage"),
    a(
        "anfang_gleich",
        "Anzahl",
        "Vergleich mit der vorigen Anfrage",
    ),
    a(
        "systemprompt_geaendert",
        "ja/nein",
        "Vergleich mit der vorigen Anfrage",
    ),
    a(
        "werkzeuge_geaendert",
        "ja/nein",
        "Vergleich mit der vorigen Anfrage",
    ),
    g(
        "zugnachricht_enthalten",
        "ja/nein",
        "Suche in der gesendeten Anfrage",
    ),
    // Modellaufruf
    g("slot_us", "µs", "Warteschlange des Modellservers"),
    g("strom_offen_us", "µs", "Antwort des Servers begonnen"),
    g(
        "erstes_zeichen_us",
        "µs",
        "erstes Element des Antwortstroms",
    ),
    g("eingabe_tokens", "Tokens", "Modellserver"),
    g("ausgabe_tokens", "Tokens", "Modellserver"),
    g("cache_tokens", "Tokens", "Modellserver"),
    g("antwort_id", "Kennung", "Modellserver"),
    g("grund_ende", "Name", "Modellserver"),
    g("teile", "Anzahl", "Antwortstrom"),
    g("werkzeugaufrufe", "Anzahl", "Antwortstrom"),
    g("fehlerart", "Name", "Fehlertyp"),
    g("versuch", "Nummer", "Wiederholung im Modellaufruf"),
    g("versuche_max", "Anzahl", "Wiederholung im Modellaufruf"),
    g("zweck", "Name", "Goose"),
    // Goose
    g("operation", "Name", "Goose"),
    g("ereignisse", "Anzahl", "Strom von Goose"),
    g("rolle_nachricht", "Name", "Strom von Goose"),
    g(
        "leer_anzahl",
        "Anzahl",
        "Operationen des Proxy ohne Wirkung",
    ),
    g("leer_us", "µs", "Operationen des Proxy ohne Wirkung"),
    // Werkzeuge, Prüflauf, Richtlinie
    g("werkzeug", "Name", "Werkzeugaufruf"),
    g("erweiterung", "Name", "Werkzeugaufruf"),
    g("wirkung", "Name", "Richtlinie"),
    g("pruefauftrag", "Kennung", "Prüflauf"),
    g("ergebnis", "Name", "Prüflauf oder Stop-Gate"),
    g("schritte", "Anzahl", "Prüflauf"),
    // Ende
    g("ausgang", "Name", "Zugende"),
    g("abgeschlossen", "ja/nein", "Zugende"),
    g("zustand", "Name", "Task"),
    // Nur in der Auswertung, aus dem Event Store
    g("von", "Name", "Task"),
    g("freigabe_art", "Name", "Freigabe"),
    g("mensch", "ja/nein", "Freigabe"),
    g("anlass", "Name", "Context Engine"),
    g("schichten", "Anzahl", "Context Engine"),
    g("gekuerzt", "Anzahl", "Context Engine"),
    g("budget_tokens", "Tokens", "Context Engine"),
    g("verdichtung_nr", "Nummer", "Context Engine"),
    g("nachweise", "Anzahl", "Stop-Gate"),
    a("grund", "Name", "Stop-Gate, Wortlaut nach festen Mustern"),
    g("entscheidungen", "Anzahl", "Richtlinie"),
    a("regel", "Name", "Richtlinie, Wortlaut nach festen Mustern"),
    a("ordner", "Pfad", "Richtlinie, relativ zum Projekt"),
    g("frage", "Name", "geführter Ablauf"),
    g("antwort", "Name", "geführter Ablauf"),
    g("quellen", "Anzahl", "Prüfkette"),
    g("programm", "Name", "Broker-Auftrag"),
    g("rolle_auftrag", "Name", "Broker-Auftrag"),
    a("start_us", "µs", "Auftrag angefordert bis gestartet"),
    g("laufzeit_us", "µs", "Broker, auf 1 ms genau"),
    g("cpu_nutzer_us", "µs", "Broker, Zeitscheiben von Windows"),
    g("cpu_kern_us", "µs", "Broker, Zeitscheiben von Windows"),
    g("exit_code", "Zahl", "Broker"),
    g("prozesse", "Anzahl", "Broker"),
    g("ende_art", "Name", "Broker"),
    g("abbruch", "Name", "Broker"),
    g("grenze", "Name", "Broker"),
    // Nur in der Auswertung, aus dem Log des Modellservers
    g("prefill_us", "µs", "Serverlog"),
    g("generierung_us", "µs", "Serverlog"),
    g("verarbeitet_tokens", "Tokens", "Serverlog"),
    a("tokens_je_s", "Tokens/s", "Ausgabe durch Generierungszeit"),
    a(
        "rest_us",
        "µs",
        "Dauer ohne Warteschlange, Prefill und Generierung",
    ),
];

/// Ein Feld aus [`FELDER`].
pub fn feld(name: &str) -> Option<&'static Feld> {
    FELDER.iter().find(|f| f.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kennung_laesst_nur_technische_zeichen_durch() {
        for gut in [
            "k2-w3-F01-3.schritt-s1",
            "20261224_67",
            "GWrMqgBLMzp2S0pYce5TAmoBzhuayq1L",
            "proxy_verify__build",
            "unsloth/Qwen3-Coder:Q8_0",
        ] {
            assert_eq!(kennung(gut), gut);
        }
        for schlecht in [
            "",
            "zwei Worte",
            "Zeile\nZeile",
            "ä",
            "\"x\"",
            "a=b",
            &"x".repeat(KENNUNG_MAX + 1),
        ] {
            let k = kennung(schlecht);
            assert!(k.starts_with('~'), "{k}");
            assert!(k.ends_with(&format!(":{}", schlecht.chars().count())));
            assert!(schlecht.is_empty() || !k.contains(schlecht));
        }
        assert_ne!(kennung("zwei Worte"), kennung("drei Worte"));
    }

    #[test]
    fn trace_id_fest_und_verschieden() {
        let t = trace_id("abc", "aufgabe-1");
        assert_eq!(t.len(), 32);
        assert!(t.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(t, trace_id("abc", "aufgabe-1"));
        // Fester Wert: Eine Änderung der Berechnung bricht die Zuordnung alter Spuren
        assert_eq!(t, "95194b0d32bcac12a65dd727be92a3bc");
        assert_ne!(t, trace_id("abd", "aufgabe-1"));
        assert_ne!(t, trace_id("abc", "aufgabe-2"));
        assert_ne!(trace_id("ab", "c"), trace_id("a", "bc"));
    }

    #[test]
    fn felder_eindeutig() {
        let mut namen: Vec<_> = FELDER.iter().map(|f| f.name).collect();
        namen.sort_unstable();
        let n = namen.len();
        namen.dedup();
        assert_eq!(n, namen.len());
        assert_eq!(
            feld("neu").map(|f| f.kennzeichen),
            Some(Kennzeichen::Abgeleitet)
        );
        assert!(feld("gibt_es_nicht").is_none());
    }

    #[test]
    fn rundreise() {
        let e = Eintrag {
            v: VERSION,
            trace: "t".into(),
            prozess: "p1".into(),
            nr: 3,
            zeile: 7,
            eltern: Some(1),
            zweig: None,
            art: Art::Ende,
            t_us: 12,
            dauer_us: Some(4),
            modul: "modell".into(),
            funktion: "stream".into(),
            schritt: "modell.aufruf".into(),
            task: None,
            sitzung: None,
            aufruf: None,
            status: Status::Frist,
            ein: vec![Verweis {
                art: "nachricht".into(),
                id: None,
                sha256: "00".into(),
                zeichen: 2,
                abgelegt: None,
            }],
            aus: Vec::new(),
            werte: BTreeMap::from([
                ("a".into(), Wert::Ja(true)),
                ("b".into(), Wert::Zahl(-1)),
                ("c".into(), Wert::Kommazahl(1.5)),
                ("d".into(), Wert::from("x")),
            ]),
            nv: vec!["zweck".into()],
        };
        let t = serde_json::to_string(&e).expect("json");
        assert_eq!(serde_json::from_str::<Eintrag>(&t).expect("eintrag"), e);
        assert!(t.contains("\"status\":\"frist\"") && t.contains("\"art\":\"ende\""));
    }
}
