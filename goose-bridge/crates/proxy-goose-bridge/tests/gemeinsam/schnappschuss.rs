//! CX-B (CX-03): Kontextbilder. Eine Anfrage an das Modell als lesbarer Text, verglichen mit einer
//! abgelegten Datei (`tests/daten/kontextbild/`).
//!
//! Ersetzt wird nur, was sich von Lauf zu Lauf oder je Rechner ändert: der Ordner des Tests samt
//! Pfadtrennern dahinter, Kennungen der Werkzeugaufrufe, SHA-256, Datum und Uhrzeit und der Name des
//! Betriebssystems im Systemtext. Kennungen und SHA-256 sind nummeriert, gleiche Werte haben die
//! gleiche Nummer. Zeiten haben keine: Ob zwei Anfragen in dieselbe Minute fallen, ist Zufall.
//!
//! Alles andere steht Zeichen für Zeichen da. Ein Feld, das hier nicht vorgesehen ist, ist ein Fehler
//! und fällt nicht still weg.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

/// Erneuert die abgelegten Bilder statt zu vergleichen; in der CI gesperrt.
pub const NEU: &str = "PROXY_KONTEXTBILD_NEU";

/// Eine Anfrage in drei Teilen. Systemtext und Werkzeuge sind in allen Abläufen gleich und liegen
/// deshalb nur einmal ab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bild {
    pub system: String,
    pub werkzeuge: String,
    /// Einstellungen der Anfrage und alle übrigen Nachrichten.
    pub verlauf: String,
}

#[derive(Default)]
struct Ersetzer {
    /// Ordner des Tests, in der Schreibweise des Systems.
    ordner: String,
    aufrufe: Vec<String>,
    hashes: Vec<String>,
}

fn nummer(bekannt: &mut Vec<String>, wert: &str) -> usize {
    match bekannt.iter().position(|b| b == wert) {
        Some(i) => i + 1,
        None => {
            bekannt.push(wert.to_owned());
            bekannt.len()
        }
    }
}

/// Länge von Datum und Uhrzeit am Anfang von `t`, auch mit Sekunden und Abstand zu UTC.
fn zeit_am_anfang(t: &str) -> Option<usize> {
    let passt = |t: &str, form: &str| {
        t.len() >= form.len()
            && t.bytes().zip(form.bytes()).all(|(b, f)| match f {
                b'd' => b.is_ascii_digit(),
                b'T' => b == b'T' || b == b' ',
                b'+' => b == b'+' || b == b'-',
                f => b == f,
            })
    };
    let mut n = 0;
    for (form, pflicht) in [
        ("dddd-dd-ddTdd:dd", true),
        (":dd", false),
        (" +dd:dd", false),
    ] {
        if passt(&t[n..], form) {
            n += form.len();
        } else if pflicht {
            return None;
        }
    }
    Some(n)
}

