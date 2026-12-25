//! End-to-end tests of the command line (in-process).

use std::path::Path;

use proxy_cli::run;
use proxy_store::{NewEvent, Store};
use proxy_tasks::{Principal, TaskManager};
use serde_json::json;

fn call(args: &[&str]) -> (i32, String, String) {
    let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(&args, &mut out, &mut err);
    (
        code,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

#[test]
fn version_help_and_usage_errors() {
    assert_eq!(call(&["--version"]).0, 0);
    assert!(call(&["--help"]).1.contains("policy check"));
    assert_eq!(call(&[]).0, 1);
    assert_eq!(call(&["status"]).0, 1);
    assert_eq!(call(&["status", "--db"]).0, 1);
    assert_eq!(call(&["status", "--bogus", "x"]).0, 1);
}

#[test]
fn status_does_not_create_a_database() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("missing.db");
    let (code, _, err) = call(&["status", "--db", &db.to_string_lossy()]);
    assert_eq!(code, 1);
    assert!(err.contains("does not exist"));
    assert!(!db.exists());
}

#[test]
fn status_reports_tasks_and_detects_tampering() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("p.db");
    {
        let mut tm = TaskManager::new(Store::open(&db).expect("open")).expect("tm");
        tm.create("t1", "first", None, &[], &Principal::User("owner".into()))
            .expect("create");
    }
    let path = db.to_string_lossy().into_owned();
    let (code, out, _) = call(&["status", "--db", &path]);
    assert_eq!(code, 0, "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(v["ok"], true);
    assert_eq!(v["tasks"][0]["state"], "CREATED");
    {
        let store = Store::open(&db).expect("open");
        store
            .conn()
            .execute("UPDATE tasks SET state = 'COMPLETED'", [])
            .expect("tamper");
    }
    let (code, out, _) = call(&["status", "--db", &path]);
    assert_eq!(code, 4, "{out}");
}

#[test]
fn policy_check_exit_codes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let rules = dir.path().join("rules.toml");
    std::fs::write(
        &rules,
        "version = 1\n[[rule]]\nid = \"llm\"\neffect = \"allow\"\ncategories = [\"network\"]\nhosts = [\"localhost:11434\"]\n\
         [[rule]]\nid = \"rm\"\neffect = \"require_approval\"\ncategories = [\"execute\"]\ntools = [\"rm\"]\n",
    )
    .expect("write rules");
    let action = |name: &str, json: &str| {
        let p = dir.path().join(name);
        std::fs::write(&p, json).expect("write action");
        p.to_string_lossy().into_owned()
    };
    let r = rules.to_string_lossy().into_owned();
    let allow = action(
        "a.json",
        r#"{"principal":{"type":"agent","name":"coder"},"category":"network","target":"localhost:11434"}"#,
    );
    let appr = action(
        "b.json",
        r#"{"principal":{"type":"agent","name":"coder"},"category":"execute","tool":"rm"}"#,
    );
    let deny = action(
        "c.json",
        r#"{"principal":{"type":"agent","name":"coder"},"category":"network","target":"example.com:443"}"#,
    );
    let unknown = action(
        "d.json",
        r#"{"principal":{"type":"agent","name":"coder"},"category":"network","target":"x:1","allow":true}"#,
    );
    assert_eq!(
        call(&["policy", "check", "--rules", &r, "--action", &allow]).0,
        0
    );
    assert_eq!(
        call(&["policy", "check", "--rules", &r, "--action", &appr]).0,
        2
    );
    let (code, out, _) = call(&["policy", "check", "--rules", &r, "--action", &deny]);
    assert_eq!(code, 3);
    assert!(out.contains("deny by default"));
    assert_eq!(
        call(&["policy", "check", "--rules", &r, "--action", &unknown]).0,
        1
    );
    assert_eq!(
        call(&["policy", "check", "--rules", &r, "--action", &allow, "--flavor", "dos"]).0,
        1
    );
}

