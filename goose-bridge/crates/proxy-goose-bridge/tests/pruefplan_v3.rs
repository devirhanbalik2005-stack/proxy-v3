//! AP 4.K-a, K-V2 (Spezifikation `ap4/AP4_4K_A_SPEZIFIKATION_MESSFAEHIGKEIT.md`, F-K1, F-K2;
//! ADR-028): Prüfplan Version 3 mit Abbildung und Beigaben in der Goose-Anbindung.
//!
//! Modelltests ohne Modell und ohne Prozessstart: Testbroker mit nachgebautem GCC, `pruefling` in
//! der Allowlist, Ablage im Speicher. Das Rezept ([`pruefaufbau::rezept_v3`]) baut
//! `libs/core/src` als `src` und `libs/core/include` als `include`; `fest/fest.h` ist eine Beigabe.
//!
//! - AK-1: Die Beigabe kommt immer aus dem Plan; eine Datei gleichen Namens im Arbeitsordner wird
//!   weder gelesen noch verwendet.
//! - AK-2: Ein Plan mit anderer Abbildung oder Beigabe braucht eine neue Freigabe.
//! - AK-3: Ein Link oder eine Abzweigung im abgebildeten Ordner bricht den Lauf ab.
//! - AK-6, KK-2.3: Diagnosen, Testausgaben und Meldungen nennen die Pfade im Arbeitsordner.
//! - Die Richtlinie entscheidet über die Pfade im Arbeitsordner.
//! - KK-2.4: Stop-Gate, Stränge und Übernahme mit Abbildung.
//!
//! AP 4.K-d, V4: Prüfplan Version 4 mit einer einzelnen Datei (`libs/core/library.json` als
//! `daten/library.inc`): gelesen unter dem Namen im Arbeitsordner, mit Richtlinie und ohne Links.

mod gemeinsam;

use gemeinsam::ablaufhilfe::{plan_mit, schritt_json, Ablauf};
use gemeinsam::pruefaufbau::{
    abschliessen, aufbau, bauen, client, gelesen, info, kinder, rezept, rezept_mit_test, rezept_v3,
    s, schreiben, Aufbau, FEST_H,
};
use gemeinsam::skriptserver::Skriptserver;
use gemeinsam::strangdateien::{lies, ordner_link, relativ};
use gemeinsam::torlauf::{ende, runde, weiter};
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{json_von, laufzeit, plan_freigeben_rezepte, skript, text, ALIAS};
use proxy_goose_bridge::ablauf::Schrittoptionen;
use proxy_goose_bridge::cli::run_mit_schrittoptionen;
use proxy_goose_bridge::pruefung::{Pruefung, WERKZEUG_VOLL};
use proxy_goose_bridge::strang::EREIGNIS_UEBERNAHME;
use proxy_policy::fs::FakeFs;
use proxy_sandbox::prueflauf::letzte_ausgabe;
use proxy_sandbox::pruefplan::{dateistand, Abbildung, Einzeldatei, Rezept};
use proxy_tasks::{TaskState, CHECK_PLAN_EVIDENCE};
use serde_json::json;

const DATEIEN: [&str; 2] = ["src/*.c", "include/*.h"];

/// `libs/core` mit zwei Quellen und einem Header; daneben die Dateien von [`aufbau`] unter `src`
/// und `include`, die im Bau nichts verloren haben (sie enthalten hier einen Fehler).
fn dateien_anlegen(proj: &std::path::Path) {
    schreiben(
        proj,
        "libs/core/src/a.c",
        "#include \"a.h\"\nint a(void){return 1;}\n",
    );
    schreiben(proj, "libs/core/src/b.c", "int b(void){return 2;}\n");
    schreiben(proj, "libs/core/include/a.h", "int a(void);\n");
    schreiben(proj, "src/a.c", "int a(void){ FEHLER }\n");
}

/// Dateistand der Kette, unabhängig von der Bridge berechnet.
fn stand(proj: &std::path::Path) -> String {
    let mut d: Vec<(String, Vec<u8>)> = [
        ("include/a.h", "libs/core/include/a.h"),
        ("src/a.c", "libs/core/src/a.c"),
        ("src/b.c", "libs/core/src/b.c"),
    ]
    .iter()
    .map(|(k, e)| (s(k), lies(proj, e).expect("lesen").into_bytes()))
    .collect();
    d.push((s("fest/fest.h"), FEST_H.as_bytes().to_vec()));
    dateistand(&d).as_str().to_owned()
}

