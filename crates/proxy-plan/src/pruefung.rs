//! Prüfung einer Einreichung, Lesen eines gespeicherten Plans, Fortschreiben einer neuen Version.
//!
//! Die Prüfung sammelt alle Fehler (höchstens [`MAX_FEHLER`]) mit Ort, damit das Modell einen
//! ungültigen Plan in einem Versuch korrigieren kann. Regeln (Plan Abschnitt 5.3, D-I6):
//!
//! - Format 1, `task` = Workflow-Task, 1 bis [`MAX_SCHRITTE`] Schritte, kanonisch höchstens
//!   [`MAX_PLAN_BYTES`] Byte; unbekannte Felder werden abgelehnt.
//! - Einreichungen (Modell oder Mensch) enthalten nur `format`, `task`, `ziel`, `schritte` und
//!   optional `parallel` (AP 4.I-b: ganze Zahl 1 bis [`MAX_PARALLEL`]); die Felder `version`,
//!   `vorgaenger` und `erledigt` setzt nur der Proxy.
//! - Schritt-Id `[a-z0-9][a-z0-9-]{0,15}`, eindeutig; die Task-Id `<task>.schritt-<id>` höchstens
//!   [`MAX_TASK_ID`] Zeichen.
//! - Abhängigkeiten nur auf frühere Schritte (damit gibt es keinen Zyklus), keine doppelten, keine
//!   auf sich selbst.
//! - Texte: nicht leer, Längengrenzen, keine Steuerzeichen (in mehrzeiligen Feldern nur `\n` und
//!   `\t`; nie `\r`, damit der Hash unter Windows und Unix gleich ist), keine Bidi-, Null-Breite-
//!   oder Zeilentrennzeichen (Täuschung des Menschen bei der Freigabe).
//! - Pfade relativ mit `/`, ohne `..`, `.`, leere Teile, `\`, `:`, Laufwerk, UNC, führendes oder
//!   abschließendes `/`, Teile mit Punkt oder Leerzeichen am Ende (Windows-Aliase).
//! - Rolle aus den Rollen der Profildatei.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::{Map, Value};

use crate::format::{ist_sha256, schritt_task_id, Erledigt, Plan, Schritt};
use crate::{
    FORMAT, MAX_BESCHREIBUNG, MAX_DATEIEN, MAX_FEHLER, MAX_ID, MAX_KRITERIEN, MAX_KRITERIUM,
    MAX_PARALLEL, MAX_PFAD, MAX_PLAN_BYTES, MAX_ROLLE, MAX_SCHRITTE, MAX_TASK_ID, MAX_TITEL,
    MAX_ZIEL,
};

/// Ein Fehler mit Ort (etwa `schritte[1].abhaengig_von[0]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fehler {
    /// Ort im Plan; leer für den ganzen Plan.
    pub ort: String,
    /// Beschreibung (englisch, geht an das Modell).
    pub text: String,
}

impl fmt::Display for Fehler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ort.is_empty() {
            f.write_str(&self.text)
        } else {
            write!(f, "{}: {}", self.ort, self.text)
        }
    }
}

/// Alle Fehler einer Prüfung (mindestens einer).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub struct Fehlerliste {
    /// Gemeldete Fehler, höchstens [`MAX_FEHLER`].
    pub fehler: Vec<Fehler>,
    /// Weitere, nicht gemeldete Fehler.
    pub weitere: usize,
}

impl fmt::Display for Fehlerliste {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, e) in self.fehler.iter().enumerate() {
            if i > 0 {
                f.write_str("\n")?;
            }
            write!(f, "{e}")?;
        }
        if self.weitere > 0 {
            write!(f, "\n({} further errors not shown)", self.weitere)?;
        }
        Ok(())
    }
}

impl Fehlerliste {
    /// `true`, wenn ein gemeldeter Fehler an `ort` liegt und `teil` im Text enthält.
    pub fn hat(&self, ort: &str, teil: &str) -> bool {
        self.fehler
            .iter()
            .any(|e| e.ort == ort && e.text.contains(teil))
    }
}

