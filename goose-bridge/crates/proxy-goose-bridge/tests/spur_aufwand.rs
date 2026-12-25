//! AP 4.L: Eigenverbrauch der Spur. Derselbe Auftrag (40 Dateien nacheinander lesen, dann antworten,
//! 41 Modellaufrufe) läuft abwechselnd ohne Spur, mit Spur und mit Spur samt Inhalten, jedes Mal als
//! eigener Prozess mit neuem Event Store. Ausgegeben wird je Lauf eine Zeile JSON.
//!
//! Der Skript-Server antwortet sofort (**kein Modell**). Der Anteil der Spur ist deshalb viel größer
//! als in einem echten Lauf, in dem ein Modellaufruf Sekunden dauert; übertragbar sind die Kosten je
//! Modellaufruf, nicht die Prozente.
//!
//! Umgebung: `PSB_AUFWAND_PROGRAMM` (Standard: `proxy-goose` aus diesem Paket),
//! `PSB_AUFWAND_LAEUFE` (je Art, Standard 3), `PSB_AUFWAND_DAVOR` (Programm, das den Befehl startet
//! und selbst CPU und RAM misst) und `PSB_AUFWAND_RESSOURCEN` (`proxy-ressourcen`; dann zwei weitere
//! Arten mit laufendem Messprogramm). Geprüft wird nur, was nicht von der Uhr abhängt.

mod gemeinsam;

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Instant;

use gemeinsam::abbruchhilfe::PROGRAMM;
use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zugaufbau::{nacheinander, Zugaufbau};
use gemeinsam::zughilfe::{chat_anfragen, json_von, laufzeit, pfad, rufen, skript, text, ALIAS};
use proxy_diagnostics::lesen;
use proxy_goose_bridge::lesewerkzeuge::LESEN_VOLL;
use serde_json::{json, Value};
use tokio::runtime::Runtime;

const DATEIEN: usize = 40;

fn ok(args: &[&str]) -> Value {
    let (code, out, err) = rufen(args);
    assert_eq!(code, 0, "{args:?}: {err}\n{out}");
    json_von(&out)
}