fn mit_plan(name: &str, r: Rezept) -> (Aufbau, Pruefung) {
    let a = aufbau(name, |_| FakeFs::default());
    dateien_anlegen(&a.proj);
    let (b, ablage, _) = a.broker_mit_pruefling();
    let proj = a.proj.clone();
    a.plan(&b, &proj, r, 8, true);
    let p = a.pruefung_mit(b, Some(ablage));
    (a, p)
}

#[tokio::test]
async fn ak_1_beigabe_aus_dem_plan_und_richtlinie_sieht_echte_pfade() {
    let (a, _p) = mit_plan("v3-beigabe", rezept_v3(rezept(&DATEIEN)));
    // eine Datei gleichen Namens im Arbeitsordner: weder gelesen noch verwendet
    schreiben(&a.proj, "fest/fest.h", "#error aus dem Arbeitsordner\n");
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.text
            .starts_with("PASS: recipe 'lib' built (check run 1 of 8; 4 files, 2 sources"),
        "{}",
        r.text
    );
    assert_eq!(
        gelesen(&a, WERKZEUG_VOLL),
        vec![
            (s("libs/core/include/a.h"), s("allow")),
            (s("libs/core/src/a.c"), s("allow")),
            (s("libs/core/src/b.c"), s("allow")),
        ]
    );
    abschliessen(&a, &format!("t1.pruef-1:{}", stand(&a.proj))).expect("abschluss");
    c.cancel().await.expect("schliessen");
}

#[tokio::test]
async fn ak_2_geaenderte_abbildung_oder_beigabe_braucht_neue_freigabe() {
    let a = aufbau("v3-neu", |_| FakeFs::default());
    dateien_anlegen(&a.proj);
    let b = a.broker();
    let proj = a.proj.clone();
    let r = rezept_v3(rezept(&DATEIEN));
    let alt = a.plan(&b, &proj, r.clone(), 8, true);
    let mut anders = r.clone();
    anders.abbildung[0].von = s("libs/andere/src");
    let mut inhalt = r;
    inhalt.beigaben[0].inhalt = s("#define FEST 2\n");
    let mut hashes = vec![alt.sha256()];
    for x in [anders, inhalt] {
        hashes.push(a.plan(&b, &proj, x, 8, false).sha256());
    }
    assert!(hashes[0] != hashes[1] && hashes[0] != hashes[2] && hashes[1] != hashes[2]);
    let _p = a.pruefung(b);
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.fehler && r.text.contains("wartet auf einen Menschen"),
        "{}",
        r.text
    );
    assert!(kinder(&a).is_empty());
    c.cancel().await.expect("schliessen");
}

#[tokio::test]
async fn ak_3_link_im_abgebildeten_ordner_bricht_ab() {
    let (a, _p) = mit_plan("v3-link", rezept_v3(rezept(&DATEIEN)));
    let c = client().await;
    // der Ordner selbst und ein Ordner darüber: Link (Unix) oder Abzweigung (Windows)
    for rel in ["libs/core/include", "libs"] {
        let ort = rel.split('/').fold(a.proj.clone(), |p, t| p.join(t));
        let weg = a.proj.parent().expect("eltern").join("verschoben");
        std::fs::rename(&ort, &weg).expect("verschieben");
        ordner_link(&weg, &ort);
        let r = bauen(&c, Some(&a.sitzung), json!({})).await;
        assert!(r.fehler && r.text.contains(rel), "{rel}: {}", r.text);
        assert!(r.text.contains("link"), "{rel}: {}", r.text);
        assert!(r.text.ends_with("No check run was used."), "{}", r.text);
        // Abzweigung unter Windows: `remove_dir` entfernt nur sie, nicht das Ziel
        #[cfg(unix)]
        std::fs::remove_file(&ort).expect("link");
        #[cfg(windows)]
        std::fs::remove_dir(&ort).expect("abzweigung");
        std::fs::rename(&weg, &ort).expect("zurueck");
    }
    #[cfg(unix)]
    {
        let draussen = a.proj.parent().expect("eltern").join("draussen.c");
        std::fs::write(&draussen, "int x(void){return 0;}\n").expect("schreiben");
        std::os::unix::fs::symlink(&draussen, a.proj.join("libs/core/src/x.c")).expect("symlink");
        let r = bauen(&c, Some(&a.sitzung), json!({})).await;
        assert!(
            r.fehler && r.text.contains("libs/core/src/x.c is a link"),
            "{}",
            r.text
        );
        std::fs::remove_file(a.proj.join("libs/core/src/x.c")).expect("rm");
    }
    assert!(kinder(&a).is_empty());
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.text.starts_with("PASS"), "{}", r.text);
    c.cancel().await.expect("schliessen");
}

