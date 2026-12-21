//! AP 4.I-b, I-V13, KI-13.4 (Spezifikation `ap4/AP4_4I_B_SPEZIFIKATION.md`, ADR-025): zwei
//! parallele Stränge End-to-End mit echtem Broker und GCC. Die Befehle laufen wie im Programm
//! `proxy-goose` (`cli::run_mit`); `schritt` startet den Broker über `src/broker_start.rs`
//! (Launcher) und baut im AppContainer mit GCC 15.2.0. Modell = Skript-Server (**kein Modell**,
//! die Antworten stehen im Skript, je Strang über die Marke des Schritt-Task; keine Aussage über
//! Leistung). Menschliche Entscheidungen über die Befehlszeile mit `--von`.
//!
//! Ablauf: PLAN-Zug reicht einen Plan mit `parallel` 2 ein (zwei unabhängige Schritte) → ein
//! Mensch gibt Arbeitsplan und Prüfplan frei → Runde 1: beide Stränge gleichzeitig in ihren
//! Arbeitskopien, `s1` baut zuerst nicht (GCC im Container) und korrigiert, `s2` besteht; `s1`
//! wird als schneller Vorlauf übernommen, `s2` aufgefrischt → Runde 2: `s2` baut den gemeinsamen
//! Stand und wird übernommen → Workflow `COMPLETED`; Hash-Kette und Projektion geprüft.
//!
//! Läuft NUR in der Windows-CI (Job `gcc-einzelschritte`) mit dem Wegwerf-AppContainer-Profil:
//!
//! ```text
//! cargo test -p proxy-goose-bridge --test e2e_straenge -- --ignored --test-threads=1 --nocapture
//! ```
//!
//! Umgebung:
//! * `PSB_GCC_BROKER`: Pfad von `proxy-sandbox-broker.exe`
//! * `PSB_STRANG_KONFIG`: Broker-Konfiguration mit `programm.gcc/gxx/cc1/cc1plus/as/ld` und
//!   eigenem, leerem `zustand_basis` (frisches Journal, nie ein produktives)
//! * `PSB_ERHOEHT_ERLAUBT=ci` (der Runner läuft erhöht; nur der Test setzt den Schalter)
//!
//! Fehlt `PSB_GCC_BROKER` oder `PSB_STRANG_KONFIG`, meldet der Test "NICHT AUSGEFUEHRT"; die CI
//! prüft die Kennungen bis `STRANG-ENDE ok`.
#![cfg(windows)]

mod gemeinsam;

// Derselbe Weg wie im Programm `proxy-goose` (der Architekturtest erlaubt den Launcher nur dort).
#[allow(dead_code)]
#[path = "../src/broker_start.rs"]
mod broker_start;

use std::time::Duration;

use broker_start::LauncherQuelle;
use gemeinsam::e2ehilfe::{einreichen, ereignisse, journal_mit_freigabe, projekt, tm, umgebung};
use gemeinsam::pruefaufbau::real;
use gemeinsam::skriptserver::{props_json, Chat, Props, Skriptserver};
use gemeinsam::strangdateien::{lies, relativ};
use gemeinsam::zugaufbau::goose_ordner_setzen;
use gemeinsam::zughilfe::{
    json_von, laufzeit, pfad, plan_freigeben_mit, profiltext, regeln_text, rufen, rufen_mit,
    sitzung_starten, skript, text, ALIAS, KONTEXT, MODELL,
};
use proxy_goose_bridge::planung::WERKZEUG_VOLL;
use proxy_goose_bridge::strang;
use proxy_sandbox::prueflauf;
use proxy_tasks::{TaskState, PLAN_DRAWN};
use serde_json::{json, Value};

const AUFTRAG: &str = "Add the functions c() and d() to the library.";
const KAPUTT: &str = "int c(void) { FEHLER }\n";
const C_C: &str = "int c(void){return 3;}\n";
const D_C: &str = "int d(void){return 4;}\n";

fn schritt_json(id: &str, titel: &str, datei: &str) -> Value {
    json!({ "id": id, "titel": titel, "beschreibung": format!("Write {datei}."),
            "abhaengig_von": [], "dateien": [datei], "kriterien": ["the library builds"],
            "rolle": "coder" })
}

fn arbeitsplan() -> Value {
    json!({
        "format": 1,
        "task": "wf",
        "ziel": "Add c and d",
        "parallel": 2,
        "schritte": [
            schritt_json("s1", "Implement c", "src/c.c"),
            schritt_json("s2", "Implement d", "src/d.c"),
        ]
    })
}

fn marke(id: &str) -> String {
    format!("(step task wf.schritt-{id})")
}

fn verzoegert(mut c: Chat, ms: u64) -> Chat {
    c.verzoegerung = Duration::from_millis(ms);
    c
}

