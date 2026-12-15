//! Hilfen für die Tests der Schicht der Context Engine (AP 4.H, H-V7, H-V8): ganze Züge mit
//! Skript-Server (**kein Modell**), Registry aus den Testdaten, Schichten in den Anfragen.

use std::path::Path;

use proxy_context::Art;
use proxy_goose_bridge::kontext::EREIGNIS_KONTEXT;
use serde_json::Value;

use super::skriptserver::{Chat, Skriptserver};
use super::zugaufbau::Zugaufbau;
use super::zughilfe::{
    chat_anfragen, json_von, laufzeit, pfad, rufen_mit, schichten, skript, texte, ALIAS,
};

/// Registry aus den Testdaten von `proxy-knowledge`, kopiert in den Ordner des Aufbaus.
pub fn registry(a: &Zugaufbau) -> String {
    let quelle = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../crates/proxy-knowledge/tests/daten/sort_v3.json");
    let ziel = a.wurzel.join("sort_v3.json");
    std::fs::copy(quelle, &ziel).expect("registry kopieren");
    pfad(&ziel)
}

/// Ein Zug mit `folge` (Skript), mit Registry und (bei `broker`) mit dem Testbroker. Gibt die
/// Ausgabe und die Anfragen dieses Zuges an das Modell zurück.
pub fn zug(
    a: &Zugaufbau,
    server: &Skriptserver,
    folge: Vec<Chat>,
    registry: Option<&str>,
    broker: bool,
) -> (Value, Vec<Value>) {
    let vorher = chat_anfragen(server).len();
    server.aendern(|sk| sk.folge = folge.into());
    let ordner = pfad(&a.proj);
    let exe = pfad(&a.wurzel.join("broker.exe"));
    let konfig = pfad(&a.wurzel.join("broker.conf"));
    let mut args = a.zug_args("t1", &a.session, &ordner);
    if let Some(r) = registry {
        args.extend(["--registry", r]);
    }
    if broker {
        args.extend(["--broker", exe.as_str(), "--broker-konfig", konfig.as_str()]);
    }
    let (code, out, err) = rufen_mit(&args, &a.quelle);
    assert_eq!(code, 0, "{err}\n{out}");
    (json_von(&out), chat_anfragen(server).split_off(vorher))
}

pub fn aufbau() -> (tokio::runtime::Runtime, Skriptserver, Zugaufbau) {
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    a.schreiben_erlauben();
    (rt, server, a)
}

/// Steht `s` am Ende der Anfrage? Danach folgt höchstens der Zugkontext von Goose
/// (`<turn-context>`, je Zug einmal vor der ersten Inferenz angehängt, nicht von der Bridge).
pub fn am_ende(anfrage: &Value, s: &str) -> bool {
    let t = texte(anfrage).last().cloned().unwrap_or_default();
    let Some(ab) = t.rfind(s) else {
        return false;
    };
    let rest = t[ab + s.len()..].trim();
    rest.is_empty() || (rest.starts_with("<turn-context>") && rest.ends_with("</turn-context>"))
}

/// Die einzige Schicht einer Anfrage; sie steht am Ende.
pub fn einzige_schicht(anfrage: &Value) -> String {
    let s = schichten(anfrage);
    assert_eq!(s.len(), 1, "genau eine Schicht: {s:?}");
    let s = s.into_iter().next().expect("Schicht");
    assert!(
        am_ende(anfrage, &s),
        "Schicht am Ende: {:#?}",
        texte(anfrage)
    );
    s
}

/// Die letzte Schicht einer Anfrage; sie steht am Ende. Frühere Schichten (aus früheren Zügen,
/// D-H3) bleiben im Verlauf davor.
pub fn letzte_schicht(anfrage: &Value) -> String {
    let s = schichten(anfrage).pop().expect("Schicht");
    assert!(
        am_ende(anfrage, &s),
        "Schicht am Ende: {:#?}",
        texte(anfrage)
    );
    s
}

/// Der Teil `art` einer Schicht (Kopfzeile bis vor die nächste), leer, wenn er fehlt.
pub fn teil(s: &str, art: Art) -> String {
    let kopf = format!("--- layer {} ", art.name());
    let Some(ab) = s.find(&kopf) else {
        return String::new();
    };
    let rest = &s[ab + kopf.len()..];
    let bis = rest.find("\n--- layer ").map_or(rest.len(), |i| i + 1);
    format!("{kopf}{}", &rest[..bis])
}

pub fn kontext_ereignisse(a: &Zugaufbau, anlass: &str) -> Vec<Value> {
    a.ereignisse(EREIGNIS_KONTEXT)
        .into_iter()
        .filter(|k| k["anlass"] == anlass)
        .collect()
}

pub fn arten(k: &Value) -> Vec<String> {
    k["schichten"]
        .as_array()
        .expect("schichten")
        .iter()
        .filter_map(|x| x["art"].as_str().map(str::to_owned))
        .collect()
}