/// Stand eines Schritts der Vorversion beim Fortschreiben (aus dem Event Store).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Belegung {
    /// Der Schritt-Task ist erfolgreich abgeschlossen: Der Schritt muss unverändert bleiben.
    Erledigt,
    /// Es gibt einen Schritt-Task, der nicht erfolgreich abgeschlossen ist (abgebrochen,
    /// gescheitert, laufend): Seine Id darf nicht wieder verwendet werden.
    Verbraucht,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Herkunft {
    Einreichung,
    Gespeichert,
}

#[derive(Default)]
struct Sammler {
    fehler: Vec<Fehler>,
    weitere: usize,
}

impl Sammler {
    fn melde(&mut self, ort: impl Into<String>, text: impl Into<String>) {
        if self.fehler.len() < MAX_FEHLER {
            self.fehler.push(Fehler {
                ort: ort.into(),
                text: text.into(),
            });
        } else {
            self.weitere += 1;
        }
    }

    fn ergebnis<T>(self, wert: T) -> Result<T, Fehlerliste> {
        if self.fehler.is_empty() && self.weitere == 0 {
            Ok(wert)
        } else {
            Err(Fehlerliste {
                fehler: self.fehler,
                weitere: self.weitere,
            })
        }
    }
}

/// Prüft eine Einreichung (Modell im PLAN-Zug oder Mensch über die Befehlszeile) für den
/// Workflow-Task `task`; `rollen` sind die Rollen der Profildatei. Ergebnis: Version 1 ohne
/// Vorgänger und ohne Vermerke `erledigt` (Folgeversionen über [`fortschreiben`]).
pub fn pruefen(
    eingabe: &Value,
    task: &str,
    rollen: &BTreeSet<String>,
) -> Result<Plan, Fehlerliste> {
    pruefe(eingabe, task, Some(rollen), Herkunft::Einreichung)
}

/// Liest einen gespeicherten Plan (vollständige Form aus [`Plan::to_value`]) des Workflow-Task
/// `task` und prüft ihn wieder vollständig, auch Version, Vorgänger und die Vermerke `erledigt`
/// (Hash des Inhalts). Rollen prüft erst der Ablauf vor jedem Schritt (die Profildatei kann sich
/// seit der Freigabe geändert haben).
pub fn lesen(gespeichert: &Value, task: &str) -> Result<Plan, Fehlerliste> {
    pruefe(gespeichert, task, None, Herkunft::Gespeichert)
}