/// Ein SHA-256 am Anfang von `t`: genau 64 kleine Hexziffern.
fn hash_am_anfang(t: &str) -> Option<&str> {
    let n = t
        .bytes()
        .take_while(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        .count();
    (n == 64).then(|| &t[..n])
}

impl Ersetzer {
    fn text(&mut self, t: &str) -> String {
        let mut aus = String::new();
        let mut rest = t;
        let mut davor: Option<char> = None;
        while let Some(c) = rest.chars().next() {
            let mitten = davor.is_some_and(|d| d.is_ascii_alphanumeric());
            let n = if rest.starts_with(&self.ordner) {
                aus.push_str("<Ordner>");
                let pfad = &rest[self.ordner.len()..];
                let ende = pfad
                    .find(|c: char| c.is_whitespace() || "<>\"'|?*:,;()".contains(c))
                    .unwrap_or(pfad.len());
                let trenner = std::path::MAIN_SEPARATOR;
                aus.push_str(&pfad[..ende].replace(trenner, "/"));
                self.ordner.len() + ende
            } else if let Some(n) = zeit_am_anfang(rest).filter(|_| !mitten) {
                aus.push_str("<Zeit>");
                n
            } else if let Some(h) = hash_am_anfang(rest).filter(|_| !mitten) {
                aus.push_str(&format!("<SHA-256 {}>", nummer(&mut self.hashes, h)));
                h.len()
            } else {
                aus.push(c);
                c.len_utf8()
            };
            davor = rest[..n].chars().next_back();
            rest = &rest[n..];
        }
        aus
    }

    fn aufruf(&mut self, id: &str) -> String {
        format!("<Aufruf {}>", nummer(&mut self.aufrufe, id))
    }

    fn json(&mut self, v: &Value) -> Value {
        match v {
            Value::String(t) => Value::String(self.text(t)),
            Value::Array(l) => Value::Array(l.iter().map(|x| self.json(x)).collect()),
            Value::Object(o) => {
                Value::Object(o.iter().map(|(k, x)| (k.clone(), self.json(x))).collect())
            }
            _ => v.clone(),
        }
    }
}

/// Jede Zeile mit `| ` davor: So bleiben Leerzeichen am Ende, leere Zeilen und ein Umbruch am Schluss
/// sichtbar, und kein Text sieht aus wie eine Überschrift des Bildes.
fn zeilen(t: &str) -> String {
    t.split('\n')
        .map(|z| {
            let z: String = z
                .chars()
                .map(|c| {
                    if c.is_control() && c != '\t' {
                        c.escape_default().to_string()
                    } else {
                        c.to_string()
                    }
                })
                .collect();
            format!("| {z}\n")
        })
        .collect()
}

fn schoen(v: &Value) -> String {
    serde_json::to_string_pretty(v).expect("json")
}

fn objekt<'a>(v: &'a Value, ort: &str, erlaubt: &[&str]) -> Result<&'a Map<String, Value>, String> {
    let o = v.as_object().ok_or(format!("{ort}: kein Objekt"))?;
    match o.keys().find(|k| !erlaubt.contains(&k.as_str())) {
        Some(k) => Err(format!("{ort}: unbekanntes Feld {k:?}")),
        None => Ok(o),
    }
}

fn feld<'a>(o: &'a Map<String, Value>, ort: &str, name: &str) -> Result<&'a str, String> {
    o.get(name)
        .and_then(Value::as_str)
        .ok_or(format!("{ort}: {name} fehlt oder ist kein Text"))
}

/// Stellt eine Anfrage dar. `ordner` ist der Ordner des Tests, `system` der Name des Betriebssystems,
/// wie ihn der Systemtext nennt. `Err`: Die Anfrage enthält etwas, das dieses Bild nicht zeigt.
pub fn darstellen(anfrage: &Value, ordner: &Path, system: &str) -> Result<Bild, String> {
    let mut e = Ersetzer {
        ordner: ordner.to_str().ok_or("Ordner ist kein Unicode")?.to_owned(),
        ..Ersetzer::default()
    };
    let o = objekt(
        anfrage,
        "Anfrage",
        &[
            "model",
            "messages",
            "tools",
            "tool_choice",
            "stream",
            "stream_options",
        ],
    )?;
    let mut verlauf = String::from("=== Einstellungen ===\n");
    for (k, v) in o {
        if k != "messages" && k != "tools" {
            verlauf.push_str(&format!("{k}: {v}\n"));
        }
    }
    let nachrichten = o
        .get("messages")
        .and_then(Value::as_array)
        .ok_or("messages fehlt")?;
    let mut systemtext = None;
    for (i, n) in nachrichten.iter().enumerate() {
        let ort = format!("Nachricht {}", i + 1);
        let m = objekt(n, &ort, &["role", "content", "tool_calls", "tool_call_id"])?;
        let rolle = feld(m, &ort, "role")?;
        let inhalt = match m.get("content") {
            Some(Value::String(t)) => Some(e.text(t)),
            None | Some(Value::Null) => None,
            Some(_) => return Err(format!("{ort}: content ist kein Text")),
        };
        if i == 0 {
            if rolle != "system" || m.len() != 2 {
                return Err(format!("{ort}: kein reiner Systemtext"));
            }
            let t = inhalt.ok_or(format!("{ort}: kein Text"))?;
            let satz = |s: &str| format!(" in one project directory on {s}.\n");
            if t.matches(&satz(system)).count() != 1 {
                return Err(format!("{ort}: Betriebssystem {system} nicht genannt"));
            }
            systemtext = Some(zeilen(&t.replace(&satz(system), &satz("<System>"))));
            continue;
        }
        verlauf.push_str(&format!("\n=== {ort}: {rolle}"));
        if m.contains_key("tool_call_id") {
            let id = feld(m, &ort, "tool_call_id")?;
            verlauf.push_str(&format!(", Antwort auf {}", e.aufruf(id)));
        }
        verlauf.push_str(" ===\n");
        if let Some(t) = inhalt {
            verlauf.push_str(&zeilen(&t));
        }
        let aufrufe = match m.get("tool_calls") {
            None => &Vec::new(),
            Some(l) => l.as_array().ok_or(format!("{ort}: tool_calls"))?,
        };
        for a in aufrufe {
            let ort = format!("{ort}, Aufruf");
            let a = objekt(a, &ort, &["id", "type", "function"])?;
            let art = feld(a, &ort, "type")?;
            if art != "function" {
                return Err(format!("{ort}: unbekannte Art {art:?}"));
            }
            let f = a.get("function").unwrap_or(&Value::Null);
            let f = objekt(f, &ort, &["name", "arguments"])?;
            let args: Value = serde_json::from_str(feld(f, &ort, "arguments")?)
                .map_err(|x| format!("{ort}: arguments: {x}"))?;
            verlauf.push_str(&format!(
                "--- {} {}\n{}",
                e.aufruf(feld(a, &ort, "id")?),
                feld(f, &ort, "name")?,
                zeilen(&schoen(&e.json(&args)))
            ));
        }
    }
    Ok(Bild {
        system: systemtext.ok_or("kein Systemtext")?,
        // Rohes JSON: Hier steht jedes Feld da, auch ein neues
        werkzeuge: schoen(o.get("tools").ok_or("tools fehlt")?) + "\n",
        verlauf,
    })
}

