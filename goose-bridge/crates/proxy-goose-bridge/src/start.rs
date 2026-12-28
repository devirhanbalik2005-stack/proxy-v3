//! ADR-041: `proxy_verify__start`: das gebaute Programm des Projekts in der Sandbox starten.
//!
//! In der Praxisprobe (28.12.2026) hielt das Modell zwei Programme für fertig, die es nie laufen sah:
//! Eines rechnete aus `abc C` ohne Fehlermeldung `0.0 C`, eines las die Eingabe dreimal. Mit `start`
//! wählt das Modell Argumente und Eingabetext und sieht Ausgabe und Exit-Code.
//!
//! **Grenzen.** Ein Start ist ein Prüflauf wie jeder andere: gleiche Freigabe, gleiches Kontingent,
//! gleiche Sandbox, gleiche Zeitgrenze. Broker und `proxy_sandbox` bleiben, wie sie sind. Es gibt ihn
//! nur, wenn der freigegebene Prüfplan ihn nennt: ein Rezept mit Testprogrammen, das `app/*.c` liest
//! und die Beigabe [`BEIGABE`] mit genau dem Inhalt [`START_H`] hat ([`rezept`]).
//!
//! **Weg.** Der Broker startet nur das Programm der Kette mit den festen Argumenten des Plans und ohne
//! Eingabe. Darum schreibt der Proxy Argumente und Eingabe in eine erzeugte Quelle ([`DATEI`],
//! [`Start::quelle`]), die der Lauf wie ein einzelnes Testprogramm (MA-03) übersetzt; sie liegt nie im
//! Projekt. Den Aufruf selbst macht `start.h` aus dem Plan. Neue Rechte entstehen nicht: Denselben
//! Text könnte das Modell in eine Testdatei schreiben.
//!
//! **Kein Nachweis.** Der Lauf heißt wie ein Einzeltest `<rezept>:<datei>` und belegt weder das Rezept
//! noch den Task. Ein Exit-Code ungleich 0 kann genau richtig sein; Starts zählen darum nicht für den
//! Stillstand (IK-2, [`fehlerfolge`]). So viele Läufe, wie der Plan Rezepte hat, bleiben für die
//! Prüfung am Ende übrig ([`uebrig`]).

use proxy_sandbox::diagnose;
use proxy_sandbox::protokoll::Sha256Hex;
use proxy_sandbox::prueflauf::{
    self, Fehlerfolge, Freigegeben, Kettenlauf, PruefErgebnis, Prueflauf, Testausgabe,
};
use proxy_sandbox::pruefplan::{muster_passt, Pruefplan, Rezept};
use proxy_tasks::{Principal, TaskManager, TaskState, MAX_CHECK_RUNS};
use serde_json::{json, Map, Value};

use crate::pruefung::{Antwort, MAX_DIAGNOSE_ZEILEN};

/// Name des Werkzeugs in der Erweiterung `proxy_verify`.
pub const WERKZEUG: &str = "start";
/// Name des Werkzeugs, wie Goose es dem Modell zeigt und an die Inspectors gibt.
pub const WERKZEUG_VOLL: &str = "proxy_verify__start";
/// Ein Start: `kind` (Prüf-Task), `argumente`, `eingabe_bytes`, `gebaut`; wenn das Programm lief, `ende`
/// und `exit_code`.
pub const EREIGNIS_START: &str = "goose.programm_start";
/// Beigabe des Prüfplans, die den Start ausführt.
pub const BEIGABE: &str = "start.h";
/// Ihr Inhalt.
pub const START_H: &str = include_str!("../vorlagen/projekt/start.h");
/// Name der erzeugten Quelle in der Kette. Eine Datei dieses Namens im Projekt liest ein Start nicht.
pub const DATEI: &str = "tests/test_proxy_start.c";
/// Muster der Quellen des Programms.
const APP: &str = "app/*.c";
/// Argumente je Start.
pub const MAX_ARGUMENTE: usize = 16;
/// Länge eines Arguments in Bytes.
pub const MAX_ARGUMENT_BYTES: usize = 256;
/// Länge des Eingabetexts in Bytes: passt sicher in den Puffer der Pipe, die `start.h` füllt.
pub const MAX_EINGABE_BYTES: usize = 4_096;

