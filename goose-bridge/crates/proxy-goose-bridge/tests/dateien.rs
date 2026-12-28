//! ADR-041: `proxy_files__delete` und verständliche Gründe, wenn die Sandbox Dateien nicht annimmt.
//!
//! Das Werkzeug läuft wie in Goose an Duplex-Strömen; Arbeitsordner und Ablage liegen echt in einem
//! temporären Ordner. Geprüft wird vor allem, was es **nicht** löscht: Dateien des Menschen, alles
//! außerhalb des Projekts, Links, Ordner und jede Datei, deren Herkunft nicht feststeht. Der Ablauf
//! über `proxy-goose auftrag` ist der Fall aus der Praxisprobe (**kein Modell**, Skript-Server).

mod gemeinsam;

use gemeinsam::auftraghilfe::{Tippt, Werkstatt};
use gemeinsam::pruefaufbau::{aufbau, bauen, client, client_von, rezept, rufen, schreiben, Aufbau};
use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{chat_anfragen, laufzeit, skript, text, texte, ALIAS};
use gemeinsam::{anfrage, bis_running, erlaubt, pruefen};
use proxy_goose_bridge::abbildung::{
    GRUND_LOESCHEN, GRUND_LOESCHEN_AUSSERHALB, GRUND_LOESCHEN_OHNE_FRAGE,
};
use proxy_goose_bridge::aenderungen::EREIGNIS_GEAENDERT;
use proxy_goose_bridge::artefakte;
use proxy_goose_bridge::dateien::{EREIGNIS_GELOESCHT, ERWEITERUNG, LOESCHEN, LOESCHEN_VOLL};
use proxy_goose_bridge::projekt::EREIGNIS_PROJEKT;
use proxy_policy::fs::{FakeFs, RealFs};
use proxy_tasks::{Principal, TaskManager, TaskState, TransitionInput};
use serde_json::{json, Value};
use Tippt::{Ja, Zeile};

const ALLES_JA: [(&str, Tippt); 3] = [
    ("Beschreiben Sie den Auftrag", Zeile("Add mal().")),
    ("> ", Zeile("ENDE")),
    ("Arbeitsplan, Version 1", Ja),
];

/// Bringt `t1` von `RUNNING` nach `VALIDATING`.
fn validieren(tm: &mut TaskManager) {
    let eingabe = TransitionInput {
        reason: "test".into(),
        ..Default::default()
    };
    tm.transition("t1", TaskState::Validating, eingabe, &Principal::System)
        .expect("validating");
}

/// Ein erfolgreicher Schreibaufruf, wie ihn der Proxy festhält, und die Datei dazu.
fn schrieb(a: &Aufbau<RealFs>, task: &str, rel: &str, inhalt: &str, neu: Option<bool>) {
    schreiben(&a.proj, rel, inhalt);
    ereignis(
        a,
        task,
        EREIGNIS_GEAENDERT,
        json!({ "datei": rel, "werkzeug": "write", "neu": neu }),
    );
}

fn ereignis(a: &Aufbau<RealFs>, task: &str, art: &str, inhalt: Value) {
    a.tm(|tm| {
        tm.record_goose(task, art, inhalt.clone(), &Principal::System)
            .expect("ereignis");
    });
}

fn geloescht(a: &Aufbau<RealFs>) -> Vec<Value> {
    a.tm(|tm| {
        tm.store()
            .events()
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == EREIGNIS_GELOESCHT)
            .map(|e| e.payload_value().expect("payload"))
            .collect()
    })
}