/// Schreibt eine neue Version fort: `neu` ist eine geprüfte Einreichung ([`pruefen`]), `alt` die
/// zuletzt vorgelegte Version, `vorstand` der Stand der Schritte der alten Version aus dem Event
/// Store. Erledigte Schritte (aus `vorstand` oder schon in `alt` vermerkt) müssen in `neu`
/// unverändert vorkommen und werden vermerkt; Ids verbrauchter Schritte dürfen nicht wieder
/// vorkommen (eine Wiederholung ist ein neuer Schritt mit neuer Id). Ergebnis: Version
/// `alt.version + 1` mit `vorgaenger` = Hash von `alt`.
pub fn fortschreiben(
    neu: Plan,
    alt: &Plan,
    vorstand: &BTreeMap<String, Belegung>,
) -> Result<Plan, Fehlerliste> {
    let mut s = Sammler::default();
    if neu.task != alt.task {
        s.melde(
            "task",
            format!("plan belongs to task {}, not to {}", neu.task, alt.task),
        );
    }
    let mut erledigt: BTreeSet<&str> = alt
        .schritte
        .iter()
        .filter(|x| x.erledigt.is_some())
        .map(|x| x.id.as_str())
        .collect();
    for (id, b) in vorstand {
        match b {
            Belegung::Erledigt => {
                erledigt.insert(id.as_str());
            }
            Belegung::Verbraucht => {
                if erledigt.contains(id.as_str()) {
                    s.melde(
                        "",
                        format!("step {id} is marked completed and used at the same time"),
                    );
                }
                if neu.schritt(id).is_some() {
                    s.melde(
                        "schritte",
                        format!(
                            "step id {id} was used by a task that did not complete; plan the work as a new step with a new id"
                        ),
                    );
                }
            }
        }
    }
    let mut schritte = neu.schritte;
    for id in &erledigt {
        let Some(vorher) = alt.schritt(id) else {
            s.melde(
                "",
                format!("completed step {id} is not part of the previous plan version"),
            );
            continue;
        };
        let soll = vorher.inhalt_sha256();
        match schritte.iter_mut().find(|x| x.id == *id) {
            Some(x) if x.inhalt_sha256() == soll => {
                x.erledigt = Some(Erledigt {
                    task: schritt_task_id(&alt.task, id),
                    inhalt_sha256: soll,
                });
            }
            Some(_) => s.melde(
                "schritte",
                format!(
                    "completed step {id} must stay unchanged; to redo work, add a new step with a new id"
                ),
            ),
            None => s.melde(
                "schritte",
                format!("completed step {id} must stay in the plan unchanged"),
            ),
        }
    }
    let version = match alt.version.checked_add(1) {
        Some(v) => v,
        None => {
            s.melde("version", "plan version overflow");
            alt.version
        }
    };
    s.ergebnis(Plan {
        task: alt.task.clone(),
        version,
        vorgaenger: Some(alt.sha256()),
        ziel: neu.ziel,
        schritte,
        parallel: neu.parallel,
    })
}

fn pruefe(
    v: &Value,
    task: &str,
    rollen: Option<&BTreeSet<String>>,
    herkunft: Herkunft,
) -> Result<Plan, Fehlerliste> {
    let mut s = Sammler::default();
    let groesse = proxy_store::canonical_json(v).len();
    if groesse > MAX_PLAN_BYTES {
        s.melde(
            "",
            format!("plan has {groesse} bytes, at most {MAX_PLAN_BYTES} are allowed"),
        );
        return s.ergebnis(leer(task));
    }
    let Some(o) = v.as_object() else {
        s.melde("", "plan must be a JSON object");
        return s.ergebnis(leer(task));
    };
    let felder: &[&str] = match herkunft {
        Herkunft::Einreichung => &["format", "task", "ziel", "schritte", "parallel"],
        Herkunft::Gespeichert => &[
            "format",
            "task",
            "version",
            "vorgaenger",
            "ziel",
            "schritte",
            "parallel",
        ],
    };
    unbekannte(&mut s, "", o, felder, herkunft);

    if o.get("format").and_then(Value::as_u64) != Some(FORMAT) {
        s.melde("format", format!("must be {FORMAT}"));
    }
    match o.get("task").and_then(Value::as_str) {
        Some(t) if t == task => {}
        Some(t) => s.melde(
            "task",
            format!("plan is for task {t:?}, but this is task {task:?}"),
        ),
        None => s.melde("task", "required string"),
    }
    let ziel = text(&mut s, o, "", "ziel", MAX_ZIEL, false);
    let parallel = parallel_lesen(&mut s, o);

    let (version, vorgaenger) = match herkunft {
        Herkunft::Einreichung => (1, None),
        Herkunft::Gespeichert => version_lesen(&mut s, o),
    };

    let mut schritte = Vec::new();
    match o.get("schritte").and_then(Value::as_array) {
        None => s.melde("schritte", "required array of steps"),
        Some(a) if a.is_empty() => s.melde("schritte", "a plan needs at least one step"),
        Some(a) if a.len() > MAX_SCHRITTE => s.melde(
            "schritte",
            format!("{} steps, at most {MAX_SCHRITTE} are allowed", a.len()),
        ),
        Some(a) => {
            let mut frueher: Vec<String> = Vec::new();
            let alle: BTreeSet<&str> = a
                .iter()
                .filter_map(|x| x.get("id").and_then(Value::as_str))
                .collect();
            for (i, x) in a.iter().enumerate() {
                let ort = format!("schritte[{i}]");
                if let Some(schritt) =
                    schritt(&mut s, x, &ort, task, rollen, herkunft, &frueher, &alle)
                {
                    frueher.push(schritt.id.clone());
                    schritte.push(schritt);
                } else if let Some(id) = x.get("id").and_then(Value::as_str) {
                    // spätere Abhängigkeiten auf diesen Schritt nicht doppelt melden
                    frueher.push(id.to_owned());
                }
            }
        }
    }
    if herkunft == Herkunft::Gespeichert
        && version == 1
        && schritte.iter().any(|x| x.erledigt.is_some())
    {
        s.melde("schritte", "version 1 cannot contain completed steps");
    }
    s.ergebnis(Plan {
        task: task.to_owned(),
        version,
        vorgaenger,
        ziel: ziel.unwrap_or_default(),
        schritte,
        parallel,
    })
}

