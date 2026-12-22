//! AP 4.K-a, K-V3, KK-3.3 (Spezifikation `ap4/AP4_4K_A_SPEZIFIKATION_MESSFAEHIGKEIT.md`, ADR-028) mit
//! echtem Broker und GCC: vom leeren Ordner bis zum abgeschlossenen Schritt **nur über Befehle** von
//! `proxy-goose` (`cli::run_mit`, `cli::run_mit_eingabe`), ohne Aufruf der Bibliothek für Journal,
//! Freigaben oder Prüfplan. Der Broker startet über `src/broker_start.rs` (Launcher) und baut im
//! AppContainer. Modell = Skript-Server (**kein Modell**, keine Aussage über Leistung).
//!
//! - MB-01 `store anlegen`; ein zweiter Aufruf ersetzt nichts.
//! - MB-02 `broker zeigen`: `ohne_journal`; `broker einrichten` mit falscher Bestätigung legt nichts an.
//! - MB-03 `broker einrichten` mit Bestätigung: Journal beginnt mit `genesis`, Lage `bereit`.
//! - MB-04 AK-10: noch einmal, und mit einem zweiten Event Store: abgelehnt, Journal ohne Verlust
//!   (am verknüpften Store startet kein Broker, die Datei bleibt Byte für Byte gleich).
//! - MB-05 `plan vorlegen --vorlage` bindet an den laufenden Broker, `plan freigeben`.
//! - MB-06 `schritt` mit Bau im Container, Workflow abgeschlossen; `kennzahlen` zählt den Prüflauf.
//!
//! Läuft NUR in der Windows-CI (Job `gcc-einzelschritte`) mit dem Wegwerf-AppContainer-Profil:
//!
//! ```text
//! cargo test -p proxy-goose-bridge --test e2e_messbefehle -- --ignored --test-threads=1 --nocapture
//! ```
//!
//! Umgebung:
//! * `PSB_GCC_BROKER`: Pfad von `proxy-sandbox-broker.exe`
//! * `PSB_MB_KONFIG`: Broker-Konfiguration mit eigenem, leerem `zustand_basis` (nie ein produktives)
//! * `PSB_MB_ZUSTAND`: dieses `zustand_basis` (der Test liest `jobs.log`)
//! * `PSB_ERHOEHT_ERLAUBT=ci` (der Runner läuft erhöht; nur der Test setzt den Schalter)
//!
//! Fehlt eine davon, meldet der Test "NICHT AUSGEFUEHRT"; die CI prüft die Kennungen bis
//! `MB-ENDE ok`.
#![cfg(windows)]

mod gemeinsam;

// Derselbe Weg wie im Programm `proxy-goose` (der Architekturtest erlaubt den Launcher nur dort).
#[allow(dead_code)]
#[path = "../src/broker_start.rs"]
mod broker_start;

use std::path::PathBuf;

use broker_start::LauncherQuelle;
use gemeinsam::ablaufhilfe::{plan_mit, schritt_json};
use gemeinsam::bestaetigung::{bestaetigen, rufen_mit_mensch};
use gemeinsam::e2ehilfe::{ereignisse, projekt, umgebung, zustand};
use gemeinsam::pruefaufbau::{real, rezept};
use gemeinsam::skriptserver::{props_json, Props, Skriptserver};
use gemeinsam::zugaufbau::goose_ordner_setzen;
use gemeinsam::zughilfe::{
    json_von, laufzeit, pfad, profiltext, regeln_text, rufen, rufen_mit, schreibaufruf, skript,
    text, ALIAS, KONTEXT, MODELL,
};
use proxy_goose_bridge::pruefung::WERKZEUG_VOLL;
use proxy_tasks::TaskState;
use serde_json::{json, Value};

fn ok(args: &[&str]) -> Value {
    let (code, out, err) = rufen(args);
    assert_eq!(code, 0, "{args:?}: {err}\n{out}");
    json_von(&out)
}