#[test]
fn loescht_nur_selbst_angelegte_dateien() {
    laufzeit().block_on(async {
        let a = aufbau("loeschen", |_| RealFs);
        let _dienst = a
            .bridge
            .dateiwerkzeuge_fuer(std::slice::from_ref(&a.sitzung));
        let c = client_von(ERWEITERUNG).await;
        let sitzung = a.sitzung.clone();
        let ruf = |pfad: &'static str| {
            let (c, sitzung) = (&c, sitzung.clone());
            async move { rufen(c, LOESCHEN, Some(&sitzung), json!({ "path": pfad })).await }
        };

        // Geht: selbst angelegt, danach geändert, auch leer und mit `./` davor
        schrieb(&a, "t1", "src/neu.c", "int neu;\n", Some(true));
        schrieb(&a, "t1", "src/neu.c", "int neu2;\n", Some(false));
        schrieb(&a, "t1", "src/leer.c", "", Some(true));
        for (pfad, rel) in [("src/neu.c", "src/neu.c"), ("./src/leer.c", "src/leer.c")] {
            let r = ruf(pfad).await;
            assert!(!r.fehler && r.text.contains("Deleted "), "{}", r.text);
            assert!(!a.proj.join(rel).exists(), "{rel}");
        }
        let g = geloescht(&a);
        assert_eq!(g.len(), 2);
        assert_eq!(
            (&g[0]["datei"], &g[1]["datei"]),
            (&json!("src/neu.c"), &json!("src/leer.c"))
        );
        let ablage = a._ordner.path().join(artefakte::ORDNER);
        for (g, inhalt) in g.iter().zip(["int neu2;\n", ""]) {
            let sha = g["sha256"].as_str().expect("sha");
            assert_eq!(
                artefakte::lesen_geprueft(&ablage, sha).expect("Kopie"),
                inhalt.as_bytes()
            );
        }

        // Geht nicht: gab es vorher, nur geändert, Herkunft offen, nie angefasst, schon gelöscht
        schrieb(&a, "t1", "src/a.c", "int a;\n", Some(false));
        schrieb(&a, "t1", "src/a.c", "int a2;\n", Some(true));
        schrieb(&a, "t1", "src/offen.c", "int o;\n", None);
        // Nach der Löschung legt der Mensch die Datei neu an, und das Modell ändert sie
        schrieb(&a, "t1", "src/neu.c", "int vom_menschen;\n", Some(false));
        for pfad in [
            "src/a.c",
            "src/offen.c",
            "src/b.c",
            "README.md",
            "src/neu.c",
            "src/leer.c",
        ] {
            let r = ruf(pfad).await;
            assert!(
                r.fehler && r.text.contains("was not created by you in this task"),
                "{pfad}: {}",
                r.text
            );
            assert_eq!(a.proj.join(pfad).exists(), pfad != "src/leer.c", "{pfad}");
        }

        // Geht nicht: außerhalb, Ordner, fehlende Datei, falsches Argument
        let daneben = a.proj.with_file_name("daneben.c");
        std::fs::write(&daneben, "int d;\n").expect("daneben");
        for (pfad, teil) in [
            ("../daneben.c", ""),
            ("src/../../daneben.c", ""),
            (".", ""),
            ("", ""),
            ("src", "was not created by you"),
        ] {
            let r = ruf(pfad).await;
            assert!(r.fehler && r.text.contains(teil), "{pfad}: {}", r.text);
        }
        assert!(daneben.is_file());
        for argumente in [
            json!({}),
            json!({ "path": 3 }),
            json!({ "path": "x", "force": true }),
        ] {
            assert!(
                rufen(&c, LOESCHEN, Some(&a.sitzung), argumente)
                    .await
                    .fehler
            );
        }
        // Eine Datei, die laut Protokoll vom Modell ist, inzwischen aber ein Ordner
        schrieb(&a, "t1", "src/wird_ordner", "x", Some(true));
        std::fs::remove_file(a.proj.join("src/wird_ordner")).expect("rm");
        std::fs::create_dir(a.proj.join("src/wird_ordner")).expect("mkdir");
        let r = ruf("src/wird_ordner").await;
        assert!(
            r.fehler && r.text.contains("only files can be deleted"),
            "{}",
            r.text
        );
        // Kein Text: Es gäbe keine Kopie
        schrieb(&a, "t1", "src/binaer.c", "x", Some(true));
        std::fs::write(a.proj.join("src/binaer.c"), [0xff, 0xfe]).expect("schreiben");
        let r = ruf("src/binaer.c").await;
        assert!(
            r.fehler && r.text.contains("no copy could be kept"),
            "{}",
            r.text
        );
        assert!(a.proj.join("src/binaer.c").is_file());
        assert_eq!(geloescht(&a).len(), 2, "es blieb bei zwei Löschungen");

        // Ohne Sitzung und nach dem Ende des Schritts
        assert!(
            rufen(&c, LOESCHEN, None, json!({ "path": "src/a.c" }))
                .await
                .fehler
        );
        schrieb(&a, "t1", "src/spaet.c", "int s;\n", Some(true));
        a.tm(validieren);
        let r = ruf("src/spaet.c").await;
        assert!(r.fehler && r.text.contains("VALIDATING"), "{}", r.text);
        assert!(a.proj.join("src/spaet.c").is_file());
    });
}