/// Vollständiges Messbasis-Paket (30 Aufgaben nach Gruppenplan) für die `bench`-Befehle.
fn bench_paket(wurzel: &std::path::Path) {
    let w = |rel: &str, text: &str| {
        let p = wurzel.join(rel);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        std::fs::write(p, text).expect("write");
    };
    w(
        "paket.toml",
        "[paket]\nname = \"t\"\nversion = 1\nwiederholungen = 1\n\n[grenzen]\nwanduhr_s = 60\nmax_turns = 5\nmax_tokens = 1000\n\n[[repo]]\nid = \"clib\"\nurl = \"https://example.org/clib\"\ncommit = \"db1a0e0cc3577a2a8b135818a9267038be735a89\"\n",
    );
    for (g, n) in [('A', 8), ('B', 6), ('C', 6), ('D', 5), ('E', 3), ('F', 2)] {
        for i in 1..=n {
            let id = format!("{g}{i:02}");
            w(
                &format!("aufgaben/{id}/aufgabe.toml"),
                &format!("id = \"{id}\"\ngruppe = \"{g}\"\ntitel = \"t\"\nrepo = \"clib\"\nauftrag = \"a\"\n"),
            );
            let pr = if g == 'D' {
                format!("id = \"{id}\"\nart = \"antwortschluessel\"\n[[antwort]]\nfrage = \"f\"\nmuss_enthalten = [\"x\"]\n")
            } else {
                w(&format!("pruefung/{id}/ref.patch"), "p\n");
                let abbruch = if g == 'E' {
                    "abbruch_nach_schritt = 2\n"
                } else {
                    ""
                };
                format!("id = \"{id}\"\nart = \"befehle\"\nreferenz = \"ref.patch\"\n{abbruch}[[schritt]]\nname = \"n\"\nbefehl = [\"true\"]\n")
            };
            w(&format!("pruefung/{id}/pruefung.toml"), &pr);
        }
    }
}