fn bytes(ordner: &Path) -> u64 {
    let Ok(eintraege) = std::fs::read_dir(ordner) else {
        return 0;
    };
    eintraege
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => bytes(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// Startet das Messprogramm mit seinem Standardabstand; es endet, wenn seine Eingabe schließt.
fn messprogramm(aus: &Path) -> Child {
    let programm = std::env::var("PSB_AUFWAND_RESSOURCEN").expect("PSB_AUFWAND_RESSOURCEN");
    let kind = Command::new(programm)
        .args(["--aus", &pfad(aus), "--ende-mit-eingabe"])
        .args(["--prozess", "proxy-goose"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("proxy-ressourcen");
    // erst messen, wenn die erste Zeile steht
    let frist = Instant::now();
    while bytes_von(aus) == 0 {
        assert!(frist.elapsed().as_secs() < 5, "Messprogramm schreibt nicht");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    kind
}

fn bytes_von(datei: &Path) -> u64 {
    std::fs::metadata(datei).map_or(0, |m| m.len())
}

/// Ein Lauf; `extra`: die Optionen der Spur, `ressourcen`: Messprogramm läuft daneben.
fn lauf(rt: &Runtime, art: &str, extra: &[&str], ressourcen: bool) -> Value {
    // je Lauf ein neuer Server: Er merkt sich alle Anfragen und würde sonst immer langsamer
    let server = &rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    for i in 0..DATEIEN {
        let inhalt: String = (0..60)
            .map(|z| format!("int f{i}_{z}(int x) {{ return x + {z}; }}\n"))
            .collect();
        std::fs::write(a.proj.join(format!("m{i}.c")), inhalt).expect("datei");
    }
    let auftrag = a.wurzel.join("auftrag.txt");
    std::fs::write(&auftrag, "Read every file m0.c to m39.c, then answer.").expect("auftrag");
    let e = ok(&[
        "aufgabe",
        "anlegen",
        "--db",
        &a.db,
        "--task",
        "t",
        "--titel",
        "Read",
        "--auftrag-datei",
        &pfad(&auftrag),
        "--von",
        "alice",
    ]);
    let sha = e["auftrag"]["sha256"].as_str().expect("sha").to_owned();
    ok(&[
        "aufgabe",
        "freigeben",
        "--db",
        &a.db,
        "--task",
        "t",
        "--sha256",
        &sha,
        "--ohne-pruefplan",
        "--von",
        "alice",
    ]);
    let sitzung = a.starten("t", &a.proj);
    let mut folge: Vec<Chat> = (0..DATEIEN)
        .map(|i| Chat {
            werkzeug: Some((LESEN_VOLL.to_owned(), json!({ "path": format!("m{i}.c") }))),
            ..Chat::default()
        })
        .collect();
    folge.push(text("Done."));
    server.aendern(|sk| sk.folge = folge.into());

    let ordner = pfad(&a.proj);
    let mut args: Vec<String> = a
        .zug_args("t", &sitzung, &ordner)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let i = args.iter().position(|x| x == "--auftrag").expect("auftrag");
    args.drain(i..=i + 1);
    let i = args.iter().position(|x| x == "--max-schritte");
    match i {
        Some(i) => args[i + 1] = "60".into(),
        None => args.extend(["--max-schritte".to_owned(), "60".to_owned()]),
    }
    let spur = a.wurzel.join("spur");
    if !extra.is_empty() {
        args.extend(["--spur".to_owned(), pfad(&spur)]);
        args.extend(extra[1..].iter().map(|s| (*s).to_owned()));
    }
    let programm = std::env::var("PSB_AUFWAND_PROGRAMM").unwrap_or_else(|_| PROGRAMM.into());
    let mut c = match std::env::var("PSB_AUFWAND_DAVOR") {
        Ok(d) => {
            let mut c = Command::new(d);
            c.arg(programm);
            c
        }
        Err(_) => Command::new(programm),
    };
    let reihe = a.wurzel.join("ressourcen.jsonl");
    let mess = ressourcen.then(|| messprogramm(&reihe));
    let beginn = Instant::now();
    let o = c
        .args(&args)
        .stdin(Stdio::null())
        .output()
        .expect("proxy-goose");
    let dauer = beginn.elapsed();
    if let Some(mut kind) = mess {
        drop(kind.stdin.take());
        assert!(kind.wait().expect("Messprogramm").success());
    }
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert_eq!(chat_anfragen(server).len(), DATEIEN + 1, "{art}");
    let mut werte = json!({
        "art": art,
        "wanduhr_ms": dauer.as_secs_f64() * 1000.0,
        "ereignisse": a.anzahl_ereignisse(),
        "event_store_bytes": bytes_von(Path::new(&a.db)),
        "ressourcen_bytes": bytes_von(&reihe),
        "spur_bytes": bytes(&spur),
        "spur_eintraege": 0,
        "davor": err.lines().last().unwrap_or_default(),
    });
    if !extra.is_empty() {
        let d = lesen::ordner(&spur).expect("spur").remove(0);
        let s = d.schluss.expect("schluss");
        assert_eq!((s.verworfen, s.schreibfehler), (0, 0));
        werte["spur_eintraege"] = d.eintraege.len().into();
        werte["spur_eigen_us"] = s.eigen_us.into();
    }
    werte
}

#[test]
#[ignore = "Messung, dauert (PSB_AUFWAND_*)"]
fn aufwand_der_spur() {
    let _n = nacheinander();
    let rt = laufzeit();
    let laeufe: usize = std::env::var("PSB_AUFWAND_LAEUFE")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(3);
    let mut arten: Vec<(&str, &[&str], bool)> = vec![
        ("ohne", &[], false),
        ("spur", &["spur"], false),
        ("inhalte", &["spur", "--spur-inhalte", "ja"], false),
    ];
    if std::env::var_os("PSB_AUFWAND_RESSOURCEN").is_some() {
        arten.push(("ressourcen", &[], true));
        arten.push(("alles", &["spur"], true));
    }
    let mut ereignisse = Vec::new();
    for i in 0..laeufe {
        // Reihenfolge wechselt, damit keine Art immer zuerst läuft
        for k in 0..arten.len() {
            let (art, extra, ressourcen) = arten[(i + k) % arten.len()];
            let werte = lauf(&rt, art, extra, ressourcen);
            ereignisse.push(werte["ereignisse"].clone());
            println!("AUFWAND {werte}");
        }
    }
    assert!(
        ereignisse.windows(2).all(|p| p[0] == p[1]),
        "gleich viele Ereignisse im Event Store: {ereignisse:?}"
    );
}