/// Über einen Link wird nichts gelöscht, weder der Link selbst noch sein Ziel.
#[cfg(unix)]
#[test]
fn links_bleiben() {
    use std::os::unix::fs::symlink;
    laufzeit().block_on(async {
        let a = aufbau("loeschen-links", |_| RealFs);
        let _dienst = a
            .bridge
            .dateiwerkzeuge_fuer(std::slice::from_ref(&a.sitzung));
        let c = client_von(ERWEITERUNG).await;
        let fremd = a.proj.with_file_name("fremd");
        std::fs::create_dir(&fremd).expect("mkdir");
        std::fs::write(fremd.join("x.c"), "int x;\n").expect("fremd");
        for rel in ["src/link.c", "ordner/x.c", "src/hart.c"] {
            schrieb(&a, "t1", rel, "int m;\n", Some(true));
        }
        std::fs::remove_file(a.proj.join("src/link.c")).expect("rm");
        symlink(fremd.join("x.c"), a.proj.join("src/link.c")).expect("Link");
        std::fs::remove_dir_all(a.proj.join("ordner")).expect("rm");
        symlink(&fremd, a.proj.join("ordner")).expect("Link");
        std::fs::remove_file(a.proj.join("src/hart.c")).expect("rm");
        std::fs::hard_link(fremd.join("x.c"), a.proj.join("src/hart.c")).expect("Link");
        for pfad in ["src/link.c", "ordner/x.c", "src/hart.c"] {
            let r = rufen(&c, LOESCHEN, Some(&a.sitzung), json!({ "path": pfad })).await;
            assert!(r.fehler, "{pfad}: {}", r.text);
            assert!(
                std::fs::symlink_metadata(a.proj.join(pfad)).is_ok(),
                "{pfad}"
            );
        }
        assert!(fremd.join("x.c").is_file());
        assert!(geloescht(&a).is_empty());
    });
}

/// Der Auftrag zählt, nicht der Schritt: Ein späterer Schritt löscht, was ein früherer anlegte. Was
/// beim Anlegen des Auftrags schon dalag oder zu einem anderen Auftrag gehört, bleibt.
#[test]
fn eigen_ist_was_derselbe_auftrag_anlegte() {
    laufzeit().block_on(async {
        let a = aufbau("loeschen-auftrag", |_| RealFs);
        a.tm(|tm| {
            bis_running(tm, "fremd");
            for id in ["t1.schritt-s1", "t1.schritt-s2"] {
                tm.create(id, "Schritt", Some("t1"), &[], &Principal::System)
                    .expect("Schritt");
            }
        });
        ereignis(
            &a,
            "t1",
            EREIGNIS_PROJEKT,
            json!({ "ordner": a.proj.to_string_lossy(), "name": "p",
                    "dateien": ["src/a.c", "src/b.c"], "arbeitsbereich": null }),
        );
        let _dienst = a
            .bridge
            .dateiwerkzeuge_fuer(std::slice::from_ref(&a.sitzung));
        let c = client_von(ERWEITERUNG).await;
        schrieb(&a, "t1.schritt-s1", "src/von_s1.c", "int s1;\n", Some(true));
        schrieb(&a, "fremd", "src/anderer.c", "int f;\n", Some(true));
        // Laut Aufruf neu, laut Ausgangsstand nicht: Der Ausgangsstand gilt
        schrieb(&a, "t1.schritt-s2", "src/b.c", "int b;\n", Some(true));
        for (pfad, weg) in [
            ("src/von_s1.c", true),
            ("src/anderer.c", false),
            ("src/b.c", false),
        ] {
            let r = rufen(&c, LOESCHEN, Some(&a.sitzung), json!({ "path": pfad })).await;
            assert_eq!(!r.fehler, weg, "{pfad}: {}", r.text);
            assert_eq!(!a.proj.join(pfad).exists(), weg, "{pfad}");
        }
    });
}