/// AP 4.I-b: `parallel` fehlt (`None`) oder ist eine ganze Zahl von 1 bis [`MAX_PARALLEL`].
fn parallel_lesen(s: &mut Sammler, o: &Map<String, Value>) -> Option<u32> {
    let x = o.get("parallel")?;
    match x.as_u64().and_then(|k| u32::try_from(k).ok()) {
        Some(k) if (1..=MAX_PARALLEL).contains(&k) => Some(k),
        _ => {
            s.melde(
                "parallel",
                format!("must be a whole number from 1 to {MAX_PARALLEL}"),
            );
            None
        }
    }
}

fn leer(task: &str) -> Plan {
    Plan {
        task: task.to_owned(),
        version: 1,
        vorgaenger: None,
        ziel: String::new(),
        schritte: Vec::new(),
        parallel: None,
    }
}

fn version_lesen(s: &mut Sammler, o: &Map<String, Value>) -> (u32, Option<String>) {
    let version = match o
        .get("version")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
    {
        Some(n) if n >= 1 => n,
        _ => {
            s.melde("version", "must be an integer of at least 1");
            1
        }
    };
    let vorgaenger = match o.get("vorgaenger") {
        Some(Value::Null) => None,
        Some(Value::String(h)) if ist_sha256(h) => Some(h.clone()),
        _ => {
            s.melde("vorgaenger", "must be null or a SHA-256 in lowercase hex");
            None
        }
    };
    match (version, &vorgaenger) {
        (1, Some(_)) => s.melde("vorgaenger", "version 1 has no previous version"),
        (n, None) if n > 1 => s.melde("vorgaenger", "required from version 2 on"),
        _ => {}
    }
    (version, vorgaenger)
}

