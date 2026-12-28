//! AP 4.E-a, V-4: Werkzeug `build` der Erweiterung `proxy_verify` (Modelltests ohne Modell und ohne
//! Prozessstart). Der MCP-Server läuft wie in Goose an Duplex-Strömen (Start über die Registry der
//! eingebauten Erweiterungen); Broker ist das Modell aus `proxy-sandbox` (Feature `testbroker`) mit
//! einem nachgebauten GCC. Dateien liegen echt in einem temporären Arbeitsordner.

mod gemeinsam;

use gemeinsam::pruefaufbau::{
    abschliessen, aufbau, bauen, client, dateien_von, gelesen, kinder, rezept, s, schreiben,
};
use gemeinsam::{anfrage, erlaubt, pruefen};
use proxy_goose_bridge::pruefung::{self, KeinBroker, ERWEITERUNG, WERKZEUG, WERKZEUG_VOLL};
use proxy_goose_bridge::start;
use proxy_policy::fs::FakeFs;
use proxy_sandbox::prueflauf::Fristen;
use proxy_sandbox::pruefplan::dateistand;
use proxy_tasks::TaskState;
use serde_json::json;

#[tokio::test]
async fn pass_mit_nachweis_und_abschluss() {
    let a = aufbau("pass", |_| FakeFs::default());
    let b = a.broker();
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), 8, true);
    let _p = a.pruefung(b);
    let c = client().await;

    // Werkzeugliste wie für Goose
    let werkzeuge = c.list_all_tools().await.expect("tools");
    assert_eq!(werkzeuge.len(), 2);
    assert_eq!(werkzeuge[0].name, WERKZEUG);
    assert_eq!(werkzeuge[1].name, start::WERKZEUG);
    assert_eq!(
        werkzeuge[0].input_schema["properties"]["recipe"]["type"],
        "string"
    );

    // Inspector: build braucht die Aktion mcp und read auf den Arbeitsordner
    let e = pruefen(
        &a.bridge,
        &a.sitzung,
        &[anfrage("i1", WERKZEUG_VOLL, json!({}))],
    )
    .await;
    assert!(erlaubt(&e[0]), "{}", e[0].reason);

    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(!r.fehler, "{}", r.text);
    assert!(
        r.text
            .starts_with("PASS: recipe 'lib' built (check run 1 of 8; 3 files, 2 sources"),
        "{}",
        r.text
    );
    assert_eq!(kinder(&a), vec![(s("t1.pruef-1"), TaskState::Completed)]);
    // jede gelesene Datei als Entscheidung im Event Store (README passt auf kein Muster)
    assert_eq!(
        gelesen(&a, WERKZEUG_VOLL),
        vec![
            (s("include/a.h"), s("allow")),
            (s("src/a.c"), s("allow")),
            (s("src/b.c"), s("allow")),
        ]
    );
    // F-E4: der Haupt-Task schliesst mit dem Nachweis dieses Laufs zum aktuellen Dateistand ab
    let stand = dateistand(&dateien_von(
        &a.proj,
        &["include/a.h", "src/a.c", "src/b.c"],
    ));
    let alt = format!("t1.pruef-1:{}", "0".repeat(64));
    assert!(abschliessen(&a, &alt).is_err());
    abschliessen(&a, &format!("t1.pruef-1:{}", stand.as_str())).expect("abschluss");
    a.tm(|tm| {
        assert!(tm.store().verify_chain().is_ok());
        assert!(tm.projection_matches_events().expect("proj"));
    });
    c.cancel().await.expect("schliessen");
}

#[tokio::test]
async fn fail_mit_diagnosen_dann_pass() {
    let a = aufbau("fail", |_| FakeFs::default());
    let b = a.broker();
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), 8, true);
    let _p = a.pruefung(b);
    let c = client().await;
    schreiben(&a.proj, "src/b.c", "int b(void){ FEHLER }\n");
    let r = bauen(&c, Some(&a.sitzung), json!({"recipe": "lib"})).await;
    assert!(!r.fehler, "FAIL ist kein Werkzeugfehler: {}", r.text);
    assert!(
        r.text
            .starts_with("FAIL: recipe 'lib' did not build (check run 1 of 8)."),
        "{}",
        r.text
    );
    assert!(r.text.contains("src/b.c:1:1"), "{}", r.text);
    assert!(r.text.contains("FEHLER"), "{}", r.text);
    assert!(r.text.contains("7 check runs left"), "{}", r.text);
    assert_eq!(kinder(&a), vec![(s("t1.pruef-1"), TaskState::Failed)]);
    // ohne PASS kein Abschluss
    let stand = dateistand(&dateien_von(
        &a.proj,
        &["include/a.h", "src/a.c", "src/b.c"],
    ));
    assert!(abschliessen(&a, &format!("t1.pruef-1:{}", stand.as_str())).is_err());
    // korrigiert: zweite Ziehung, PASS
    schreiben(&a.proj, "src/b.c", "int b(void){return 2;}\n");
    let r = bauen(&c, Some(&a.sitzung), json!({"recipe": null})).await;
    assert!(
        r.text
            .starts_with("PASS: recipe 'lib' built (check run 2 of 8"),
        "{}",
        r.text
    );
    let stand = dateistand(&dateien_von(
        &a.proj,
        &["include/a.h", "src/a.c", "src/b.c"],
    ));
    abschliessen(&a, &format!("t1.pruef-2:{}", stand.as_str())).expect("abschluss");
    c.cancel().await.expect("schliessen");
}