/// Der Inspector vor dem Werkzeug: nur mit Regel, nur in `RUNNING`, nur im Arbeitsordner, nie in
/// gesperrten Ordnern und nie mit einer Frage an den Menschen.
#[test]
fn inspector_sperrt_vor_dem_werkzeug() {
    laufzeit().block_on(async {
        let ohne = gemeinsam::aufbau(FakeFs::default());
        let r = anfrage("1", LOESCHEN_VOLL, json!({ "path": "src/a.c" }));
        assert!(!erlaubt(&pruefen(&ohne.bridge, "s1", &[r]).await[0]));

        let toml = format!(
            "{}\n[[rule]]\nid = \"loeschen\"\neffect = \"allow\"\ncategories = [\"mcp\"]\n\
             tools = [\"{LOESCHEN_VOLL}\"]\n\n\
             [[rule]]\nid = \"fragen\"\neffect = \"require_approval\"\ncategories = [\"write\"]\n\
             paths = ['{}']\n",
            gemeinsam::regeln(),
            gemeinsam::unter("frage")
        );
        let a = gemeinsam::aufbau_mit(FakeFs::default(), &toml);
        let faelle = [
            (json!({ "path": "src/a.c" }), None),
            (json!({ "path": gemeinsam::unter("src/a.c") }), None),
            (json!({ "path": ".git/config" }), Some("git-write-deny")),
            (json!({ "path": "secrets/x" }), Some("secrets-deny")),
            (
                json!({ "path": "frage/x.c" }),
                Some(GRUND_LOESCHEN_OHNE_FRAGE),
            ),
            (json!({ "path": "../x.c" }), Some(GRUND_LOESCHEN_AUSSERHALB)),
            (
                json!({ "path": "src/../../x.c" }),
                Some(GRUND_LOESCHEN_AUSSERHALB),
            ),
            (json!({ "path": "/etc/hosts" }), None),
            (
                json!({ "path": r"C:\Windows\x" }),
                Some(GRUND_LOESCHEN_AUSSERHALB),
            ),
            (json!({ "path": "." }), Some(GRUND_LOESCHEN_AUSSERHALB)),
            (json!({ "path": "" }), Some(GRUND_LOESCHEN_AUSSERHALB)),
            (json!({ "path": 1 }), Some("path")),
            (json!({}), Some("path")),
        ];
        for (args, grund) in faelle {
            let e = pruefen(
                &a.bridge,
                "s1",
                &[anfrage("1", LOESCHEN_VOLL, args.clone())],
            )
            .await;
            assert_eq!(erlaubt(&e[0]), grund.is_none(), "{args}: {}", e[0].reason);
            assert!(
                e[0].reason.contains(grund.unwrap_or("")),
                "{args}: {}",
                e[0].reason
            );
        }
        let entscheidungen: Vec<Value> = a
            .bridge
            .mit_ablage(|ab| ab.tm().store().task_events("t1").expect("events"))
            .expect("ablage")
            .into_iter()
            .filter(|e| e.kind == "policy.decision")
            .map(|e| e.payload_value().expect("payload"))
            .collect();
        assert!(entscheidungen
            .iter()
            .all(|p| p["decision"]["effect"] != "require_approval"));
        // Ein Pfad mit führendem Schrägstrich gehört zum Projekt, wie bei den Lesewerkzeugen
        let hosts = gemeinsam::unter("etc/hosts");
        assert!(entscheidungen
            .iter()
            .any(|p| p["action"]["path"] == hosts.as_str()));

        // Außerhalb von RUNNING
        a.bridge
            .mit_ablage(|ab| validieren(ab.tm()))
            .expect("ablage");
        let r = anfrage("9", LOESCHEN_VOLL, json!({ "path": "src/a.c" }));
        let e = pruefen(&a.bridge, "s1", &[r]).await;
        assert!(!erlaubt(&e[0]));
        assert_eq!(e[0].reason, GRUND_LOESCHEN);
    });
}