#[allow(clippy::too_many_arguments)]
fn schritt(
    s: &mut Sammler,
    x: &Value,
    ort: &str,
    task: &str,
    rollen: Option<&BTreeSet<String>>,
    herkunft: Herkunft,
    frueher: &[String],
    alle: &BTreeSet<&str>,
) -> Option<Schritt> {
    let vorher = s.fehler.len() + s.weitere;
    let Some(o) = x.as_object() else {
        s.melde(ort, "step must be a JSON object");
        return None;
    };
    let felder: &[&str] = match herkunft {
        Herkunft::Einreichung => &[
            "id",
            "titel",
            "beschreibung",
            "abhaengig_von",
            "dateien",
            "kriterien",
            "rolle",
        ],
        Herkunft::Gespeichert => &[
            "id",
            "titel",
            "beschreibung",
            "abhaengig_von",
            "dateien",
            "kriterien",
            "rolle",
            "erledigt",
        ],
    };
    unbekannte(s, ort, o, felder, herkunft);

    let id = match o.get("id").and_then(Value::as_str) {
        None => {
            s.melde(format!("{ort}.id"), "required string");
            None
        }
        Some(id) => {
            if !ist_id(id) {
                s.melde(
                    format!("{ort}.id"),
                    format!(
                        "{id:?} is not a valid step id (1 to {MAX_ID} characters a-z, 0-9 and '-', starting with a letter or digit)"
                    ),
                );
            } else if frueher.iter().any(|f| f == id) {
                s.melde(format!("{ort}.id"), format!("duplicate step id {id}"));
            } else if schritt_task_id(task, id).len() > MAX_TASK_ID {
                s.melde(
                    format!("{ort}.id"),
                    format!(
                        "task id {} would exceed {MAX_TASK_ID} characters",
                        schritt_task_id(task, id)
                    ),
                );
            }
            Some(id.to_owned())
        }
    };
    let titel = text(s, o, ort, "titel", MAX_TITEL, false);
    let beschreibung = text(s, o, ort, "beschreibung", MAX_BESCHREIBUNG, true);
    let abhaengig_von = abhaengigkeiten(s, o, ort, id.as_deref(), frueher, alle);
    let dateien = liste(s, o, ort, "dateien", MAX_DATEIEN, |s, o, p| {
        if let Some(grund) = pfad_fehler(p) {
            s.melde(o, format!("{p:?}: {grund}"));
        }
    });
    let kriterien = liste(s, o, ort, "kriterien", MAX_KRITERIEN, |s, o, k| {
        if let Some(grund) = text_fehler(k, MAX_KRITERIUM, false) {
            s.melde(o, grund);
        }
    });
    let rolle = match o.get("rolle").and_then(Value::as_str) {
        None => {
            s.melde(format!("{ort}.rolle"), "required string");
            None
        }
        Some(r) => {
            if let Some(grund) = text_fehler(r, MAX_ROLLE, false) {
                s.melde(format!("{ort}.rolle"), grund);
            } else if let Some(rs) = rollen {
                if !rs.contains(r) {
                    let bekannt: Vec<&str> = rs.iter().map(String::as_str).collect();
                    s.melde(
                        format!("{ort}.rolle"),
                        format!("unknown role {r:?}; known roles: {}", bekannt.join(", ")),
                    );
                }
            }
            Some(r.to_owned())
        }
    };
    let mut ergebnis = Schritt {
        id: id.clone().unwrap_or_default(),
        titel: titel.unwrap_or_default(),
        beschreibung: beschreibung.unwrap_or_default(),
        abhaengig_von,
        dateien,
        kriterien,
        rolle: rolle.unwrap_or_default(),
        erledigt: None,
    };
    if herkunft == Herkunft::Gespeichert {
        ergebnis.erledigt = erledigt_lesen(s, o, ort, task, &ergebnis);
    }
    let fehlerfrei = s.fehler.len() + s.weitere == vorher;
    (fehlerfrei && id.is_some()).then_some(ergebnis)
}

fn erledigt_lesen(
    s: &mut Sammler,
    o: &Map<String, Value>,
    ort: &str,
    task: &str,
    x: &Schritt,
) -> Option<Erledigt> {
    let ort = format!("{ort}.erledigt");
    match o.get("erledigt") {
        None | Some(Value::Null) => None,
        Some(Value::Object(e)) => {
            unbekannte(
                s,
                &ort,
                e,
                &["task", "inhalt_sha256"],
                Herkunft::Gespeichert,
            );
            let t = e.get("task").and_then(Value::as_str).unwrap_or_default();
            if t != schritt_task_id(task, &x.id) {
                s.melde(
                    format!("{ort}.task"),
                    format!("must be {}", schritt_task_id(task, &x.id)),
                );
            }
            let h = e
                .get("inhalt_sha256")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if h != x.inhalt_sha256() {
                s.melde(
                    format!("{ort}.inhalt_sha256"),
                    "does not match the content of the step",
                );
            }
            Some(Erledigt {
                task: t.to_owned(),
                inhalt_sha256: h.to_owned(),
            })
        }
        Some(_) => {
            s.melde(ort, "must be null or an object");
            None
        }
    }
}