/// Rezept der Version 4: [`rezept_v3`] und die einzelne Datei `von` als `daten/library.inc`.
fn rezept_v4(von: &str) -> Rezept {
    let mut r = rezept_v3(rezept(&DATEIEN));
    r.dateien.push(s("daten/library.inc"));
    r.einzeldateien = vec![Einzeldatei {
        von: s(von),
        nach: s("daten/library.inc"),
    }];
    r
}

/// AP 4.K-d, V4: Die einzelne Datei kommt aus dem Arbeitsordner und zählt zum Dateistand; eine Datei
/// mit ihrem Namen in der Kette wird nicht gelesen. Eine geänderte Fassung wird neu gebaut, eine
/// unveränderte nicht.
#[tokio::test]
async fn v4_einzelne_datei_im_bau() {
    let (a, _p) = mit_plan("v4-datei", rezept_v4("libs/core/library.json"));
    schreiben(&a.proj, "libs/core/library.json", "{\"a\": 1}\n");
    schreiben(&a.proj, "daten/library.inc", "falsch\n");
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.text
            .starts_with("PASS: recipe 'lib' built (check run 1 of 8; 5 files, 2 sources"),
        "{}",
        r.text
    );
    let g = gelesen(&a, WERKZEUG_VOLL);
    assert!(g.contains(&(s("libs/core/library.json"), s("allow"))));
    assert!(!g.iter().any(|(n, _)| n.contains("daten")), "{g:?}");
    // unverändert gilt der Lauf weiter; eine andere Fassung ist ein neuer Stand
    ende(runde(&a).await);
    assert_eq!(kinder(&a).len(), 1);
    schreiben(&a.proj, "libs/core/library.json", "{\"a\": 2}\n");
    ende(runde(&a).await);
    assert_eq!(kinder(&a).len(), 2);
    // fehlt sie, entscheidet der Bau: hier liest sie keine Quelle
    std::fs::remove_file(a.proj.join("libs/core/library.json")).expect("rm");
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.text.contains("check run 3 of 8; 4 files"), "{}", r.text);
    c.cancel().await.expect("schliessen");
}

/// AP 4.K-d, V4: Was die Regeln sperren, ist auch als einzelne Datei gesperrt, und ein Link bricht den
/// Lauf ab. Kein Prüflauf wird gezogen.
#[tokio::test]
async fn v4_einzelne_datei_mit_richtlinie_und_ohne_links() {
    let (a, _p) = mit_plan("v4-regel", rezept_v4("geheim/schluessel.json"));
    schreiben(&a.proj, "geheim/schluessel.json", "{}\n");
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.fehler
            && r.text
                .contains("reading geheim/schluessel.json is not allowed"),
        "{}",
        r.text
    );
    assert!(gelesen(&a, WERKZEUG_VOLL).contains(&(s("geheim/schluessel.json"), s("deny"))));
    assert!(kinder(&a).is_empty());
    c.cancel().await.expect("schliessen");

    // ein Ordner auf dem Weg ist ein Link (Unix) oder eine Abzweigung (Windows)
    let (a, _p) = mit_plan("v4-link", rezept_v4("doku/meta/library.json"));
    let draussen = a.proj.parent().expect("eltern").join("draussen");
    std::fs::create_dir_all(&draussen).expect("mkdir");
    std::fs::write(draussen.join("library.json"), "{}").expect("schreiben");
    std::fs::create_dir_all(a.proj.join("doku")).expect("mkdir");
    ordner_link(&draussen, &a.proj.join("doku").join("meta"));
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.fehler && r.text.contains("directory doku/meta goes through a link"),
        "{}",
        r.text
    );
    c.cancel().await.expect("schliessen");
    // die Datei selbst ist ein Link oder ein Ordner
    #[cfg(unix)]
    {
        let (a, _p) = mit_plan("v4-dateilink", rezept_v4("libs/core/library.json"));
        std::os::unix::fs::symlink(
            draussen.join("library.json"),
            a.proj.join("libs/core/library.json"),
        )
        .expect("symlink");
        let c = client().await;
        let r = bauen(&c, Some(&a.sitzung), json!({})).await;
        assert!(
            r.fehler && r.text.contains("libs/core/library.json is a link"),
            "{}",
            r.text
        );
        assert!(kinder(&a).is_empty());
        c.cancel().await.expect("schliessen");
    }
    let (a, _p) = mit_plan("v4-ordner", rezept_v4("libs/core/library.json"));
    std::fs::create_dir_all(a.proj.join("libs/core/library.json")).expect("mkdir");
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.fehler && r.text.contains("is not a regular file"),
        "{}",
        r.text
    );
    c.cancel().await.expect("schliessen");
}