fn strang_von<'a>(e: &'a Value, id: &str) -> &'a Value {
    e["runde"]
        .as_array()
        .and_then(|r| r.iter().find(|g| g["id"] == id))
        .unwrap_or_else(|| panic!("Strang {id} nicht in der Runde: {e}"))
}

#[test]
#[ignore = "nur in der Windows-CI mit Wegwerfprofil (PSB_GCC_BROKER, PSB_STRANG_KONFIG)"]
fn straenge_e2e_mit_echtem_broker() {
    let Some(u) = umgebung("PSB_STRANG_KONFIG") else {
        println!("NICHT AUSGEFUEHRT - PSB_GCC_BROKER oder PSB_STRANG_KONFIG nicht gesetzt");
        return;
    };
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    server.aendern(|sk| sk.props = Props::Antwort(200, props_json(ALIAS, MODELL, KONTEXT, 2)));

    // Event Store, Journal (Genesis mit Freigabe), Auftrag, Regeln, Profile (2 Slots)
    let ordner = tempfile::tempdir().expect("tempdir");
    let wurzel = real(ordner.path());
    let proj = projekt(&wurzel);
    let db = wurzel.join("events.db");
    let db_text = pfad(&db);
    let (info, tabelle) = journal_mit_freigabe(&db, &u);
    println!(
        "STRANG-00 ok: Journal angelegt, Broker {} beendet, Garantietabelle {tabelle}",
        info.version
    );
    goose_ordner_setzen(&db);
    let auftrag = wurzel.join("auftrag.txt");
    std::fs::write(&auftrag, AUFTRAG).expect("auftrag");
    let ok = |args: &[&str]| -> Value {
        let (code, out, err) = rufen(args);
        assert_eq!(code, 0, "{args:?}: {err}\n{out}");
        json_von(&out)
    };
    ok(&[
        "aufgabe",
        "anlegen",
        "--db",
        &db_text,
        "--task",
        "wf",
        "--titel",
        "Add c and d",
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
             tools = [\"write\", \"tree\", \"{WERKZEUG_VOLL}\", \"proxy_plan__request_replan\"]\n",
            regeln_text(&proj)
        ),
    )
    .expect("regeln");
    let profile = wurzel.join("profile.toml");
    std::fs::write(&profile, profiltext(server.port, 2, true)).expect("profile");
    let (regeln, profile, proj_text) = (pfad(&regeln), pfad(&profile), pfad(&proj));
    let (exe, konfig) = (pfad(&u.exe), pfad(&u.konfig));
    let quelle = LauncherQuelle {
        erhoeht_erlaubt_ci: u.erhoeht,
    };
    let schritt = || {
        rufen_mit(
            &[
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
                "--broker",
                &exe,
                "--broker-konfig",
                &konfig,
            ],
            &quelle,
        )
    };

    // STRANG-01: PLAN-Zug mit `parallel` 2, Freigabe von Arbeitsplan und Prüfplan durch einen
    // Menschen
    let sitzung = sitzung_starten(&db_text, "wf", &proj);
    server.aendern(|sk| sk.folge = vec![einreichen(arbeitsplan()), text("Plan submitted.")].into());
    let e = ok(&[
        "planen",
        "--db",
        &db_text,
        "--task",
        "wf",
        "--session",
        &sitzung,
        "--arbeitsordner",
        &proj_text,
        "--regeln",
        &regeln,
        "--profile",
        &profile,
        "--max-schritte",
        "10",
    ]);
    assert_eq!(e["zustand"], "AWAITING_APPROVAL", "{e}");
    let sha = e["arbeitsplan"]["sha256"].as_str().expect("sha").to_owned();
    let z = ok(&["arbeitsplan", "zeigen", "--db", &db_text, "--task", "wf"]);
    assert_eq!(z["parallel"], 2, "{z}");
    assert!(z["parallel_hinweis"].is_string(), "{z}");
    ok(&[
        "arbeitsplan",
        "freigeben",
        "--db",
        &db_text,
        "--task",
        "wf",
        "--sha256",
        &sha,
        "--von",
        "alice",
    ]);
    let jetzt = tm(&db, |tm| tm.store().now_ms());
    plan_freigeben_mit(
        &db_text,
        &wurzel,
        "wf",
        &proj,
        (&info, tabelle),
        8,
        jetzt + 3_600_000,
    );
    println!("STRANG-01 ok: Plan mit parallel 2 ({sha}), Arbeitsplan und Prüfplan freigegeben");

    // STRANG-02: Runde 1, beide Stränge gleichzeitig; s1 baut zuerst nicht und korrigiert
    server.aendern(|sk| {
        sk.je = vec![
            (
                marke("s1"),
                vec![
                    verzoegert(relativ("src/c.c", KAPUTT), 400),
                    text("Step 1 done."),
                    relativ("src/c.c", C_C),
                    text("Step 1 fixed."),
                ]
                .into(),
            ),
            (
                marke("s2"),
                vec![
                    verzoegert(relativ("src/d.c", D_C), 400),
                    text("Step 2 done."),
                ]
                .into(),
            ),
        ]
    });
    let (code, out, err) = schritt();
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    assert_eq!(e["parallel"], json!({ "k": 2, "wirksam": 2 }), "{e}");
    let s1 = strang_von(&e, "s1");
    let s2 = strang_von(&e, "s2");
    for s in [s1, s2] {
        assert_eq!(s["schritt"]["gezogen"], true, "{s}");
        assert_eq!(s["schritt"]["stop_gate"]["ergebnis"], "PASS", "{s}");
        assert!(s["fehler"].is_null(), "{s}");
    }
    assert_eq!(s1["schritt"]["zustand"], "COMPLETED", "{s1}");
    assert_eq!(s1["strang"]["ergebnis"], "uebernommen", "{s1}");
    assert_eq!(s2["schritt"]["zustand"], "RUNNING", "{s2}");
    assert_eq!(s2["strang"]["ergebnis"], "aufgefrischt", "{s2}");
    assert!(
        server.hoechstens_gleichzeitig() >= 2,
        "die Züge laufen gleichzeitig"
    );
    let laeufe = tm(&db, |tm| prueflauf::kettenlaeufe(tm, "wf").expect("laeufe"));
    let fehlschlaege = laeufe
        .iter()
        .filter(|l| l.task.state != TaskState::Completed)
        .count();
    assert_eq!(
        (laeufe.len(), fehlschlaege),
        (3, 1),
        "s1 FAIL und PASS, s2 PASS: {laeufe:?}"
    );
    assert_eq!(lies(&proj, "src/c.c").as_deref(), Some(C_C));
    assert_eq!(lies(&proj, "src/d.c"), None, "s2 noch nicht übernommen");
    println!(
        "STRANG-02 ok: zwei Stränge, Bau-FAIL in s1 und Korrektur, s1 übernommen, s2 aufgefrischt"
    );

    // STRANG-03: Runde 2, s2 baut den gemeinsamen Stand und wird übernommen
    server.aendern(|sk| sk.je = vec![(marke("s2"), vec![text("Step 2 done.")].into())]);
    let (code, out, err) = schritt();
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    let s2 = strang_von(&e, "s2");
    assert_eq!(s2["schritt"]["gezogen"], false, "{s2}");
    assert_eq!(s2["schritt"]["sitzung_neu"], false, "{s2}");
    assert_eq!(s2["schritt"]["stop_gate"]["ergebnis"], "PASS", "{s2}");
    assert_eq!(s2["schritt"]["zustand"], "COMPLETED", "{s2}");
    assert_eq!(s2["strang"]["ergebnis"], "uebernommen", "{s2}");
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["abgeschlossen"], true, "{e}");
    assert_eq!(lies(&proj, "src/c.c").as_deref(), Some(C_C));
    assert_eq!(lies(&proj, "src/d.c").as_deref(), Some(D_C));
    let laeufe = tm(&db, |tm| prueflauf::kettenlaeufe(tm, "wf").expect("laeufe"));
    assert_eq!(
        laeufe.len(),
        4,
        "neuer Lauf nach dem Auffrischen: {laeufe:?}"
    );
    let z = ereignisse(&db, PLAN_DRAWN);
    let je = |s: Option<&str>| z.iter().filter(|e| e["schritt"].as_str() == s).count();
    assert_eq!(
        (je(None), je(Some("s1")), je(Some("s2"))),
        (1, 1, 1),
        "{z:?}"
    );
    println!("STRANG-03 ok: s2 neu gebaut und übernommen, Workflow COMPLETED");

    // STRANG-04: Kopien entfernt, kein Konflikt, Hash-Kette und Projektion
    for s in ["s1", "s2"] {
        assert!(
            !wurzel
                .join(strang::ORDNER)
                .join(format!("wf.schritt-{s}"))
                .exists(),
            "Kopie von {s} entfernt"
        );
    }
    let uebernahmen = ereignisse(&db, strang::EREIGNIS_UEBERNAHME);
    assert!(
        uebernahmen.iter().all(|p| p["art"] != "konflikt"),
        "{uebernahmen:?}"
    );
    tm(&db, |tm| {
        let n = tm.store().verify_chain().expect("Hash-Kette");
        assert!(tm.projection_matches_events().expect("projektion"));
        println!(
            "STRANG-04 ok: Kopien entfernt, kein Konflikt, Hash-Kette gültig ({n} Ereignisse), \
             Projektion gleich den Ereignissen"
        );
    });
    println!("STRANG-ENDE ok");
}
