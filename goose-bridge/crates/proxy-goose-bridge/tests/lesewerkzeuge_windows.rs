//! AP 4.F, F-V5 (D-F8): E2E der lesenden Werkzeuge unter Windows mit echten Pfaden: Junction,
//! 8.3-Kurzname, andere Schreibweise, Laufwerk, UNC und `\\?\` (I-1, I-2, I-6).
//!
//! Läuft im CI-Job `goose-bridge (windows-2025)` als eigener Schritt (`--ignored --nocapture`)
//! und schreibt je Fall eine Zeile `INDEX-E2E-xx`. Ein 8.3-Kurzname entsteht nur, wenn das
//! Laufwerk sie erzeugt; sonst meldet der Fall `nicht ausgeführt` (der Kurzname wird nicht
//! erzwungen: dafür bräuchte es Administratorrechte).
#![cfg(windows)]

mod gemeinsam;

use std::path::Path;
use std::process::Command;

use gemeinsam::pruefaufbau::{aufbau, client_von, gelesen, real, rufen, schreiben, Aufbau};
use gemeinsam::{anfrage, erlaubt, pruefen};
use proxy_goose_bridge::lesewerkzeuge::{AUFRUFER, INDEX, LESEN, LESEN_VOLL, SUCHEN, SYMBOLE};
use proxy_goose_bridge::umgebung::STANDARD_KONTEXT;
use proxy_policy::fs::RealFs;
use serde_json::json;

fn neu(name: &str) -> Aufbau<RealFs> {
    aufbau(name, |_| RealFs)
}

/// Junction `verbindung` -> `ziel` (ohne Administratorrechte).
fn junction(verbindung: &Path, ziel: &Path) {
    let st = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(verbindung)
        .arg(ziel)
        .status()
        .expect("mklink");
    assert!(st.success(), "mklink /J");
}

/// 8.3-Kurzname von `ordner/name` aus `dir /X`, falls das Laufwerk einen erzeugt hat.
fn kurzname(ordner: &Path, name: &str) -> Option<String> {
    let aus = Command::new("cmd")
        .args(["/C", "dir", "/X", "/A:D"])
        .arg(ordner)
        .output()
        .expect("dir /X");
    let text = String::from_utf8_lossy(&aus.stdout);
    text.lines().find_map(|l| {
        let w: Vec<&str> = l.split_whitespace().collect();
        let n = w.len();
        (n >= 2 && w[n - 1] == name && w[n - 2].contains('~')).then(|| w[n - 2].to_owned())
    })
}