/// Ein gesperrter Ordner bleibt gesperrt, auch wenn er im Bau anders heißt.
#[tokio::test]
async fn richtlinie_gilt_fuer_den_ordner_im_arbeitsordner() {
    let mut r = rezept_v3(rezept(&["src/*.c", "include/*.h", "gh/*.h"]));
    r.abbildung.push(Abbildung {
        von: s("geheim"),
        nach: s("gh"),
    });
    let (a, _p) = mit_plan("v3-regel", r);
    schreiben(&a.proj, "geheim/schluessel.h", "#define K 1\n");
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.fehler
            && r.text
                .contains("reading geheim/schluessel.h is not allowed"),
        "{}",
        r.text
    );
    assert!(gelesen(&a, WERKZEUG_VOLL).contains(&(s("geheim/schluessel.h"), s("deny"))));
    assert!(kinder(&a).is_empty());
    c.cancel().await.expect("schliessen");
}

#[tokio::test]
async fn kk_2_3_diagnosen_und_testausgabe_mit_echten_pfaden() {
    let (a, _p) = mit_plan(
        "v3-pfade",
        rezept_v3(rezept_mit_test(&DATEIEN, &["--alle"])),
    );
    let c = client().await;
    schreiben(&a.proj, "libs/core/src/b.c", "int b(void){ FEHLER }\n");
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.text.starts_with("FAIL"), "{}", r.text);
    assert!(
        r.text.contains("libs/core/src/b.c:1:1: error: FEHLER"),
        "{}",
        r.text
    );
    // der Event Store behält die Ausgabe des Compilers
    let roh = a.tm(|tm| letzte_ausgabe(tm, "t1.pruef-1"));
    assert!(
        roh.contains("src/b.c:1:1") && !roh.contains("libs/core"),
        "{roh}"
    );
    schreiben(&a.proj, "libs/core/src/b.c", "/* TEST_ROT */\n");
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.text.contains("| t: libs/core/src/b.c:"), "{}", r.text);
    c.cancel().await.expect("schliessen");
}

/// Ein Fehler in einer Beigabe: Das Modell sieht, dass es diese Datei nicht ändern kann.
#[tokio::test]
async fn ak_6_fehler_in_einer_beigabe_ist_gekennzeichnet() {
    let mut r = rezept_v3(rezept(&DATEIEN));
    r.dateien.push(s("fest/t.c"));
    r.quellen.push(s("fest/t.c"));
    r.beigaben.push(proxy_sandbox::pruefplan::Beigabe {
        name: s("fest/t.c"),
        inhalt: s("int t(void){ FEHLER }\n"),
    });
    let (a, _p) = mit_plan("v3-beigabe-fehler", r);
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.text
            .contains("fest/t.c (check plan file):1:1: error: FEHLER"),
        "{}",
        r.text
    );
    c.cancel().await.expect("schliessen");
}

