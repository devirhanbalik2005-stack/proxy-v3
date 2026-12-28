//! Hilfen für die Tests von `proxy-goose zug` (AP 4.G, G-V5): Befehlszeile im Prozess, Profildatei
//! und Skript für den Skript-Server (**kein Modell**), Sitzung und Prüfplan über die Befehlszeile.

use std::path::Path;

use proxy_goose_bridge::cli::{run, run_mit, BrokerQuelle};
use proxy_goose_bridge::pruefung::WERKZEUG_VOLL;
use proxy_sandbox::harness::BrokerInfo;
use proxy_sandbox::pruefplan::{BrokerBindung, Pruefplan, Rezept};
use serde_json::{json, Value};

use super::pruefaufbau::{regeln, rezept, s, version_fuer};
use super::skriptserver::{props_json, Chat, Props, Skript, Skriptserver};

pub const MODELL: &str = "/opt/k1/modelle/coder.gguf";
pub const ALIAS: &str = "coder-test";
/// Groß genug, dass Goose im Test nicht verdichtet (das wäre ein weiterer Modellaufruf).
pub const KONTEXT: u64 = 32_768;

pub fn laufzeit() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("Laufzeit")
}

pub fn rufen_mit(args: &[&str], quelle: &dyn BrokerQuelle) -> (i32, String, String) {
    let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_mit(&args, &mut out, &mut err, quelle);
    (
        code,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

pub fn rufen(args: &[&str]) -> (i32, String, String) {
    let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(&args, &mut out, &mut err);
    (
        code,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

pub fn json_von(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("JSON-Ausgabe ({e}): {text}"))
}

pub fn pfad(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Profildatei mit einem Server auf `port` (alle Stufen, Profil `tief`); `mit_regel`: Regel
/// `coder` → S2, sonst wählt der Entscheider (S1).
pub fn profiltext(port: u16, slots: u32, mit_regel: bool) -> String {
    let rollen = if mit_regel {
        "rollen = { coder = \"S2\" }\n"
    } else {
        ""
    };
    format!(
        "format = 1\n[[gpu]]\nnr = 0\nspeicher_mib = 16000\n\
         [[profil]]\nname = \"tief\"\n[[profil.server]]\nname = \"k1\"\n\
         stufen = [\"S1\", \"S2\", \"S3\"]\nengine = \"llama.cpp\"\n\
         url = \"http://127.0.0.1:{port}\"\nmodell_alias = \"{ALIAS}\"\n\
         modell_datei = \"{MODELL}\"\nmodell_sha256 = \"{}\"\nkontext = {KONTEXT}\nslots = {slots}\n\
         vram_mib = [9000]\n\
         [routing]\nstandard_stufe = \"S2\"\nstufen = {{ S1 = \"tief\", S2 = \"tief\", S3 = \"tief\" }}\n\
         {rollen}",
        "cd".repeat(32)
    )
}

/// Profildatei ohne S1 (AP 4.H, D-H8: dann weder Entscheider noch Zusammenfassungen): ein Server
/// auf `port` für S2 und S3, Regel `coder` → S2.
pub fn profiltext_ohne_s1(port: u16) -> String {
    format!(
        "format = 1\n[[gpu]]\nnr = 0\nspeicher_mib = 16000\n\
         [[profil]]\nname = \"tief\"\n[[profil.server]]\nname = \"k1\"\n\
         stufen = [\"S2\", \"S3\"]\nengine = \"llama.cpp\"\n\
         url = \"http://127.0.0.1:{port}\"\nmodell_alias = \"{ALIAS}\"\n\
         modell_datei = \"{MODELL}\"\nmodell_sha256 = \"{}\"\nkontext = {KONTEXT}\nslots = 1\n\
         vram_mib = [9000]\n\
         [routing]\nstandard_stufe = \"S2\"\nstufen = {{ S2 = \"tief\", S3 = \"tief\" }}\n\
         rollen = {{ coder = \"S2\" }}\n",
        "cd".repeat(32)
    )
}

/// Profildatei mit S1 auf einem eigenen Server (`s1_port`, AP 4.H, H-V8) und S2/S3 auf `port`,
/// Regel `coder` → S2.
pub fn profiltext_s1_eigen(port: u16, s1_port: u16) -> String {
    format!(
        "format = 1\n[[gpu]]\nnr = 0\nspeicher_mib = 16000\n\
         [[profil]]\nname = \"tief\"\n[[profil.server]]\nname = \"k1\"\n\
         stufen = [\"S2\", \"S3\"]\nengine = \"llama.cpp\"\n\
         url = \"http://127.0.0.1:{port}\"\nmodell_alias = \"{ALIAS}\"\n\
         modell_datei = \"{MODELL}\"\nmodell_sha256 = \"{sha}\"\nkontext = {KONTEXT}\nslots = 1\n\
         vram_mib = [6000]\n\
         [[profil.server]]\nname = \"s1\"\n\
         stufen = [\"S1\"]\nengine = \"llama.cpp\"\n\
         url = \"http://127.0.0.1:{s1_port}\"\nmodell_alias = \"{ALIAS}-s1\"\n\
         modell_datei = \"{MODELL}\"\nmodell_sha256 = \"{sha}\"\nkontext = {KONTEXT}\nslots = 1\n\
         vram_mib = [6000]\n\
         [routing]\nstandard_stufe = \"S2\"\n\
         stufen = {{ S1 = \"tief\", S2 = \"tief\", S3 = \"tief\" }}\n\
         rollen = {{ coder = \"S2\" }}\n",
        sha = "cd".repeat(32)
    )
}

/// Skript: `/props` wie das Profil (mit `alias`), Chat-Antworten der Reihe nach aus `folge`,
/// danach "Done.".
pub fn skript(alias: &str, folge: Vec<Chat>) -> Skript {
    Skript {
        props: Props::Antwort(200, props_json(alias, MODELL, KONTEXT, 1)),
        chat: Chat {
            text: "Done.".into(),
            ..Chat::default()
        },
        folge: folge.into(),
        schluessel: None,
        je: Vec::new(),
    }
}

/// Antwort mit einem Aufruf von `proxy_verify__build`.
pub fn bauaufruf() -> Chat {
    Chat {
        werkzeug: Some((WERKZEUG_VOLL.to_owned(), json!({}))),
        ..Chat::default()
    }
}

pub fn text(t: &str) -> Chat {
    Chat {
        text: t.to_owned(),
        ..Chat::default()
    }
}

/// Eingabe-Tokens über der Verdichtungsschwelle (0,8 × 32.768 = 26.214), unter 0,99 × 32.768.
pub const UEBER: i64 = 30_000;

/// Zusammenfassung, wie sie das Modell bei einer Verdichtung schreibt (Skript, kein Modell).
pub const ZUSAMMENFASSUNG: &str = "```json\n{\"user_intent\": [\"ZF-AUFTRAG build the library\"], \
     \"files\": [{\"path\": \"src/a.c\", \"summary\": \"ZF-DATEI unchanged\"}], \
     \"current_work\": \"ZF-STAND build passed\"}\n```";

/// Antwort mit einem Aufruf von `write` (Goose `developer`) auf `pfad` mit `inhalt`.
pub fn schreibaufruf(pfad: &Path, inhalt: &str, eingabe: i64) -> Chat {
    Chat {
        werkzeug: Some((
            "write".to_owned(),
            json!({ "path": pfad.to_string_lossy(), "content": inhalt }),
        )),
        eingabe_tokens: eingabe,
        ..Chat::default()
    }
}

/// Regeln wie in den Prüftests, dazu Schreiben im Projekt (nur `RUNNING`).
pub fn regeln_text(proj: &Path) -> String {
    format!(
        "{}\n[[rule]]\nid = \"proj-write\"\neffect = \"allow\"\ncategories = [\"write\"]\n\
         paths = ['{}']\ntask_states = [\"RUNNING\"]\n",
        regeln(proj),
        proj.to_string_lossy()
    )
}

pub fn chat_anfragen(server: &Skriptserver) -> Vec<Value> {
    server
        .empfangen()
        .into_iter()
        .filter(|e| e.pfad == "/v1/chat/completions")
        .map(|e| e.json())
        .collect()
}

/// Argumente vom Typ `object` ohne eigene Felder in den Werkzeugen aller Anfragen, als
/// `werkzeug.pfad`. `llama-server` lässt dafür nur `{}` zu (Praxisprobe vom 27.12.2026).
pub fn leere_objekte(anfragen: &[Value]) -> std::collections::BTreeSet<String> {
    fn suchen(v: &Value, ort: &str, aus: &mut std::collections::BTreeSet<String>) {
        let felder = v["properties"].as_object();
        if v["type"] == "object" && felder.is_none_or(serde_json::Map::is_empty) {
            aus.insert(ort.to_owned());
        }
        for (name, f) in felder.into_iter().flatten() {
            suchen(f, &format!("{ort}.{name}"), aus);
        }
        if v["items"].is_object() {
            suchen(&v["items"], &format!("{ort}[]"), aus);
        }
    }
    let mut aus = std::collections::BTreeSet::new();
    for a in anfragen {
        for w in a["tools"].as_array().into_iter().flatten() {
            let f = &w["function"];
            let name = f["name"].as_str().expect("name");
            // Ein Werkzeug ganz ohne Argumente ist erlaubt
            for (arg, s) in f["parameters"]["properties"]
                .as_object()
                .into_iter()
                .flatten()
            {
                suchen(s, &format!("{name}.{arg}"), &mut aus);
            }
        }
    }
    aus
}

/// Die Texte der für das Modell bestimmten Nachrichten einer Anfrage (ohne Systemprompt).
pub fn texte(anfrage: &Value) -> Vec<String> {
    anfrage["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|m| m["role"] != "system")
        .map(|m| match &m["content"] {
            Value::String(t) => t.clone(),
            Value::Array(teile) => teile
                .iter()
                .filter_map(|t| t["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        })
        .collect()
}

/// Ersetzt Datum und Uhrzeit (`2026-12-25 13:04:05`, `2026-12-25 13:04`).
pub fn ohne_uhrzeit(t: &str) -> String {
    let b = t.as_bytes();
    let form = b"dddd-dd-dd";
    let passt = |i: usize, form: &[u8]| {
        i + form.len() <= b.len()
            && form.iter().enumerate().all(|(k, f)| match f {
                b'd' => b[i + k].is_ascii_digit(),
                c => b[i + k] == *c,
            })
    };
    let mut aus = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let n = [
            &b"dddd-dd-dd dd:dd:dd"[..],
            b"dddd-dd-dd dd:dd",
            b"dddd-dd-ddTdd:dd:dd",
            form,
        ]
        .into_iter()
        .find(|f| passt(i, f))
        .map(<[u8]>::len);
        match n {
            Some(n) => {
                aus.extend_from_slice(b"<Zeit>");
                i += n;
            }
            None => {
                aus.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(aus).expect("utf8")
}

/// Alle Schichten der Bridge (`proxy_context`) in einer Anfrage, in ihrer Reihenfolge. Eine
/// Schicht beginnt mit einer Zeile gleich [`proxy_context::BEGINN`] und endet mit einer Zeile
/// gleich [`proxy_context::ENDE`]; Datenzeilen (`| `) enthalten die Marken höchstens als Text.
pub fn schichten(anfrage: &Value) -> Vec<String> {
    let alle = texte(anfrage).join("\n");
    let mut aus = Vec::new();
    let mut offen: Option<Vec<&str>> = None;
    for zeile in alle.lines() {
        if let Some(z) = offen.as_mut() {
            z.push(zeile);
            if zeile == proxy_context::ENDE {
                aus.push(offen.take().expect("offen").join("\n"));
            }
        } else if zeile == proxy_context::BEGINN {
            offen = Some(vec![zeile]);
        }
    }
    assert!(offen.is_none(), "Ende der Schicht fehlt");
    aus
}

pub fn werkzeugnamen(anfrage: &Value) -> Vec<String> {
    anfrage["tools"]
        .as_array()
        .map(|l| {
            l.iter()
                .filter_map(|t| t["function"]["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// `proxy-goose starten` für `task` in `ordner`; gibt die Goose-Sitzung zurück.
pub fn sitzung_starten(db: &str, task: &str, ordner: &Path) -> String {
    let (code, out, err) = rufen(&[
        "starten",
        "--db",
        db,
        "--task",
        task,
        "--rolle",
        "coder",
        "--arbeitsordner",
        &pfad(ordner),
        "--projekt",
        "clib",
    ]);
    assert_eq!(code, 0, "{err}");
    json_von(&out)["session_id"]
        .as_str()
        .expect("session_id")
        .to_owned()
}

/// Prüfplan (Rezept `lib`: Objekte aus `src/*.c`) für `ordner` und `broker` über `plan vorlegen`
/// und `plan freigeben` (ein Mensch, `--von mensch`). Die Plandatei liegt in `wurzel`.
pub fn plan_freigeben(
    db: &str,
    wurzel: &Path,
    task: &str,
    ordner: &Path,
    broker: &BrokerInfo,
    tabelle_version: u32,
    jetzt_ms: i64,
) {
    plan_freigeben_mit(
        db,
        wurzel,
        task,
        ordner,
        (broker, tabelle_version),
        4,
        jetzt_ms + 3_600_000,
    );
}

/// Wie [`plan_freigeben`], mit `max_laeufe` und `gueltig_bis_ms` (AP 4.I, I-V6).
pub fn plan_freigeben_mit(
    db: &str,
    wurzel: &Path,
    task: &str,
    ordner: &Path,
    broker: (&BrokerInfo, u32),
    max_laeufe: u32,
    gueltig_bis_ms: i64,
) {
    let r = vec![rezept(&["src/*.c", "include/*.h"])];
    plan_freigeben_rezepte(
        db,
        wurzel,
        task,
        ordner,
        broker,
        (max_laeufe, gueltig_bis_ms),
        r,
    );
}

/// Wie [`plan_freigeben_mit`], mit eigenen Rezepten (AP 4.K-a: auch Plan Version 3).
pub fn plan_freigeben_rezepte(
    db: &str,
    wurzel: &Path,
    task: &str,
    ordner: &Path,
    (broker, tabelle_version): (&BrokerInfo, u32),
    (max_laeufe, gueltig_bis_ms): (u32, i64),
    rezepte: Vec<Rezept>,
) {
    let p = Pruefplan {
        version: version_fuer(&rezepte),
        projekt: s("clib"),
        arbeitsordner: pfad(ordner),
        rezepte,
        max_laeufe,
        max_starts: None,
        gueltig_bis_ms,
        broker: BrokerBindung::from(broker),
        tabelle_version,
    };
    let datei = wurzel.join(format!("plan-{task}.json"));
    std::fs::write(&datei, serde_json::to_string(&p).expect("json")).expect("plan");
    let (code, out, err) = rufen(&[
        "plan",
        "vorlegen",
        "--db",
        db,
        "--task",
        task,
        "--plan",
        &pfad(&datei),
    ]);
    assert_eq!(code, 0, "{err}");
    let sha = json_von(&out)["sha256"].as_str().expect("sha").to_owned();
    let (code, _, err) = rufen(&[
        "plan",
        "freigeben",
        "--db",
        db,
        "--task",
        task,
        "--sha256",
        &sha,
        "--von",
        "mensch",
    ]);
    assert_eq!(code, 0, "{err}");
}
