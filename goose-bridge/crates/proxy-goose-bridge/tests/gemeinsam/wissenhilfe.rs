//! AP 4.J-b: Hilfen der Memory-Tests (Befehle `wissen`, Regel für `proxy_knowledge__memory`, Einträge
//! direkt im Event Store).

use proxy_goose_bridge::artefakte;
use proxy_goose_bridge::gedaechtnis::{EREIGNIS, SYSTEM_TASK};
use proxy_goose_bridge::lesewerkzeuge::MEMORY_VOLL;
use proxy_knowledge::gedaechtnis::{sha256_hex, Eintrag};
use proxy_tasks::Principal;
use serde_json::{json, Value};

use super::skriptserver::Chat;
use super::zugaufbau::Zugaufbau;
use super::zughilfe::{json_von, pfad, rufen};

/// Ereignisse `goose.wissen` am System-Task.
pub fn eintraege(a: &Zugaufbau) -> Vec<Value> {
    a.ereignisse(EREIGNIS)
}

/// `wissen <befehl> --db … rest`.
pub fn wissen(a: &Zugaufbau, befehl: &str, rest: &[&str]) -> (i32, String, String) {
    let mut v = vec!["wissen", befehl, "--db", a.db.as_str()];
    v.extend_from_slice(rest);
    rufen(&v)
}

pub fn wissen_ok(a: &Zugaufbau, befehl: &str, rest: &[&str]) -> Value {
    let (code, out, err) = wissen(a, befehl, rest);
    assert_eq!(code, 0, "{befehl} {rest:?}: {err}\n{out}");
    json_von(&out)
}

/// Eintrag `id` mit Text und Lage, wie ein Mensch ihn sieht.
pub fn zeigen(a: &Zugaufbau, id: &str) -> Value {
    wissen_ok(
        a,
        "zeigen",
        &["--arbeitsordner", &pfad(&a.proj), "--id", id],
    )
}

/// `wissen anlegen` mit Titel, Text und weiteren Angaben (`--dateien …` oder `--ohne-dateien`).
pub fn anlegen(a: &Zugaufbau, titel: &str, inhalt: &str, rest: &[&str]) -> (i32, String, String) {
    let datei = a.wurzel.join("notiz.txt");
    std::fs::write(&datei, inhalt).expect("notiz");
    let (ordner, datei) = (pfad(&a.proj), pfad(&datei));
    let mut v = vec![
        "--arbeitsordner",
        &ordner,
        "--titel",
        titel,
        "--datei",
        &datei,
    ];
    v.extend_from_slice(rest);
    wissen(a, "anlegen", &v)
}

pub fn anlegen_ok(a: &Zugaufbau, titel: &str, inhalt: &str, dateien: &str) -> Value {
    let (code, out, err) = anlegen(a, titel, inhalt, &["--von", "alice", "--dateien", dateien]);
    assert_eq!(code, 0, "{err}\n{out}");
    json_von(&out)
}

/// Regel, die dem Modell `proxy_knowledge__memory` erlaubt.
pub fn memory_erlauben(a: &Zugaufbau) {
    let mut r = std::fs::read_to_string(&a.regeln).expect("regeln");
    r.push_str(&format!(
        "\n[[rule]]\nid = \"memory\"\neffect = \"allow\"\ncategories = [\"mcp\"]\n\
         tools = [\"{MEMORY_VOLL}\"]\n"
    ));
    std::fs::write(&a.regeln, r).expect("regeln");
}

/// Eintrag mit Dateien oder, wenn leer, ausdrücklich ohne; gibt die Id zurück.
pub fn regel_eintragen(a: &Zugaufbau, titel: &str, inhalt: &str, dateien: &str) -> String {
    let rest: &[&str] = if dateien.is_empty() {
        &["--von", "alice", "--ohne-dateien"]
    } else {
        &["--von", "alice", "--dateien", dateien]
    };
    let (code, out, err) = anlegen(a, titel, inhalt, rest);
    assert_eq!(code, 0, "{err}\n{out}");
    json_von(&out)["id"].as_str().expect("id").to_owned()
}

/// Schreibt einen Eintrag am Befehl vorbei in den Event Store: `muster` mit anderem Titel und Text
/// (Artefakt mit dem passenden Hash); `freigabe` wie angegeben.
pub fn direkt_eintragen(
    a: &Zugaufbau,
    nr: u32,
    muster: &Value,
    titel: &str,
    inhalt: &str,
    freigabe: &Value,
) {
    let mut x = muster.clone();
    x["titel"] = json!(titel);
    x["text_sha256"] = json!(sha256_hex(inhalt.as_bytes()));
    x["text_zeichen"] = json!(inhalt.chars().count());
    let e = Eintrag::lesen(&x).expect("form");
    a.tm(|tm| {
        artefakte::ablegen(
            &a.wurzel,
            tm,
            SYSTEM_TASK,
            inhalt,
            &json!({ "werkzeug": "test" }),
            artefakte::MAX_JE_TASK_BYTES,
        )
        .expect("artefakt");
        tm.record_goose(
            SYSTEM_TASK,
            EREIGNIS,
            json!({ "art": "eintrag", "nr": nr, "sha256": e.sha256(), "eintrag": x,
                    "freigabe": freigabe }),
            &Principal::System,
        )
        .expect("ereignis");
    });
}

/// Aufruf von `proxy_knowledge__memory` durch das Modell.
pub fn memory_aufruf(id: &str) -> Chat {
    werkzeugaufruf(MEMORY_VOLL, json!({ "id": id }))
}

pub fn werkzeugaufruf(name: &str, argumente: Value) -> Chat {
    Chat {
        werkzeug: Some((name.to_owned(), argumente)),
        ..Chat::default()
    }
}

/// Werkzeugantworten in einer Anfrage, in ihrer Reihenfolge.
pub fn antworten(anfrage: &Value) -> Vec<String> {
    anfrage["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| match &m["content"] {
            Value::String(t) => t.clone(),
            v => v.to_string(),
        })
        .collect()
}

/// Inhaltszeilen der Schicht `wissen` in einer Schicht der Bridge (ohne Kennzeichen); leer, wenn es
/// sie nicht gibt.
pub fn wissenszeilen(schicht: &str) -> Vec<String> {
    schicht
        .lines()
        .skip_while(|z| !z.starts_with("--- layer wissen "))
        .skip(1)
        .map_while(|z| z.strip_prefix("| ").map(str::to_owned))
        .collect()
}