/// KK-2.4: Stop-Gate mit Abbildung; auch die Meldung „unverändert“ nennt die echten Pfade.
#[tokio::test]
async fn kk_2_4_stop_gate() {
    let (a, _p) = mit_plan("v3-gate", rezept_v3(rezept_mit_test(&DATEIEN, &["--alle"])));
    schreiben(&a.proj, "libs/core/src/b.c", "int b(void){ FEHLER }\n");
    let t = weiter(runde(&a).await);
    assert!(t.contains("libs/core/src/b.c:1:1"), "{t}");
    let t = weiter(runde(&a).await);
    assert!(t.contains("are unchanged since check run 1"), "{t}");
    assert!(t.contains("libs/core/src/b.c:1:1"), "{t}");
    schreiben(&a.proj, "libs/core/src/b.c", "/* TEST_ROT */\n");
    let t = weiter(runde(&a).await);
    assert!(t.contains("| t: libs/core/src/b.c:"), "{t}");
    let t = weiter(runde(&a).await);
    assert!(
        t.contains("are unchanged since check run 2 of 8, whose tests failed"),
        "{t}"
    );
    assert!(t.contains("| t: libs/core/src/b.c:"), "{t}");
    assert_eq!(kinder(&a).len(), 2);
    schreiben(&a.proj, "libs/core/src/b.c", "int b(void){return 2;}\n");
    ende(runde(&a).await);
    assert_eq!(
        kinder(&a).last().map(|(_, z)| *z),
        Some(TaskState::Completed)
    );
    abschliessen(&a, &format!("t1.pruef-3:{}", stand(&a.proj))).expect("abschluss");
}

/// KK-2.4: Schritt mit Arbeitskopie: Der Prüflauf baut die abgebildeten Ordner der Kopie, die
/// Übernahme schreibt an die echten Pfade, und der Nachweis gilt für den Hauptordner.
#[test]
fn kk_2_4_strang_und_uebernahme() {
    let _n = nacheinander();
    let rt = laufzeit();
    let neu = "int c(void){return 3;}\n";
    let server = rt.block_on(Skriptserver::starten(skript(
        ALIAS,
        vec![relativ("libs/core/src/c.c", neu), text("Done.")],
    )));
    let s1 = schritt_json("s1", "Implement c", "libs/core/src/c.c", &[]);
    let x = Ablauf::neu(server.port, plan_mit(vec![s1]), None);
    dateien_anlegen(&x.a.proj);
    let jetzt = x.a.tm(|tm| tm.store().now_ms());
    plan_freigeben_rezepte(
        &x.a.db,
        &x.a.wurzel,
        "wf",
        &x.a.proj,
        (&info(), x.a.tabelle),
        (8, jetzt + 3_600_000),
        vec![rezept_v3(rezept(&DATEIEN))],
    );
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_mit_schrittoptionen(
        &x.schritt_args("10"),
        &mut out,
        &mut err,
        &x.quelle,
        Schrittoptionen {
            kopie: true,
            ..Default::default()
        },
    );
    let (out, err) = (String::from_utf8_lossy(&out), String::from_utf8_lossy(&err));
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    assert_eq!(e["schritt"]["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["strang"]["ergebnis"], "uebernommen", "{e}");
    assert_eq!(e["strang"]["dateien"], json!(["libs/core/src/c.c"]), "{e}");
    assert_eq!(lies(&x.a.proj, "libs/core/src/c.c").as_deref(), Some(neu));
    assert!(lies(&x.a.proj, "src/c.c").is_none());
    // Nachweis: Dateistand der Kette aus dem Hauptordner, mit der neuen Datei und der Beigabe
    let mut kette: Vec<(String, Vec<u8>)> = [
        ("include/a.h", "libs/core/include/a.h"),
        ("src/a.c", "libs/core/src/a.c"),
        ("src/b.c", "libs/core/src/b.c"),
        ("src/c.c", "libs/core/src/c.c"),
    ]
    .iter()
    .map(|(k, e)| (s(k), lies(&x.a.proj, e).expect("lesen").into_bytes()))
    .collect();
    kette.push((s("fest/fest.h"), FEST_H.as_bytes().to_vec()));
    let erwartet = format!("wf.pruef-1:{}", dateistand(&kette).as_str());
    assert!(
        x.nachweise("wf.schritt-s1")
            .iter()
            .any(|n| n["check"] == CHECK_PLAN_EVIDENCE && n["reference"] == erwartet.as_str()),
        "{:?}",
        x.nachweise("wf.schritt-s1")
    );
    let ende =
        x.a.ereignisse(EREIGNIS_UEBERNAHME)
            .into_iter()
            .find(|p| p["art"] == "ende")
            .expect("ende");
    assert_eq!(
        ende["dateistand"],
        json!([{ "rezept": "lib", "dateistand": dateistand(&kette).as_str() }])
    );
    x.kette_ok();
}