#[test]
#[ignore = "nur in der Windows-CI mit Wegwerfprofil (PSB_GCC_BROKER, PSB_MB_KONFIG, PSB_MB_ZUSTAND)"]
fn messbefehle_e2e_mit_echtem_broker() {
    let (Some(u), Some(zustand_basis)) = (
        umgebung("PSB_MB_KONFIG"),
        std::env::var_os("PSB_MB_ZUSTAND").map(PathBuf::from),
    ) else {
        println!("NICHT AUSGEFUEHRT - PSB_GCC_BROKER, PSB_MB_KONFIG oder PSB_MB_ZUSTAND fehlt");
        return;
    };
    let journal = || std::fs::read(zustand_basis.join("jobs.log")).ok();
    assert!(journal().is_none(), "frischer Zustandsordner");
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    server.aendern(|sk| sk.props = Props::Antwort(200, props_json(ALIAS, MODELL, KONTEXT, 1)));
    let quelle = LauncherQuelle {
        erhoeht_erlaubt_ci: u.erhoeht,
    };
    let ordner = tempfile::tempdir().expect("tempdir");
    let wurzel = real(ordner.path());
    let proj = projekt(&wurzel);
    let db = wurzel.join("events.db");
    let db_text = pfad(&db);
    let (exe, konfig) = (pfad(&u.exe), pfad(&u.konfig));
    let broker = ["--broker", exe.as_str(), "--broker-konfig", konfig.as_str()];

    // MB-01
    ok(&["store", "anlegen", "--db", &db_text]);
    assert_eq!(rufen(&["store", "anlegen", "--db", &db_text]).0, 1);
    println!("MB-01 ok: store anlegen, ein zweiter Aufruf abgelehnt");
    goose_ordner_setzen(&db);

    // MB-02
    let zeigen = |db: &str| -> Value {
        let mut a = vec!["broker", "zeigen", "--db", db];
        a.extend(broker);
        let (code, out, err) = rufen_mit(&a, &quelle);
        assert_eq!(code, 0, "{err}\n{out}");
        json_von(&out)
    };
    let einrichten = |db: &str, antwort: &mut dyn FnMut(&str) -> Option<String>| {
        let mut a = vec![
            "broker",
            "einrichten",
            "--db",
            db,
            "--von",
            "alice",
            "--grund",
            "KK-3.3",
        ];
        a.extend(broker);
        let a: Vec<String> = a.into_iter().map(str::to_owned).collect();
        rufen_mit_mensch(&a, &quelle, antwort)
    };
    assert_eq!(zeigen(&db_text)["lage"], "ohne_journal");
    let (code, out, err) = einrichten(&db_text, &mut |_| Some("0000000000000000".into()));
    assert_eq!(code, 1, "{out}");
    assert!(err.contains("nothing created"), "{err}");
    assert_eq!(zeigen(&db_text)["lage"], "ohne_journal");
    println!("MB-02 ok: ohne Journal; falsche Bestätigung legt nichts an");

    // MB-03
    let (code, out, err) = einrichten(&db_text, &mut bestaetigen);
    assert_eq!(code, 0, "{err}\n{out}");
    assert_eq!(json_von(&out)["lage"], "bereit", "{out}");
    let j = journal().expect("jobs.log");
    let erste = String::from_utf8_lossy(&j)
        .lines()
        .next()
        .expect("zeile")
        .to_owned();
    assert!(erste.contains("\"genesis\""), "{erste}");
    println!("MB-03 ok: broker einrichten mit Bestätigung von alice, Lage bereit");

    // MB-04
    let (code, _, err) = einrichten(&db_text, &mut |_| panic!("keine Frage"));
    assert_eq!(code, 1);
    assert!(err.contains("already belongs to a sandbox broker"), "{err}");
    assert_eq!(
        journal().expect("jobs.log"),
        j,
        "Journal Byte für Byte gleich"
    );
    let zweiter = wurzel.join("zweiter");
    std::fs::create_dir(&zweiter).expect("mkdir");
    let zweiter = pfad(&zweiter.join("events.db"));
    ok(&["store", "anlegen", "--db", &zweiter]);
    let (code, _, err) = einrichten(&zweiter, &mut |_| panic!("keine Frage"));
    assert_eq!(code, 1);
    assert!(err.contains("already has a journal"), "{err}");
    assert!(
        journal().expect("jobs.log").starts_with(&j),
        "vorhandenes Journal nie ersetzt"
    );
    assert_eq!(
        zeigen(&db_text)["lage"],
        "bereit",
        "der erste Store passt weiter"
    );
    println!("MB-04 ok: verknüpfter Event Store und fremdes Journal abgelehnt");

    // MB-05
    let auftrag = wurzel.join("auftrag.txt");
    std::fs::write(&auftrag, "Declare c.").expect("auftrag");
    ok(&[
        "aufgabe",
        "anlegen",
        "--db",
        &db_text,
        "--task",
        "wf",
        "--titel",
        "Declare c",
        "--auftrag-datei",
        &pfad(&auftrag),
        "--von",
        "alice",
    ]);
    let regeln = wurzel.join("regeln.toml");
    std::fs::write(
        &regeln,
        format!(
            "{}\n[[rule]]\nid = \"werkzeuge\"\neffect = \"allow\"\ncategories = [\"mcp\"]\n\
             tools = [\"write\", \"tree\", \"{WERKZEUG_VOLL}\"]\n",
            regeln_text(&proj)
        ),
    )
    .expect("regeln");
    let profile = wurzel.join("profile.toml");
    std::fs::write(&profile, profiltext(server.port, 1, true)).expect("profile");
    let plan = wurzel.join("arbeitsplan.json");
    let schritte = plan_mit(vec![schritt_json("s1", "Declare c", "include/c.h", &[])]);
    std::fs::write(&plan, schritte.to_string()).expect("plan");
    let (regeln, profile, proj_text) = (pfad(&regeln), pfad(&profile), pfad(&proj));
    let v = ok(&[
        "arbeitsplan",
        "vorlegen",
        "--db",
        &db_text,
        "--task",
        "wf",
        "--datei",
        &pfad(&plan),
        "--profile",
        &profile,
        "--von",
        "alice",
    ]);
    let sha = |v: &Value| v["sha256"].as_str().expect("sha").to_owned();
    let freigeben = |was: &str, sha: &str| {
        ok(&[
            was,
            "freigeben",
            "--db",
            &db_text,
            "--task",
            "wf",
            "--sha256",
            sha,
            "--von",
            "alice",
        ]);
    };
    freigeben("arbeitsplan", &sha(&v));
    let vorlage = wurzel.join("vorlage.json");
    let inhalt = json!({ "version": 1, "projekt": "clib", "arbeitsordner": proj_text,
                         "rezepte": [rezept(&["src/*.c", "include/*.h"])], "max_laeufe": 4 });
    std::fs::write(&vorlage, inhalt.to_string()).expect("vorlage");
    let vorlage = pfad(&vorlage);
    let mut a = vec![
        "plan",
        "vorlegen",
        "--db",
        &db_text,
        "--task",
        "wf",
        "--vorlage",
        &vorlage,
    ];
    a.extend(broker);
    let (code, out, err) = rufen_mit(&a, &quelle);
    assert_eq!(code, 0, "{err}\n{out}");
    let v = json_von(&out);
    assert_eq!(v["max_laeufe"], 4, "{v}");
    freigeben("plan", &sha(&v));
    println!(
        "MB-05 ok: Prüfplan {} aus der Vorlage, freigegeben",
        sha(&v)
    );

    // MB-06
    let ziel = proj.join("include").join("c.h");
    server.aendern(|sk| {
        sk.folge = vec![schreibaufruf(&ziel, "int c(void);\n", 42), text("Done.")].into()
    });
    let mut a = vec![
        "schritt",
        "--db",
        &db_text,
        "--task",
        "wf",
        "--arbeitsordner",
        &proj_text,
        "--regeln",
        &regeln,
        "--profile",
        &profile,
        "--projekt",
        "clib",
        "--max-schritte",
        "10",
    ];
    a.extend(broker);
    let (code, out, err) = rufen_mit(&a, &quelle);
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    assert_eq!(e["schritt"]["stop_gate"]["ergebnis"], "PASS", "{e}");
    let (code, out, err) = rufen_mit(&a, &quelle);
    assert_eq!(code, 0, "{err}\n{out}");
    assert_eq!(zustand(&db, "wf"), TaskState::Completed);
    let k = ok(&["kennzahlen", "--db", &db_text, "--task", "wf"]);
    let gezogen = ereignisse(&db, "approval.drawn").len();
    assert_eq!(gezogen, 1);
    assert_eq!(k["prueflaeufe"]["gezogen"], gezogen, "{k}");
    assert_eq!(k["ausgang"], "abgeschlossen", "{k}");
    ok(&["pruefen", "--db", &db_text]);
    println!("MB-06 ok: Schritt mit echtem Broker, Workflow abgeschlossen, Kennzahlen stimmen");
    println!("MB-ENDE ok");
}