/// Beschreibung des Werkzeugs für das Modell.
pub(crate) const BESCHREIBUNG: &str =
    "Build the program in app/ from the current files and start it \
once inside the proxy sandbox, with your arguments and your input text. You get its output (stdout \
and stderr) and its exit code. Use it to see whether the program really does what the task asks \
for, also with wrong input. There is no network, no terminal and no access to the user's files. A \
start uses one check run and is no evidence: the task still needs a passing build.";

/// Schema der Argumente.
pub(crate) fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "arguments": {
                "type": "array",
                "items": { "type": "string" },
                "maxItems": MAX_ARGUMENTE,
                "description": "The command line arguments, one entry each, without the program name. Leave it out for a start without arguments."
            },
            "input": {
                "type": "string",
                "description": "Text that the program reads from stdin, with a line break after each line. Leave it out if the program reads no input."
            }
        },
        "additionalProperties": false
    })
}

/// Was das Modell starten will.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Start {
    pub argumente: Vec<String>,
    pub eingabe: String,
}

/// Zeichenkette in C, die genau diese Bytes ergibt: alles außer Buchstaben, Ziffern und wenigen
/// Zeichen als dreistellige Oktalzahl (damit weder Trigraphen noch Zeilenenden noch `"` stören).
fn c_text(s: &str) -> String {
    let mut aus = String::from("\"");
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b" _-.,:;+=/()[]".contains(&b) {
            aus.push(char::from(b));
        } else {
            aus.push_str(&format!("\\{b:03o}"));
        }
    }
    aus.push('"');
    aus
}

impl Start {
    /// Liest die Argumente des Aufrufs. `Err`: Grund für das Modell.
    pub fn lesen(argumente: &Map<String, Value>) -> Result<Start, String> {
        let mut s = Start::default();
        for (k, v) in argumente {
            match (k.as_str(), v) {
                ("arguments" | "input", Value::Null) => {}
                ("arguments", Value::Array(l)) => {
                    for a in l {
                        s.argumente.push(match a {
                            Value::String(t) => t.clone(),
                            Value::Number(n) => n.to_string(),
                            _ => return Err("each entry of arguments must be a text".to_owned()),
                        });
                    }
                }
                ("arguments", _) => return Err("arguments must be a list of texts".to_owned()),
                ("input", Value::String(t)) => s.eingabe.clone_from(t),
                ("input", _) => return Err("input must be a text".to_owned()),
                _ => return Err(format!("unexpected argument {k:?}")),
            }
        }
        if s.argumente.len() > MAX_ARGUMENTE {
            return Err(format!("at most {MAX_ARGUMENTE} arguments are possible"));
        }
        if s.argumente.iter().any(|a| a.len() > MAX_ARGUMENT_BYTES) {
            return Err(format!(
                "an argument can have at most {MAX_ARGUMENT_BYTES} bytes"
            ));
        }
        if s.eingabe.len() > MAX_EINGABE_BYTES {
            return Err(format!("input can have at most {MAX_EINGABE_BYTES} bytes"));
        }
        if s.argumente
            .iter()
            .chain([&s.eingabe])
            .any(|t| t.contains('\0'))
        {
            return Err("arguments and input cannot contain a zero byte".to_owned());
        }
        Ok(s)
    }