/// Was die Sandbox nicht annimmt, nennt `build` mit Namen und Ausweg, und es kostet keinen Lauf.
#[test]
fn bauen_nennt_ursache_und_ausweg() {
    laufzeit().block_on(async {
        let a = aufbau("hindernis", |_| RealFs);
        let b = a.broker();
        a.plan(&b, &a.proj, rezept(&["src/*.c", "include/*.h"]), 5, true);
        let _dienst = a.pruefung(b);
        let c = client().await;
        let bau = || bauen(&c, Some(&a.sitzung), json!({ "recipe": "lib" }));
        schreiben(&a.proj, "src/leer.c", "");
        let r = bau().await;
        assert!(r.fehler, "{}", r.text);
        for teil in [
            "empty files cannot be built: src/leer.c",
            LOESCHEN_VOLL,
            "No check run was used",
        ] {
            assert!(r.text.contains(teil), "{teil:?} fehlt in: {}", r.text);
        }
        std::fs::remove_file(a.proj.join("src/leer.c")).expect("rm");
        assert!(bau().await.text.starts_with("PASS"));
    });
}

const MAL_C: &str = "#include \"mal.h\"\nint mal(int a, int b) { return a * b; }\n";
const MAL_H: &str = "int mal(int a, int b);\n";
const TEST_C: &str = "#include \"mal.h\"\nint main(void) { return mal(2, 3) == 6 ? 0 : 1; }\n";

fn aufruf(werkzeug: &str, argumente: Value) -> Chat {
    Chat {
        werkzeug: Some((werkzeug.to_owned(), argumente)),
        ..Chat::default()
    }
}

/// Der Fall aus der Praxisprobe: ein zweites Hauptprogramm in `src`, geleert, Bau verweigert. Jetzt
/// löscht das Modell es und wird fertig; der Bericht nennt die Datei und ihre Kopie.
#[test]
fn auftrag_wird_nach_dem_loeschen_fertig() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let w = Werkstatt::neu(server.port);
    let bau = aufruf("proxy_verify__build", json!({ "recipe": "programm" }));
    server.aendern(|k| {
        k.folge = [
            w.w("src/mal.h", MAL_H),
            w.w("src/mal.c", MAL_C),
            w.w("tests/test_mal.c", TEST_C),
            w.w("src/main.c", "int main(void) { return 0; }\n"),
            bau.clone(),
            w.w("src/main.c", ""),
            bau.clone(),
            aufruf(LOESCHEN_VOLL, json!({ "path": "app/main.c" })),
            aufruf(LOESCHEN_VOLL, json!({ "path": "src/main.c" })),
            bau.clone(),
            text("Added mal() with a test."),
        ]
        .into()
    });
    let (code, bericht, gespraech) = w.auftrag(&ALLES_JA);
    let alles: String = chat_anfragen(&server).iter().flat_map(texte).collect();
    for teil in [
        "app/main.c and src/main.c have the same file name",
        "empty files cannot be built: src/main.c",
        "Not deleted: app/main.c was not created by you in this task",
        "Deleted src/main.c.",
        "Project layout: app/ holds the main program",
    ] {
        assert!(alles.contains(teil), "{teil:?} fehlt in: {alles}");
    }
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    assert!(w.proj.join("app").join("main.c").is_file());
    assert!(!w.proj.join("src").join("main.c").exists());
    assert!(
        bericht.contains("Ergebnis: fertig und geprüft"),
        "{bericht}"
    );
    let sha = w.ereignisse(EREIGNIS_GELOESCHT)[0]["sha256"].clone();
    let sha = sha.as_str().expect("sha");
    assert!(
        bericht.contains(&format!(
            "## Vom Modell angelegt und wieder gelöscht\n\n- src/main.c (Kopie: artefakte/{sha})\n"
        )),
        "{bericht}"
    );
    assert!(!bericht.contains("src/main.c (neu)"), "{bericht}");
    assert!(w.db.with_file_name(artefakte::ORDNER).join(sha).is_file());
}