#[tokio::test]
async fn kein_lauf_ohne_freigabe_sitzung_oder_broker() {
    let a = aufbau("ohne", |_| FakeFs::default());
    let b = a.broker();
    let _p = a
        .bridge
        .pruefung(Box::new(KeinBroker::plattform()), Fristen::default());
    let c = client().await;
    // kein Plan
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.fehler);
    assert!(r.text.contains("kein Pruefplan"), "{}", r.text);
    assert!(r.text.ends_with("No check run was used."), "{}", r.text);
    // Plan vorgelegt, nicht freigegeben
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), 8, false);
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.text.contains("wartet auf einen Menschen"), "{}", r.text);
    // freigegeben, aber ohne Broker (Linux, macOS oder nicht eingerichtet: D-E4)
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), 8, true);
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.fehler);
    assert!(r.text.contains("broker"), "{}", r.text);
    assert!(r.text.ends_with("No check run was used."), "{}", r.text);
    // ohne Sitzung im _meta, unbekannte Sitzung, unbekanntes Argument
    let r = bauen(&c, None, json!({})).await;
    assert!(
        r.fehler && r.text.contains("carries no session"),
        "{}",
        r.text
    );
    let r = bauen(&c, Some("fremde-sitzung"), json!({})).await;
    assert!(r.fehler && r.text.contains("not linked"), "{}", r.text);
    let r = bauen(&c, Some(&a.sitzung), json!({"command": "gcc"})).await;
    assert!(
        r.fehler && r.text.contains("unexpected argument"),
        "{}",
        r.text
    );
    // abgemeldete Sitzung
    a.bridge.sitzung_abmelden(&a.sitzung).expect("abmelden");
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.fehler && r.text.contains("not linked"), "{}", r.text);
    assert!(kinder(&a).is_empty());
    c.cancel().await.expect("schliessen");
}

#[tokio::test]
async fn plan_fuer_anderen_arbeitsordner() {
    let a = aufbau("ordner", |_| FakeFs::default());
    let b = a.broker();
    let anderer = a.proj.parent().expect("eltern").join("anders");
    a.plan(&b, &anderer, rezept(&["src/*.c", "include/*.h"]), 8, true);
    let _p = a.pruefung(b);
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.fehler && r.text.contains("another working directory"),
        "{}",
        r.text
    );
    assert!(kinder(&a).is_empty());
    c.cancel().await.expect("schliessen");
}

#[tokio::test]
async fn richtlinie_und_links_beim_einlesen() {
    // Rezept liest auch den gesperrten Ordner geheim/
    let a = aufbau("richtlinie", |_| FakeFs::default());
    let b = a.broker();
    let proj = a.proj.clone();
    schreiben(&a.proj, "geheim/schluessel.h", "#define K 1\n");
    a.plan(
        &b,
        &proj,
        rezept(&["src/*.c", "include/*.h", "geheim/*.h"]),
        8,
        true,
    );
    let _p = a.pruefung(b);
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.fehler, "{}", r.text);
    assert!(
        r.text
            .contains("reading geheim/schluessel.h is not allowed"),
        "{}",
        r.text
    );
    assert!(r.text.ends_with("No check run was used."), "{}", r.text);
    assert!(gelesen(&a, WERKZEUG_VOLL).contains(&(s("geheim/schluessel.h"), s("deny"))));
    assert!(kinder(&a).is_empty());

    // Link laut Dateisystemprüfung der Richtlinie (unter Windows auch Reparse Points)
    let a = aufbau("fs-link", |proj| FakeFs {
        links: vec![proj.join("src").join("a.c").to_string_lossy().into_owned()],
        ..FakeFs::default()
    });
    let b = a.broker();
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), 8, true);
    let _p2 = a.pruefung(b);
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.fehler, "{}", r.text);
    assert!(
        r.text.contains("reading src/a.c is not allowed"),
        "{}",
        r.text
    );
    assert!(r.text.contains("link or reparse point"), "{}", r.text);
    assert!(kinder(&a).is_empty());
    c.cancel().await.expect("schliessen");
}

#[cfg(unix)]
#[tokio::test]
async fn echter_link_im_arbeitsordner() {
    let a = aufbau("symlink", |_| FakeFs::default());
    let b = a.broker();
    let proj = a.proj.clone();
    let draussen = a.proj.parent().expect("eltern").join("draussen.c");
    std::fs::write(&draussen, "int x(void){return 0;}\n").expect("schreiben");
    std::os::unix::fs::symlink(&draussen, a.proj.join("src").join("x.c")).expect("symlink");
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), 8, true);
    let _p = a.pruefung(b);
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.fehler && r.text.contains("src/x.c is a link"),
        "{}",
        r.text
    );
    assert!(kinder(&a).is_empty());
    // auch ein verlinkter Ordner
    std::fs::remove_file(a.proj.join("src").join("x.c")).expect("rm");
    std::fs::rename(
        a.proj.join("include"),
        a.proj.parent().expect("e").join("inc"),
    )
    .expect("mv");
    std::os::unix::fs::symlink(
        a.proj.parent().expect("e").join("inc"),
        a.proj.join("include"),
    )
    .expect("symlink");
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.fehler && r.text.contains("directory include goes through a link"),
        "{}",
        r.text
    );
    c.cancel().await.expect("schliessen");
}

#[test]
fn erweiterung_fuer_goose() {
    match pruefung::erweiterung() {
        goose::agents::ExtensionConfig::Builtin {
            name,
            available_tools,
            ..
        } => {
            assert_eq!(name, ERWEITERUNG);
            assert_eq!(available_tools, vec![s(WERKZEUG), s(start::WERKZEUG)]);
        }
        andere => panic!("Builtin erwartet: {andere:?}"),
    }
    assert_eq!(WERKZEUG_VOLL, format!("{ERWEITERUNG}__{WERKZEUG}"));
    assert_eq!(
        start::WERKZEUG_VOLL,
        format!("{ERWEITERUNG}__{}", start::WERKZEUG)
    );
}