    /// Die erzeugte Quelle: der Code aus `app` (Namen in der Kette), dann Argumente und Eingabe als
    /// Daten, dann [`BEIGABE`]. `programm` wird zu `argv[0]`.
    pub fn quelle(&self, programm: &str, app: &[&str]) -> String {
        let mut t =
            String::from("/* Written by the proxy for one start of the program in app/. */\n");
        for a in app {
            t.push_str(&format!("#include \"../{a}\"\n"));
        }
        let argv: Vec<&str> = std::iter::once(programm)
            .chain(self.argumente.iter().map(String::as_str))
            .collect();
        for (i, a) in argv.iter().enumerate() {
            t.push_str(&format!("static char proxy_start_{i}[] = {};\n", c_text(a)));
        }
        let namen: String = (0..argv.len())
            .map(|i| format!("proxy_start_{i}, "))
            .collect();
        t.push_str(&format!(
            "static char *proxy_start_argv[] = {{{namen}0}};\n#define PROXY_START_ARGC {}\n",
            argv.len()
        ));
        // Als Zahlen: ein Text dieser Länge wäre in ISO C zu lang
        t.push_str("static const unsigned char proxy_start_eingabe[] = {\n");
        for z in self.eingabe.as_bytes().chunks(20) {
            let zahlen: Vec<String> = z.iter().map(u8::to_string).collect();
            t.push_str(&format!("    {},\n", zahlen.join(", ")));
        }
        t.push_str(&format!(
            "    0}};\n#define PROXY_START_BYTES {}\n#include \"../{BEIGABE}\"\n",
            self.eingabe.len()
        ));
        t
    }

    /// Worum es geht, für die Antwort an das Modell.
    fn wie(&self) -> String {
        let argumente = if self.argumente.is_empty() {
            "without arguments".to_owned()
        } else {
            format!("with the arguments {}", json!(self.argumente))
        };
        match self.eingabe.len() {
            0 => argumente,
            n => format!("{argumente} and {n} bytes of input"),
        }
    }
}

/// Das Rezept, mit dem dieser Prüfplan einen Start erlaubt; `None`: Er nennt keinen.
pub fn rezept(plan: &Pruefplan) -> Option<&Rezept> {
    plan.rezepte.iter().find(|r| {
        r.test.is_some()
            && r.testprogramme
                .as_ref()
                .is_some_and(|t| t.muster.iter().any(|m| muster_passt(m, DATEI)))
            && r.dateien.iter().any(|m| m == APP)
            && r.beigaben
                .iter()
                .any(|b| b.name == BEIGABE && b.inhalt == START_H)
    })
}

/// Ob `start` in der Sitzung des Task `task` etwas bewirken kann (wie
/// [`crate::pruefung::build_moeglich`]).
pub(crate) fn moeglich(tm: &TaskManager, task: &str) -> Result<(), String> {
    let plan = crate::pruefung::plan_zu(tm, task)?;
    rezept(&plan).map(|_| ()).ok_or_else(ohne_start)
}

/// Grund, wenn der Prüfplan keinen Start nennt.
pub(crate) fn ohne_start() -> String {
    "the approved check plan does not allow a program start".to_owned()
}

/// Quellen des Programms unter `dateien` (Namen in der Kette, sortiert).
pub(crate) fn quellen_der_app(dateien: &[(String, Vec<u8>)]) -> Vec<&str> {
    let mut v: Vec<&str> = dateien
        .iter()
        .map(|(n, _)| n.as_str())
        .filter(|n| muster_passt(APP, n))
        .collect();
    v.sort_unstable();
    v
}

/// War dieser Prüflauf ein Start?
pub(crate) fn ist_start(l: &Kettenlauf) -> bool {
    l.rezept.split_once(':').is_some_and(|(_, d)| d == DATEI)
}

/// Wie viele Läufe die Freigabe `frei` noch hat, für den Plan und für den Schritt (AP 4.K-d, V5).
pub(crate) fn uebrig(tm: &TaskManager, frei: &Freigegeben) -> Result<u32, String> {
    let gezogen = tm
        .store()
        .events()
        .map_err(|e| e.to_string())?
        .iter()
        .filter(|e| e.kind == "approval.drawn")
        .filter_map(|e| e.payload_value().ok())
        .filter(|p| p["approval_id"].as_i64() == Some(frei.approval_id))
        .count();
    let plan = frei
        .plan
        .max_laeufe
        .saturating_sub(u32::try_from(gezogen).unwrap_or(u32::MAX));
    let schritt = match &frei.schritt {
        Some(s) => MAX_CHECK_RUNS.saturating_sub(
            tm.step_check_runs(frei.approval_id, s)
                .map_err(|e| e.to_string())?,
        ),
        None => u32::MAX,
    };
    Ok(plan.min(schritt))
}