fn abhaengigkeiten(
    s: &mut Sammler,
    o: &Map<String, Value>,
    ort: &str,
    id: Option<&str>,
    frueher: &[String],
    alle: &BTreeSet<&str>,
) -> Vec<String> {
    let mut gesehen = BTreeSet::new();
    liste(s, o, ort, "abhaengig_von", MAX_SCHRITTE, |s, o, d| {
        if Some(d) == id {
            s.melde(o, "a step cannot depend on itself");
        } else if !gesehen.insert(d.to_owned()) {
            s.melde(o, format!("duplicate dependency {d}"));
        } else if !frueher.iter().any(|f| f == d) {
            if alle.contains(d) {
                s.melde(
                    o,
                    format!(
                        "depends on {d}, which is not an earlier step (dependencies must point to earlier steps)"
                    ),
                );
            } else {
                s.melde(o, format!("depends on unknown step {d:?}"));
            }
        }
    })
}

/// Optionale Liste von Zeichenketten (fehlt = leer); `einzeln` prüft jeden Eintrag.
fn liste(
    s: &mut Sammler,
    o: &Map<String, Value>,
    ort: &str,
    feld: &str,
    max: usize,
    mut einzeln: impl FnMut(&mut Sammler, String, &str),
) -> Vec<String> {
    let ort = format!("{ort}.{feld}");
    let a = match o.get(feld) {
        None => return Vec::new(),
        Some(Value::Array(a)) => a,
        Some(_) => {
            s.melde(ort, "must be an array of strings");
            return Vec::new();
        }
    };
    if a.len() > max {
        s.melde(
            &ort,
            format!("{} entries, at most {max} are allowed", a.len()),
        );
    }
    let mut aus = Vec::new();
    let mut gesehen = BTreeSet::new();
    for (i, x) in a.iter().enumerate() {
        let o = format!("{ort}[{i}]");
        match x.as_str() {
            Some(t) => {
                if !gesehen.insert(t) && feld != "abhaengig_von" {
                    s.melde(o, format!("duplicate entry {t:?}"));
                    continue;
                }
                einzeln(s, o, t);
                aus.push(t.to_owned());
            }
            None => s.melde(o, "must be a string"),
        }
    }
    aus
}

fn unbekannte(
    s: &mut Sammler,
    ort: &str,
    o: &Map<String, Value>,
    erlaubt: &[&str],
    herkunft: Herkunft,
) {
    for k in o.keys() {
        if erlaubt.contains(&k.as_str()) {
            continue;
        }
        let o = if ort.is_empty() {
            k.clone()
        } else {
            format!("{ort}.{k}")
        };
        if herkunft == Herkunft::Einreichung
            && matches!(k.as_str(), "version" | "vorgaenger" | "erledigt")
        {
            s.melde(o, "is set by the proxy, not by the plan author");
        } else {
            s.melde(
                o,
                format!(
                    "unknown field (a plan cannot carry commands, tools, rights or other settings; allowed: {})",
                    erlaubt.join(", ")
                ),
            );
        }
    }
}

fn text(
    s: &mut Sammler,
    o: &Map<String, Value>,
    ort: &str,
    feld: &str,
    max: usize,
    mehrzeilig: bool,
) -> Option<String> {
    let ort = if ort.is_empty() {
        feld.to_owned()
    } else {
        format!("{ort}.{feld}")
    };
    match o.get(feld).and_then(Value::as_str) {
        None => {
            s.melde(ort, "required string");
            None
        }
        Some(t) => {
            if let Some(grund) = text_fehler(t, max, mehrzeilig) {
                s.melde(ort, grund);
            }
            Some(t.to_owned())
        }
    }
}