/// Darf der Test die Bilder neu schreiben? Nur mit `PROXY_KONTEXTBILD_NEU=1` und nie in der CI.
pub fn erneuern(neu: Option<&str>, ci: Option<&str>) -> Result<bool, String> {
    match (neu, ci) {
        (None, _) => Ok(false),
        (Some(_), Some(_)) => Err(format!("{NEU} ist in der CI gesperrt")),
        (Some("1"), None) => Ok(true),
        (Some(w), None) => Err(format!("{NEU}={w}: Nur 1 ist möglich")),
    }
}

pub fn ablage() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/daten/kontextbild")
}

/// Erste Stelle, an der `ist` von `soll` abweicht, mit den Zeilen davor.
pub fn unterschied(soll: &str, ist: &str) -> Option<String> {
    if soll == ist {
        return None;
    }
    let (s, i): (Vec<&str>, Vec<&str>) = (soll.split('\n').collect(), ist.split('\n').collect());
    let n = s.iter().zip(&i).take_while(|(a, b)| a == b).count();
    let zeile = |l: &[&str]| l.get(n).map_or("(Ende)".to_owned(), |z| format!("{z:?}"));
    Some(format!(
        "Zeile {}, nach {:?}:\n  abgelegt: {}\n  jetzt:    {}",
        n + 1,
        &s[n.saturating_sub(2)..n],
        zeile(&s),
        zeile(&i)
    ))
}

/// Vergleicht `ist` mit der abgelegten Datei `name` oder erneuert sie ([`erneuern`]).
pub fn vergleichen(name: &str, ist: &str) -> Result<(), String> {
    let datei = ablage().join(format!("{name}.txt"));
    let lies = |n: &str| std::env::var(n).ok();
    if erneuern(lies(NEU).as_deref(), lies("CI").as_deref())? {
        std::fs::create_dir_all(ablage()).map_err(|e| e.to_string())?;
        return std::fs::write(&datei, ist).map_err(|e| e.to_string());
    }
    let soll = std::fs::read_to_string(&datei).map_err(|e| format!("{name}.txt: {e}"))?;
    match unterschied(&soll, ist) {
        None => Ok(()),
        Some(u) => Err(format!(
            "{name}.txt passt nicht mehr. Ist die Änderung gewollt, die Datei mit {NEU}=1 erneuern \
             und den Unterschied durchsehen.\n{u}"
        )),
    }
}