/// Grund, wenn nur noch die Läufe übrig sind, die die Prüfung am Ende braucht.
pub(crate) fn zu_wenige(tm: &TaskManager, frei: &Freigegeben) -> Result<Option<String>, String> {
    let noetig = u32::try_from(frei.plan.rezepte.len()).unwrap_or(u32::MAX);
    let rest = uebrig(tm, frei)?;
    Ok((rest <= noetig).then(|| {
        format!(
            "only {rest} check runs are left, and the final check needs them. Check the code by \
             reading it, then call proxy_verify__build"
        )
    }))
}

/// Der letzte Start mit genau diesen Dateien, Argumenten und dieser Eingabe (alles steckt in `stand`),
/// bei dem das Programm von selbst endete: Es noch einmal zu starten, zeigte dasselbe.
pub(crate) fn frueherer(
    tm: &TaskManager,
    haupt: &str,
    plan: &Sha256Hex,
    stand: &Sha256Hex,
) -> Result<Option<(Kettenlauf, Testausgabe)>, String> {
    Ok(prueflauf::kettenlaeufe(tm, haupt)?
        .into_iter()
        .rev()
        .find(|l| ist_start(l) && l.plan_sha256 == plan.as_str() && l.dateistand == stand.as_str())
        .and_then(|l| prueflauf::letzter_testlauf(tm, &l.task.id).map(|t| (l, t)))
        .filter(|(_, t)| bleibt_gleich(t)))
}

/// Endete das Programm von selbst? Ein angehaltenes kann beim nächsten Mal weiter kommen.
fn bleibt_gleich(t: &Testausgabe) -> bool {
    t.ende == "normal"
}

/// Wie [`prueflauf::fehlerfolge`], aber ohne Programmstarts: Sie verlängern die Folge nicht und beenden
/// sie nicht. Ein Programm darf bei falscher Eingabe jedes Mal mit demselben Fehler enden.
pub(crate) fn fehlerfolge(
    tm: &TaskManager,
    haupt: &str,
    plan: &Sha256Hex,
) -> Result<Option<Fehlerfolge>, String> {
    let mut folge: Option<Fehlerfolge> = None;
    for l in prueflauf::kettenlaeufe(tm, haupt)?.into_iter().rev() {
        if ist_start(&l) || (l.einzeln() && l.task.state == TaskState::Completed) {
            continue;
        }
        let gescheitert = l.task.state == TaskState::Failed && l.plan_sha256 == plan.as_str();
        let Some(fp) = gescheitert
            .then(|| prueflauf::fehler_fingerabdruck(tm, &l.task.id))
            .flatten()
        else {
            break;
        };
        match &mut folge {
            None => {
                folge = Some(Fehlerfolge {
                    fingerabdruck: fp,
                    kinder: vec![l.task.id],
                });
            }
            Some(f) if f.fingerabdruck == fp => f.kinder.insert(0, l.task.id),
            Some(_) => break,
        }
    }
    Ok(folge)
}

/// Antwort, wenn das Programm nicht gestartet wurde und kein Lauf verbraucht ist.
pub(crate) fn nicht(grund: &str) -> Antwort {
    Antwort {
        text: format!("Program not started: {grund}. No check run was used."),
        fehler: true,
    }
}

/// Windows meldet Abstürze als NTSTATUS, etwa 0xC0000005. `return -1` kommt dort als 0xFFFFFFFF an und
/// ist keiner.
pub(crate) fn abgestuerzt(exit_code: u32) -> bool {
    (0xC000_0000..=0xCFFF_FFFF).contains(&exit_code)
}