/// Zeichen, die einen Menschen bei der Freigabe täuschen können oder die Anzeige verändern:
/// Steuerzeichen, Bidi-Steuerung, Null-Breite, Zeilen- und Absatztrenner. Auch für die Anzeige von
/// Texten, die kein Plan sind (`proxy-goose auftrag`, Schritt 5).
pub fn verboten(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// Prüft einen Text nach den Regeln für Plantexte: nicht leer, höchstens `max` Zeichen, keine
/// Steuerzeichen außer `\n` und `\t` (nur `mehrzeilig`), kein `\r`, keine Bidi-Steuerung,
/// Null-Breite, Zeilen- oder Absatztrenner. `None`, wenn der Text gilt, sonst der Grund (englisch).
/// Auch für Texte, die ein Mensch neben dem Plan angibt (Auftrag, Grund einer Ablehnung, AP 4.I,
/// I-V5).
pub fn text_fehler(t: &str, max: usize, mehrzeilig: bool) -> Option<String> {
    if t.trim().is_empty() {
        return Some("must not be empty".into());
    }
    let n = t.chars().count();
    if n > max {
        return Some(format!("{n} characters, at most {max} are allowed"));
    }
    for c in t.chars() {
        match c {
            '\n' | '\t' if mehrzeilig => {}
            '\n' | '\t' => return Some("line breaks and tabs are not allowed here".into()),
            '\r' => return Some("carriage return is not allowed (use \\n)".into()),
            c if verboten(c) => {
                return Some(format!("character U+{:04X} is not allowed", u32::from(c)))
            }
            _ => {}
        }
    }
    None
}

/// Ob `id` als Schritt-Id gilt: 1 bis [`MAX_ID`] Zeichen `a-z`, `0-9` und `-`, vorn kein `-`.
pub fn ist_id(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty()
        && b.len() <= MAX_ID
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// Lexikalische Pfadprüfung (wie ADR-005, ohne Dateizugriff); `None` = in Ordnung.
pub fn pfad_fehler(p: &str) -> Option<String> {
    if let Some(grund) = text_fehler(p, MAX_PFAD, false) {
        return Some(grund);
    }
    if p.contains('\\') {
        return Some("use '/' as separator".into());
    }
    if p.contains(':') {
        return Some("':' is not allowed (drive letters, alternate data streams)".into());
    }
    if p.starts_with('/') {
        return Some("absolute paths are not allowed".into());
    }
    if p.ends_with('/') {
        return Some("trailing '/' is not allowed".into());
    }
    for teil in p.split('/') {
        match teil {
            "" => return Some("empty path component".into()),
            ".." => return Some("'..' is not allowed".into()),
            "." => return Some("'.' components are not allowed".into()),
            t if t.ends_with('.') || t.ends_with(' ') || t.starts_with(' ') => {
                return Some(format!(
                    "component {t:?} must not start with a space or end with '.' or a space"
                ))
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        for gut in ["s1", "a", "1", "schritt-2", "abcdefghij012345"] {
            assert!(ist_id(gut), "{gut}");
        }
        for schlecht in ["", "-a", "S1", "a_b", "a.b", "abcdefghij0123456", "ä"] {
            assert!(!ist_id(schlecht), "{schlecht}");
        }
    }

    #[test]
    fn pfade() {
        assert_eq!(pfad_fehler("libs/core/src/checked.c"), None);
        for p in [
            "",
            "../x",
            "a/../x",
            "/etc/x",
            "C:/x",
            "C:\\x",
            "\\\\srv\\x",
            "a:b",
            "a//b",
            "a/",
            "./a",
            "a/./b",
            "a./b",
            "a /b",
            " a",
            "a\u{202E}b",
            "a\rb",
            "a\nb",
        ] {
            assert!(pfad_fehler(p).is_some(), "{p:?}");
        }
    }

    #[test]
    fn verbotene_zeichen() {
        for c in [
            '\u{0}', '\u{7}', '\u{1B}', '\u{7F}', '\u{85}', '\u{061C}', '\u{200B}', '\u{200E}',
            '\u{200F}', '\u{2028}', '\u{2029}', '\u{202A}', '\u{202E}', '\u{2060}', '\u{2066}',
            '\u{2069}', '\u{FEFF}',
        ] {
            assert!(verboten(c), "U+{:04X}", u32::from(c));
        }
        for c in ['a', 'ä', '€', ' ', '-', '\u{2010}', '\u{2070}'] {
            assert!(!verboten(c), "U+{:04X}", u32::from(c));
        }
    }
}
