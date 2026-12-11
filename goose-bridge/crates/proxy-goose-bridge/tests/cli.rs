//! G-5: Befehlszeile `proxy-goose` (im Prozess).

mod gemeinsam;

use std::path::Path;

use proxy_goose_bridge::cli::{run, umgebung_fuer};
use proxy_tasks::{Principal, TaskState, TransitionInput};
use serde_json::Value;

fn rufen(args: &[&str]) -> (i32, String, String) {
    let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(&args, &mut out, &mut err);
    (
        code,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

fn json(text: &str) -> Value {
    serde_json::from_str(text).expect("JSON-Ausgabe")
}

/// Event Store mit Task `t1` in RUNNING; Arbeitsordner `arbeit` daneben.
fn ablage_mit_task() -> (tempfile::TempDir, String, String) {
    let ordner = tempfile::tempdir().expect("tempdir");
    let db = ordner.path().join("events.db");
    {
        let mut ablage = proxy_sandbox::ablage::oeffnen(&db).expect("ablage");
        gemeinsam::bis_running(ablage.tm(), "t1");
    }
    let arbeit = ordner.path().join("arbeit");
    std::fs::create_dir(&arbeit).expect("arbeitsordner");
    (
        ordner,
        db.to_string_lossy().into_owned(),
        arbeit.to_string_lossy().into_owned(),
    )
}

#[test]
fn version_hilfe_und_bedienfehler() {
    assert_eq!(rufen(&["--version"]).0, 0);
    assert!(rufen(&["--help"]).1.contains("proxy-goose starten"));
    assert_eq!(rufen(&[]).0, 1);
    assert_eq!(rufen(&["unbekannt"]).0, 1);
    assert_eq!(rufen(&["sitzungen"]).0, 1);
    assert_eq!(rufen(&["sitzungen", "--db"]).0, 1);
    assert_eq!(rufen(&["sitzungen", "--db", "a", "--db", "b"]).0, 1);
    assert_eq!(rufen(&["pruefen", "--falsch", "x"]).0, 1);
}

#[test]
fn kein_befehl_legt_einen_event_store_an() {
    let ordner = tempfile::tempdir().expect("tempdir");
    let db = ordner.path().join("fehlt.db");
    let db_text = db.to_string_lossy().into_owned();
    let arbeit = ordner.path().to_string_lossy().into_owned();
    for args in [
        vec!["sitzungen", "--db", &db_text],
        vec!["pruefen", "--db", &db_text],
        vec!["abmelden", "--db", &db_text, "--session", "s"],
        vec![
            "starten",
            "--db",
            &db_text,
            "--task",
            "t1",
            "--rolle",
            "coder",
            "--arbeitsordner",
            &arbeit,
        ],
    ] {
        let (code, _, err) = rufen(&args);
        assert_eq!(code, 1, "{args:?}");
        assert!(err.contains("does not exist"), "{args:?}: {err}");
    }
    assert!(!db.exists());
    assert!(!ordner.path().join("goose").exists());
}

#[test]
fn starten_legt_goose_sitzung_an_und_verknuepft_sie() {
    let (ordner, db, arbeit) = ablage_mit_task();

    // Vor dem ersten Start: keine Verknüpfungen, Prüfung in Ordnung, nichts angelegt.
    let (code, out, _) = rufen(&["sitzungen", "--db", &db]);
    assert_eq!(code, 0);
    assert_eq!(json(&out), Value::Array(vec![]));
    assert_eq!(rufen(&["pruefen", "--db", &db]).0, 0);

    let (code, out, err) = rufen(&[
        "starten",
        "--db",
        &db,
        "--task",
        "t1",
        "--rolle",
        "coder",
        "--arbeitsordner",
        &arbeit,
        "--projekt",
        "p",
    ]);
    assert_eq!(code, 0, "{err}");
    let gestartet = json(&out);
    let session_id = gestartet["session_id"]
        .as_str()
        .expect("session_id")
        .to_owned();
    assert_eq!(gestartet["task_id"], "t1");
    assert_eq!(gestartet["goose_mode"], "auto");
    let wurzel = ordner.path().join("goose");
    assert_eq!(gestartet["goose_wurzel"], wurzel.to_string_lossy().as_ref());
    // Goose-Sitzungen liegen im eigenen Goose-Ordner neben dem Event Store.
    assert!(wurzel.join("data").join("sessions").is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let modus = std::fs::metadata(&wurzel)
            .expect("goose")
            .permissions()
            .mode();
        assert_eq!(modus & 0o777, 0o700);
    }

    // Die Sitzung gibt es in Goose wirklich, mit Arbeitsordner und Modus.
    let laufzeit = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("laufzeit");
    let goose = goose::session::SessionManager::new(wurzel.join("data"));
    let s = laufzeit
        .block_on(goose.get_session(&session_id, false))
        .expect("Goose-Sitzung");
    assert_eq!(s.working_dir, Path::new(&arbeit));
    assert_eq!(s.goose_mode, goose::config::GooseMode::Auto);

    let (code, out, _) = rufen(&["sitzungen", "--db", &db]);
    assert_eq!(code, 0);
    let liste = json(&out);
    assert_eq!(liste.as_array().map(Vec::len), Some(1));
    assert_eq!(liste[0]["session_id"], session_id.as_str());
    assert_eq!(liste[0]["rolle"], "coder");
    assert_eq!(liste[0]["projekt"], "p");
    assert_eq!(liste[0]["aktiv"], true);

    // Zweiter Start: neue Sitzung (ein Task kann mehrere Stränge haben).
    let (code, out, err) = rufen(&[
        "starten",
        "--db",
        &db,
        "--task",
        "t1",
        "--rolle",
        "reviewer",
        "--arbeitsordner",
        &arbeit,
    ]);
    assert_eq!(code, 0, "{err}");
    assert_ne!(json(&out)["session_id"], session_id.as_str());

    let (code, out, err) = rufen(&["abmelden", "--db", &db, "--session", &session_id]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(json(&out)[0]["aktiv"], false);
    assert_eq!(
        rufen(&["abmelden", "--db", &db, "--session", &session_id]).0,
        1,
        "zweimal abmelden ist ein Fehler"
    );

    let (code, out, _) = rufen(&["pruefen", "--db", &db]);
    assert_eq!(code, 0, "{out}");
    let p = json(&out);
    assert_eq!(p["ok"], true);
    assert_eq!(p["goose_links_match_events"], true);

    // Ein Eingriff an der Tabelle fällt auf (Exit-Code 4).
    {
        let conn = rusqlite::Connection::open(&db).expect("db");
        conn.execute(
            "DELETE FROM goose_sitzungen WHERE session_id = ?1",
            [&session_id],
        )
        .expect("delete");
    }
    let (code, out, _) = rufen(&["pruefen", "--db", &db]);
    assert_eq!(code, 4, "{out}");
    assert_eq!(json(&out)["goose_links_match_events"], false);
}

#[test]
fn starten_lehnt_ungueltige_angaben_ab() {
    let (ordner, db, arbeit) = ablage_mit_task();
    let basis = |task: &'static str, ordner_arg: String| {
        vec![
            "starten".to_owned(),
            "--db".to_owned(),
            db.clone(),
            "--task".to_owned(),
            task.to_owned(),
            "--rolle".to_owned(),
            "coder".to_owned(),
            "--arbeitsordner".to_owned(),
            ordner_arg,
        ]
    };
    let mit = |mut v: Vec<String>, zusatz: &[&str]| {
        v.extend(zusatz.iter().map(|s| (*s).to_owned()));
        v
    };
    let rufen_v = |v: Vec<String>| {
        let r: Vec<&str> = v.iter().map(String::as_str).collect();
        rufen(&r)
    };

    // Unbekannter Task, relativer oder fehlender Arbeitsordner, Kontext unbrauchbar.
    assert_eq!(rufen_v(basis("fehlt", arbeit.clone())).0, 1);
    assert_eq!(rufen_v(basis("t1", "relativ/arbeit".into())).0, 1);
    let fehlt = ordner.path().join("fehlt").to_string_lossy().into_owned();
    assert_eq!(rufen_v(basis("t1", fehlt)).0, 1);
    assert_eq!(
        rufen_v(mit(basis("t1", arbeit.clone()), &["--kontext", "100"])).0,
        1
    );
    assert_eq!(
        rufen_v(mit(basis("t1", arbeit.clone()), &["--kontext", "x"])).0,
        1
    );

    // Abgeschlossener Task: keine neue Sitzung.
    {
        let mut ablage = proxy_sandbox::ablage::oeffnen(Path::new(&db)).expect("ablage");
        ablage
            .tm()
            .transition(
                "t1",
                TaskState::Cancelled,
                TransitionInput {
                    reason: "test".into(),
                    ..Default::default()
                },
                &Principal::System,
            )
            .expect("cancel");
    }
    let (code, _, err) = rufen_v(basis("t1", arbeit));
    assert_eq!(code, 1);
    assert!(err.contains("CANCELLED"), "{err}");

    // Nichts davon hat eine Verknüpfung hinterlassen.
    let (code, out, _) = rufen(&["sitzungen", "--db", &db]);
    assert_eq!(code, 0);
    assert_eq!(json(&out), Value::Array(vec![]));
}

#[test]
fn starten_haelt_die_sperre_des_event_store_ein() {
    let (_ordner, db, arbeit) = ablage_mit_task();
    // Ein anderer Harness-Prozess hält den Event Store (R-2): starten schreibt nicht.
    let _gesperrt = proxy_sandbox::ablage::oeffnen(Path::new(&db)).expect("ablage");
    let (code, _, err) = rufen(&[
        "starten",
        "--db",
        &db,
        "--task",
        "t1",
        "--rolle",
        "coder",
        "--arbeitsordner",
        &arbeit,
    ]);
    assert_eq!(code, 1, "{err}");
    // Lesen geht weiter.
    assert_eq!(rufen(&["sitzungen", "--db", &db]).0, 0);
}

#[test]
fn umgebung_zeigt_ausgabegrenze_und_goose_ordner() {
    let (ordner, db, _arbeit) = ablage_mit_task();
    let (code, out, _) = rufen(&["umgebung", "--db", &db]);
    assert_eq!(code, 0);
    let u = json(&out);
    assert_eq!(u["kontext_tokens"], 32_768);
    assert_eq!(u["setzen"]["GOOSE_MAX_TOOL_RESPONSE_SIZE"], "12288");
    assert_eq!(u["setzen"]["GOOSE_DISABLE_KEYRING"], "1");
    assert_eq!(
        u["setzen"]["GOOSE_PATH_ROOT"],
        ordner.path().join("goose").to_string_lossy().as_ref()
    );
    let (code, out, _) = rufen(&["umgebung", "--db", &db, "--kontext", "8192"]);
    assert_eq!(code, 0);
    assert_eq!(json(&out)["setzen"]["GOOSE_MAX_TOOL_RESPONSE_SIZE"], "3072");
    assert_eq!(rufen(&["umgebung", "--db", "relativ.db"]).0, 1);

    // main setzt die Umgebung nur für starten.
    let args = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(umgebung_fuer(&args(&["sitzungen", "--db", &db])), Ok(None));
    let u = umgebung_fuer(&args(&[
        "starten",
        "--db",
        &db,
        "--task",
        "t1",
        "--kontext",
        "65536",
    ]))
    .expect("umgebung")
    .expect("für starten");
    assert_eq!(u.kontext_tokens, 65_536);
    assert_eq!(u.goose_wurzel, ordner.path().join("goose"));
    assert!(umgebung_fuer(&args(&["starten", "--falsch", "x"])).is_err());
}