/// Ausgabe und Exit-Code eines Starts.
fn gelaufen(t: &Testausgabe, wandzeit_s: u32) -> String {
    let ende = match t.ende.as_str() {
        "normal" if abgestuerzt(t.exit_code) => format!(
            "The program crashed, exit code {:#010X}",
            t.exit_code
        ),
        "normal" => format!("Exit code {}", t.exit_code.cast_signed()),
        "wandzeit" | "cpuzeit" => format!(
            "The program did not end and was stopped (time limit {wandzeit_s} seconds). Look for an \
             endless loop"
        ),
        "platte" => "The program was stopped because it wrote too much data".to_owned(),
        anders => format!("The program was stopped ({anders})"),
    };
    format!(
        "{ende}.\n{}",
        diagnose::test_bericht(&t.ausgabe, MAX_DIAGNOSE_ZEILEN)
    )
}

const WEITER: &str = "Compare this with what the task asks for. A start is no evidence: when \
everything is right, call proxy_verify__build before you finish.";

/// Antwort zu einem Start, den es mit denselben Dateien schon gab.
pub(crate) fn wiederholt(s: &Start, l: &Kettenlauf, t: &Testausgabe, wandzeit_s: u32) -> Antwort {
    Antwort {
        text: format!(
            "The program already ran {} and exactly these files in check run {} of {}. It was not \
             started again and no check run was used.\n{}\n{WEITER}",
            s.wie(),
            l.k,
            l.max_laeufe,
            gelaufen(t, wandzeit_s)
        ),
        fehler: false,
    }
}