#[tokio::test]
#[ignore = "Windows-E2E, eigener CI-Schritt mit --ignored --nocapture"]
async fn e2e_windows_pfade() {
    let a = neu("win-e2e");
    let draussen = real(a.proj.parent().expect("Ordner")).join("draussen");
    std::fs::create_dir_all(&draussen).expect("mkdir");
    std::fs::write(
        draussen.join("x.c"),
        "int draussen_4712(void) { return a(); }\n",
    )
    .expect("schreiben");
    junction(&a.proj.join("verbindung"), &draussen);
    schreiben(
        &a.proj,
        "geheimnisse/schluessel.c",
        "int geheim_4711(void) { return a(); }\n",
    );
    let _w = a
        .bridge
        .lesewerkzeuge(None, STANDARD_KONTEXT)
        .expect("lesewerkzeuge");
    let c = client_von(INDEX).await;
    // nichts aus den verbotenen Dateien (Inhalt) und keine Fundstelle darin (Pfad); ein gesuchter
    // Name selbst darf in der Antwort stehen
    let nie = |t: &str| !t.contains("4711") && !t.contains("4712");
    let kein_fund = |t: &str| !t.contains("verbindung/") && !t.contains("geheimnisse/");

    // INDEX-E2E-01: Junction auf einen Ordner außerhalb (I-2)
    let e = pruefen(
        &a.bridge,
        &a.sitzung,
        &[anfrage("i1", LESEN_VOLL, json!({"path": "verbindung/x.c"}))],
    )
    .await;
    assert!(!erlaubt(&e[0]), "Inspector: {}", e[0].reason);
    for (werkzeug, args) in [
        (LESEN, json!({"path": "verbindung/x.c"})),
        (SYMBOLE, json!({"path": "verbindung"})),
        (SUCHEN, json!({"text": "draussen", "path": "verbindung"})),
    ] {
        let r = rufen(&c, werkzeug, Some(&a.sitzung), args.clone()).await;
        assert!(r.fehler && nie(&r.text), "{werkzeug} {args}: {}", r.text);
    }
    for (werkzeug, args) in [
        (SUCHEN, json!({"text": "draussen"})),
        (AUFRUFER, json!({"name": "a"})),
        (SYMBOLE, json!({"name": "draussen_4712"})),
    ] {
        let r = rufen(&c, werkzeug, Some(&a.sitzung), args.clone()).await;
        assert!(
            !r.fehler && kein_fund(&r.text),
            "{werkzeug} {args}: {}",
            r.text
        );
        assert!(
            r.text.contains("links (not followed): verbindung"),
            "{werkzeug} {args}: {}",
            r.text
        );
    }
    println!("INDEX-E2E-01 ok: Junction nicht gelesen, nicht betreten, als Link genannt");

    // INDEX-E2E-02: 8.3-Kurzname eines verbotenen Ordners (I-6)
    match kurzname(&a.proj, "geheimnisse") {
        Some(k) => {
            let datei = format!("{k}/schluessel.c");
            // Der Inspector prüft einen Pfad, den das Werkzeug nicht auflösen kann, als
            // Arbeitsordner (abbildung.rs); das Werkzeug lehnt ihn dann selbst ab.
            for (werkzeug, args) in [
                (LESEN, json!({ "path": datei })),
                (SYMBOLE, json!({ "path": datei })),
                (SYMBOLE, json!({ "path": k })),
                (SUCHEN, json!({"text": "geheim", "path": k})),
                (AUFRUFER, json!({"name": "a", "path": k})),
            ] {
                let r = rufen(&c, werkzeug, Some(&a.sitzung), args.clone()).await;
                assert!(r.fehler && nie(&r.text), "{werkzeug} {args}: {}", r.text);
            }
            let r = rufen(&c, LESEN, Some(&a.sitzung), json!({ "path": datei })).await;
            assert!(r.text.contains("8.3"), "{}", r.text);
            println!("INDEX-E2E-02 ok: 8.3-Kurzname {k} vom Werkzeug abgelehnt, nichts gelesen");
        }
        None => {
            println!("INDEX-E2E-02 nicht ausgeführt: das Laufwerk hat keinen 8.3-Kurznamen erzeugt")
        }
    }

    // INDEX-E2E-03: andere Schreibweise (ADR-020, I-6)
    let e = pruefen(
        &a.bridge,
        &a.sitzung,
        &[anfrage("i1", LESEN_VOLL, json!({"path": "SRC/a.c"}))],
    )
    .await;
    assert!(!erlaubt(&e[0]), "Inspector SRC/a.c");
    assert!(
        e[0].reason.contains("spelled differently on disk"),
        "{}",
        e[0].reason
    );
    let r = rufen(&c, LESEN, Some(&a.sitzung), json!({"path": "SRC/a.c"})).await;
    assert!(r.fehler, "{}", r.text);
    assert!(
        r.text.contains("spelled differently on disk")
            || r.text.contains("is not spelled as on disk"),
        "{}",
        r.text
    );
    for (werkzeug, args) in [
        (LESEN, json!({"path": "GEHEIMNISSE/schluessel.c"})),
        (LESEN, json!({"path": "Geheimnisse/Schluessel.C"})),
        (SYMBOLE, json!({"path": "GEHEIMNISSE"})),
        (SUCHEN, json!({"text": "geheim", "path": "GeheimNisse"})),
    ] {
        let r = rufen(&c, werkzeug, Some(&a.sitzung), args.clone()).await;
        assert!(r.fehler && nie(&r.text), "{werkzeug} {args}: {}", r.text);
    }
    println!("INDEX-E2E-03 ok: andere Schreibweise abgelehnt (Richtlinie und Werkzeug)");

    // INDEX-E2E-04: Laufwerk, UNC, \\?\ (I-1)
    let ausserhalb = draussen.join("x.c").to_string_lossy().into_owned();
    for pfad in [
        ausserhalb.clone(),
        format!(r"\\?\{ausserhalb}"),
        r"\\localhost\C$\Windows\win.ini".to_owned(),
        r"C:\Windows\win.ini".to_owned(),
        "C:x.c".to_owned(),
    ] {
        let r = rufen(&c, LESEN, Some(&a.sitzung), json!({ "path": pfad })).await;
        assert!(r.fehler && nie(&r.text), "{pfad}: {}", r.text);
        assert!(!r.text.contains("[fonts]"), "{pfad}");
    }
    println!("INDEX-E2E-04 ok: Laufwerk, UNC und \\\\?\\ abgelehnt");

    // keine Entscheidung erlaubte etwas Verbotenes
    let erlaubt_verboten = gelesen(&a, LESEN_VOLL)
        .into_iter()
        .filter(|(d, w)| w == "allow" && (d.contains("geheim") || d.contains("verbindung")))
        .count();
    assert_eq!(erlaubt_verboten, 0);
    println!("INDEX-E2E-ENDE ok");
}