#[test]
fn bench_pruefen_einfrieren_auswerten() {
    let d = tempfile::tempdir().expect("tempdir");
    let paket = d.path().join("paket");
    let protokolle = d.path().join("protokolle");
    std::fs::create_dir_all(&protokolle).expect("mkdir");
    let p = paket.to_string_lossy().into_owned();
    let pr = protokolle.to_string_lossy().into_owned();

    assert_eq!(call(&["bench", "pruefen"]).0, 1);
    assert_eq!(
        call(&["bench", "pruefen", "--paket", &p]).0,
        1,
        "paket.toml fehlt"
    );

    bench_paket(&paket);
    let (code, out, _) = call(&["bench", "pruefen", "--paket", &p]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("\"vollstaendig\": true"));
    let (code, out, _) = call(&["bench", "ablauf", "--paket", &p, "--id", "A01"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.starts_with("id=A01\ngruppe=A\nrepo_id=clib\n"));
    assert!(out.contains("schritt=n\u{1f}0\u{1f}true\n"));
    assert_eq!(
        call(&["bench", "ablauf", "--paket", &p, "--id", "Z01"]).0,
        5
    );
    // Auswerten verlangt ein eingefrorenes Paket.
    assert_eq!(
        call(&["bench", "auswerten", "--paket", &p, "--protokolle", &pr]).0,
        5
    );

    let (code, out, _) = call(&["bench", "einfrieren", "--paket", &p]);
    assert_eq!(code, 0, "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).expect("json");
    let hash = v["paket_hash"].as_str().expect("hash").to_owned();
    assert_eq!(
        call(&["bench", "einfrieren", "--paket", &p]).0,
        1,
        "nie überschreiben"
    );

    let zeile = format!("{{\"paket_hash\":\"{hash}\",\"konfiguration\":\"K1\",\"aufgabe\":\"A01\",\"wiederholung\":1,\"ergebnis\":\"PASS\",\"regression\":false,\"review_hoch\":false,\"korrekturschleifen\":1,\"wanduhr_s\":10.0,\"modellzeit_s\":null,\"tokens_ein\":null,\"tokens_aus\":null,\"ram_spitze_mb\":null,\"modellaufrufe\":null,\"doppelte_schritte\":null,\"bemerkung\":null}}\n");
    std::fs::write(protokolle.join("k1.jsonl"), &zeile).expect("write");
    let (code, out, _) = call(&["bench", "auswerten", "--paket", &p, "--protokolle", &pr]);
    assert_eq!(code, 0, "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(v["konfigurationen"]["K1"]["A"]["fehlend"], 7);
    assert_eq!(v["konfigurationen"]["K1"]["A"]["vollstaendig"], false);

    // Fremder Paket-Hash: Auswertung ungültig.
    std::fs::write(
        protokolle.join("k1.jsonl"),
        zeile.replace(&hash, &"0".repeat(64)),
    )
    .expect("write");
    let (code, out, _) = call(&["bench", "auswerten", "--paket", &p, "--protokolle", &pr]);
    assert_eq!(code, 5, "{out}");
    assert!(out.contains("paket_hash passt nicht"));
    // Kaputte Zeile: Lesefehler.
    std::fs::write(protokolle.join("k1.jsonl"), "{kaputt\n").expect("write");
    assert_eq!(
        call(&["bench", "auswerten", "--paket", &p, "--protokolle", &pr]).0,
        1
    );

    // Nach dem Einfrieren geändert: ungültig.
    std::fs::write(
        paket.join("aufgaben/A01/aufgabe.toml"),
        "id = \"A01\"\ngruppe = \"A\"\ntitel = \"t2\"\nrepo = \"clib\"\nauftrag = \"a\"\n",
    )
    .expect("write");
    assert_eq!(call(&["bench", "pruefen", "--paket", &p]).0, 5);
}

#[test]
fn bench_k1_hilfsbefehle() {
    let d = tempfile::tempdir().expect("tempdir");
    let paket = d.path().join("paket");
    let protokolle = d.path().join("protokolle");
    std::fs::create_dir_all(&protokolle).expect("mkdir");
    let p = paket.to_string_lossy().into_owned();
    bench_paket(&paket);
    let satz_args = |extra: &[&str]| -> (i32, String, String) {
        let mut a = vec![
            "bench",
            "satz",
            "--paket",
            &p,
            "--konfiguration",
            "K1",
            "--aufgabe",
            "D01",
            "--wiederholung",
            "1",
        ];
        a.extend_from_slice(extra);
        call(&a)
    };

    // Auftrag: unverändert; unbekannte Aufgabe 5.
    let (code, out, _) = call(&["bench", "auftrag", "--paket", &p, "--id", "A01"]);
    assert_eq!((code, out.as_str()), (0, "a"));
    assert_eq!(
        call(&["bench", "auftrag", "--paket", &p, "--id", "Z01"]).0,
        5
    );
    // Satz verlangt ein eingefrorenes Paket.
    assert_eq!(satz_args(&["--ergebnis", "PASS"]).0, 1);

    // Ausgabe eines Laufs (Goose `--output-format json`).
    let ausgabe = d.path().join("lauf.json");
    let au = ausgabe.to_string_lossy().into_owned();
    std::fs::write(
        &ausgabe,
        r#"{"messages":[{"role":"assistant","content":[{"type":"text","text":"SCHRITT 1 ERLEDIGT"}]},
        {"role":"assistant","content":[{"type":"text","text":"Antwort: x\nSCHRITT 1 ERLEDIGT"}]}],
        "metadata":{"input_tokens":7,"output_tokens":3,"status":"completed"}}"#,
    )
    .expect("write");
    let (code, out, _) = call(&["bench", "ausgabe", "--datei", &au]);
    assert_eq!(code, 0);
    assert_eq!(
        out,
        "status=completed\ntokens_ein=7\ntokens_aus=3\nantworten=2\nschritte=1 1\nteilaufgaben=\nfehler=\n"
    );
    assert_eq!(
        call(&["bench", "ausgabe", "--datei", "/gibt/es/nicht"]).0,
        1
    );
    let fehlerlauf = d.path().join("fehler.json");
    std::fs::write(
        &fehlerlauf,
        "{\"type\":\"error\",\"error\":\"Modell\\nfehlt\"}\n",
    )
    .expect("write");
    let fl = fehlerlauf.to_string_lossy().into_owned();
    let (code, out, _) = call(&["bench", "ausgabe", "--datei", &fl]);
    assert_eq!(code, 0);
    assert!(out.starts_with("status=error\n"), "{out}");
    assert!(out.contains("\nantworten=0\n"), "{out}");
    assert!(out.ends_with("\nfehler=Modell fehlt\n"), "{out}");

    // Antwortschlüssel: richtig 0, falsch 3, Aufgabe ohne Schlüssel 1.
    let (code, out, _) = call(&[
        "bench", "antwort", "--paket", &p, "--id", "D01", "--datei", &au,
    ]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("\"richtig\": true"));
    let falsch = d.path().join("falsch.json");
    std::fs::write(
        &falsch,
        r#"{"messages":[{"role":"assistant","content":[{"type":"text","text":"keine Ahnung"}]}]}"#,
    )
    .expect("write");
    let fa = falsch.to_string_lossy().into_owned();
    let (code, out, _) = call(&[
        "bench", "antwort", "--paket", &p, "--id", "D01", "--datei", &fa,
    ]);
    assert_eq!(code, 3, "{out}");
    assert!(out.contains("\"fehlend\": [\n    \"x\"\n  ]"), "{out}");
    assert_eq!(
        call(&["bench", "antwort", "--paket", &p, "--id", "A01", "--datei", &au]).0,
        1
    );

    // Einfrieren, dann Sätze bilden und auswerten.
    assert_eq!(call(&["bench", "einfrieren", "--paket", &p]).0, 0);
    let (code, zeile, e) = satz_args(&[
        "--ergebnis",
        "PASS",
        "--regression",
        "false",
        "--wanduhr-s",
        "12.5",
        "--tokens-ein",
        "7",
        "--tokens-aus",
        "3",
        "--ram-spitze-mb",
        "512",
        "--vram-spitze-mb",
        "10240.5,8192",
        "--modellzeit-s",
        "9.25",
        "--modellaufrufe",
        "2",
        "--doppelte-schritte",
        "1",
        "--bemerkung",
        "Probe",
    ]);
    assert_eq!(code, 0, "{e}");
    assert_eq!(zeile.lines().count(), 1);
    let v: serde_json::Value = serde_json::from_str(&zeile).expect("json");
    assert_eq!(v["aufgabe"], "D01");
    assert_eq!(v["wanduhr_s"], 12.5);
    assert_eq!(v["doppelte_schritte"], 1);
    assert_eq!(v["vram_spitze_mb"], serde_json::json!([10240.5, 8192.0]));
    assert_eq!(v["modellzeit_s"], 9.25);
    assert!(v["review_hoch"].is_null());
    std::fs::write(protokolle.join("k1.jsonl"), &zeile).expect("write");
    let pr = protokolle.to_string_lossy().into_owned();
    let (code, out, _) = call(&["bench", "auswerten", "--paket", &p, "--protokolle", &pr]);
    assert_eq!(code, 0, "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(v["konfigurationen"]["K1"]["D"]["fehlend"], 4);

    // Ungültige Eingaben werden abgewiesen.
    for falsch in [
        &["--ergebnis", "OK"][..],
        &["--ergebnis", "PASS", "--regression", "ja"],
        &["--ergebnis", "PASS", "--wanduhr-s", "-1"],
        &["--ergebnis", "PASS", "--wanduhr-s", "NaN"],
        &["--ergebnis", "PASS", "--tokens-ein", "-3"],
        &["--ergebnis", "PASS", "--modellzeit-s", "-0.5"],
        &["--ergebnis", "PASS", "--vram-spitze-mb", "100,x"],
        &["--ergebnis", "PASS", "--vram-spitze-mb", "100,-1"],
        &["--ergebnis", "PASS", "--vram-spitze-mb", "inf"],
    ] {
        assert_eq!(satz_args(falsch).0, 1, "{falsch:?}");
    }
    let (code, _, _) = call(&[
        "bench",
        "satz",
        "--paket",
        &p,
        "--konfiguration",
        "K1",
        "--aufgabe",
        "Z01",
        "--wiederholung",
        "1",
        "--ergebnis",
        "PASS",
    ]);
    assert_eq!(code, 1, "unbekannte Aufgabe");
    let (code, _, _) = call(&[
        "bench",
        "satz",
        "--paket",
        &p,
        "--konfiguration",
        "K1",
        "--aufgabe",
        "A01",
        "--wiederholung",
        "2",
        "--ergebnis",
        "PASS",
    ]);
    assert_eq!(code, 1, "Wiederholung außerhalb 1..=1");
    let (code, _, _) = call(&[
        "bench",
        "satz",
        "--paket",
        &p,
        "--konfiguration",
        " ",
        "--aufgabe",
        "A01",
        "--wiederholung",
        "1",
        "--ergebnis",
        "PASS",
    ]);
    assert_eq!(code, 1, "leere Konfiguration");
}

/// AP 4.L: Bericht je Aufgabe aus dem Event Store, ohne ihn zu verändern.
#[test]
fn diagnose_auswerten() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pfad = |n: &str| dir.path().join(n).to_string_lossy().into_owned();
    let (db, aus) = (pfad("events.db"), pfad("berichte"));
    let mut store = Store::open(Path::new(&db)).expect("store");
    for (task, art, p) in [
        ("a", "task.created", json!({ "parent_id": null })),
        ("b", "task.created", json!({ "parent_id": null })),
        (
            "a",
            "goose.auftrag",
            json!({ "text": "Geheimwort", "sha256": "aa", "zeichen": 10 }),
        ),
        (
            "a",
            "goose.zug",
            json!({ "phase": "beginn", "session_id": "s" }),
        ),
        (
            "a",
            "goose.zug",
            json!({ "phase": "ende", "session_id": "s", "ausgang": "ohne_gate" }),
        ),
    ] {
        store
            .append(NewEvent::new(Some(task), art, p))
            .expect("ereignis");
    }
    let anzahl = store.len().expect("len");
    drop(store);

    // Ohne --task: nur Aufgaben mit Zügen
    let (code, out, err) = call(&["diagnose", "auswerten", "--db", &db, "--aus", &aus]);
    assert_eq!(code, 0, "{err}");
    let j: serde_json::Value = serde_json::from_str(&out).expect("json");
    let berichte = j["berichte"].as_array().expect("berichte");
    assert_eq!(berichte.len(), 1);
    assert_eq!(berichte[0]["task"], "a");
    assert_eq!(berichte[0]["ausgang"], "offen");
    let ordner = Path::new(&aus).join("a");
    for datei in ["trace.json", "ereignisse.csv", "bericht.html"] {
        let text = std::fs::read_to_string(ordner.join(datei)).expect("datei");
        assert!(!text.contains("Geheimwort"), "{datei}");
    }
    assert!(!ordner.join("inhalte.html").exists());

    // Vorhandene Berichte bleiben, Inhalte nur auf Wunsch
    let (code, _, err) = call(&["diagnose", "auswerten", "--db", &db, "--aus", &aus]);
    assert_eq!(code, 1);
    assert!(err.contains("trace.json"), "{err}");
    let zwei = pfad("zwei");
    let (code, _, err) = call(&[
        "diagnose",
        "auswerten",
        "--db",
        &db,
        "--aus",
        &zwei,
        "--task",
        "a",
        "--inhalte",
        "ja",
    ]);
    assert_eq!(code, 0, "{err}");
    let text = std::fs::read_to_string(Path::new(&zwei).join("a").join("inhalte.html"));
    assert!(text.expect("inhalte").contains("Geheimwort"));

    // Falsche Angaben
    let drei = pfad("drei");
    for (dazu, meldung) in [
        (vec!["--task", "fehlt"], "not found"),
        (vec!["--inhalte", "nein"], "only ja"),
        (vec!["--spur", "/gibt/es/nicht"], "/gibt/es/nicht"),
        (vec!["--serverlog", "/gibt/es/nicht"], "--serverlog"),
        (vec!["--ressourcen", "/gibt/es/nicht"], "/gibt/es/nicht"),
        (vec!["--unbekannt", "x"], "--unbekannt"),
    ] {
        let mut args = vec!["diagnose", "auswerten", "--db", &db, "--aus", &drei];
        args.extend(&dazu);
        let (code, _, err) = call(&args);
        assert_eq!(code, 1, "{dazu:?}");
        assert!(err.contains(meldung), "{dazu:?}: {err}");
        assert!(!Path::new(&drei).exists(), "{dazu:?}");
    }
    let fehlt = pfad("fehlt.db");
    let (code, _, _) = call(&["diagnose", "auswerten", "--db", &fehlt, "--aus", &drei]);
    assert_eq!(code, 1);
    assert!(!Path::new(&fehlt).exists(), "legt keinen Event Store an");
    let store = Store::open_read_only(Path::new(&db)).expect("store");
    assert_eq!(store.len().expect("len"), anzahl, "nur lesend");
}