/// Hält den Start fest und gibt die Antwort. `app`: Zahl der Quellen des Programms.
pub(crate) fn auswerten(
    tm: &mut TaskManager,
    task: &str,
    s: &Start,
    l: &Prueflauf,
    app: usize,
    wandzeit_s: u32,
    goose: &Value,
) -> Antwort {
    let z = &l.ziehung;
    let lauf = prueflauf::letzter_testlauf(tm, &z.kind);
    let mut ereignis = json!({ "kind": z.kind, "argumente": s.argumente,
                               "eingabe_bytes": s.eingabe.len(), "gebaut": lauf.is_some(),
                               "goose": goose });
    if let Some(t) = &lauf {
        ereignis["ende"] = json!(t.ende);
        ereignis["exit_code"] = json!(t.exit_code);
    }
    let verbrauch = format!("check run {} of {}, {} left", z.k, z.max_laeufe, z.rest);
    let mut text = match (&lauf, &l.ergebnis) {
        (Some(t), _) => format!(
            "The program ran {} ({verbrauch}).\n{}\n{WEITER}",
            s.wie(),
            gelaufen(t, wandzeit_s)
        ),
        (None, PruefErgebnis::Gescheitert { grund, ausgabe, .. }) => format!(
            "The program was not started, because the current files do not build ({verbrauch}).\n\
             {}\nFix the errors first.{}",
            if ausgabe.trim().is_empty() {
                format!("No compiler output; reason: {grund}")
            } else {
                diagnose::bericht(ausgabe, MAX_DIAGNOSE_ZEILEN)
            },
            if app > 1 {
                " For a start, the .c files in app/ are compiled together as one file, so no name \
                 may be defined in two of them."
            } else {
                ""
            }
        ),
        (None, PruefErgebnis::Bestanden { .. }) => {
            format!("The program was built, but its output is missing ({verbrauch}).")
        }
    };
    if let Err(e) = tm.record_goose(task, EREIGNIS_START, ereignis, &Principal::System) {
        text.push_str(&format!("\n(start not recorded: {e})"));
    }
    Antwort {
        text,
        fehler: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lesen(v: Value) -> Result<Start, String> {
        let Value::Object(m) = v else {
            unreachable!("Objekt")
        };
        Start::lesen(&m)
    }

    #[test]
    fn liest_argumente_und_eingabe() {
        assert_eq!(lesen(json!({})), Ok(Start::default()));
        assert_eq!(
            lesen(json!({ "arguments": null, "input": null })),
            Ok(Start::default())
        );
        let s = lesen(json!({ "arguments": ["25,5", 7, ""], "input": "a\nb\n" })).expect("gueltig");
        assert_eq!(s.argumente, ["25,5", "7", ""]);
        assert_eq!(s.eingabe, "a\nb\n");
        assert_eq!(
            s.wie(),
            "with the arguments [\"25,5\",\"7\",\"\"] and 4 bytes of input"
        );
        for (v, teil) in [
            (json!({ "arguments": "25 C" }), "a list of texts"),
            (json!({ "arguments": [["a"]] }), "each entry of arguments"),
            (json!({ "input": 1 }), "input must be a text"),
            (json!({ "stdin": "x" }), "unexpected argument \"stdin\""),
            (json!({ "arguments": vec!["x"; 17] }), "at most 16"),
            (json!({ "arguments": ["x".repeat(257)] }), "at most 256"),
            (json!({ "input": "x".repeat(4_097) }), "at most 4096"),
            (json!({ "arguments": ["a\0b"] }), "zero byte"),
        ] {
            let g = lesen(v).expect_err(teil);
            assert!(g.contains(teil), "{g}");
        }
        lesen(json!({ "arguments": vec!["x".repeat(256); 16], "input": "x".repeat(4_096) }))
            .expect("genau an der Grenze");
    }

    /// Jedes Ende steht so da, dass das Modell es versteht.
    #[test]
    fn nennt_das_ende() {
        for (ende, exit_code, satz) in [
            ("normal", 0, "Exit code 0."),
            ("normal", 1_000, "Exit code 1000."),
            ("normal", 0xFFFF_FFFF, "Exit code -1."),
            (
                "normal",
                0xC000_0005,
                "The program crashed, exit code 0xC0000005.",
            ),
            (
                "wandzeit",
                1,
                "The program did not end and was stopped (time limit 60 seconds). Look for an \
                 endless loop.",
            ),
            (
                "platte",
                1,
                "The program was stopped because it wrote too much data.",
            ),
            ("abbruch", 1, "The program was stopped (abbruch)."),
        ] {
            let t = Testausgabe {
                test_task: "t".into(),
                ende: ende.into(),
                exit_code,
                ausgabe: "x\n".into(),
            };
            let text = gelaufen(&t, 60);
            assert!(text.starts_with(&format!("{satz}\n")), "{text}");
            assert_eq!(bleibt_gleich(&t), ende == "normal", "{ende}");
        }
    }

    /// Was das Modell schreibt, bleibt Text: kein Anführungszeichen, kein Zeilenende, kein Trigraph.
    #[test]
    fn text_wird_nie_zu_code() {
        assert_eq!(c_text("25,5 C"), "\"25,5 C\"");
        assert_eq!(c_text("\"; x"), "\"\\042; x\"");
        assert_eq!(c_text("??/\n1\\%"), "\"\\077\\077/\\0121\\134\\045\"");
        assert_eq!(c_text("°"), "\"\\302\\260\"");
        let s = Start {
            argumente: vec!["\"};\n#include \"x\"\n".into()],
            eingabe: "*/ \" x".into(),
        };
        let q = s.quelle("rechner", &["app/a.c", "app/main.c"]);
        let includes: Vec<&str> = q.lines().filter(|z| z.starts_with('#')).collect();
        assert_eq!(
            includes,
            [
                "#include \"../app/a.c\"",
                "#include \"../app/main.c\"",
                "#define PROXY_START_ARGC 2",
                "#define PROXY_START_BYTES 6",
                "#include \"../start.h\"",
            ]
        );
        assert!(q.contains("    42, 47, 32, 34, 32, 120,\n    0};"), "{q}");
    }
}
