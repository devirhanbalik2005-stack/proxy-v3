//! AP 4.K-a, K-V3 (Spezifikation `ap4/AP4_4K_A_SPEZIFIKATION_MESSFAEHIGKEIT.md`, ADR-028): die
//! Befehle, die eine Messung nur über die Befehlszeile einrichten.
//!
//! - KK-3.3 (Testbroker; mit echtem Broker: `e2e_messbefehle.rs`, nur Windows): `store anlegen` →
//!   `broker einrichten` → `aufgabe anlegen` → `plan vorlegen --vorlage` → `plan freigeben`.
//! - AK-10: `broker einrichten` bei vorhandenem Journal oder verknüpftem Event Store.
//! - AK-11: falsche, fehlende oder zu späte Bestätigung.
//! - AK-12: `store anlegen` auf vorhandene Datei, Link oder fremd beschreibbaren Ordner.
//! - KK-3.4: `kennzahlen` gleich den Ereignissen; fehlende Angaben gezählt, nicht geschätzt.
//!
//! Kein Modell, kein Zug.

mod gemeinsam;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gemeinsam::ablaufhilfe::Leihquelle;
use gemeinsam::bestaetigung::{bestaetigen, ganzer_hash, rufen_mit_mensch};
use gemeinsam::pruefaufbau::{info, real, rezept, schreiben};
use gemeinsam::zughilfe::{json_von, pfad, rufen, rufen_mit};
use proxy_sandbox::abgleich::{anker_lesen, BROKER_AUFGABE};
use proxy_sandbox::testbroker::TestBroker;
use proxy_tasks::{ApprovalStatus, Principal, TaskManager, TaskState, TransitionInput};
use serde_json::{json, Value};

struct Aufbau {
    _ordner: tempfile::TempDir,
    wurzel: PathBuf,
    db: String,
    quelle: Leihquelle,
}

fn leer() -> Leihquelle {
    let mut b = TestBroker::neu(None);
    b.mit_gcc();
    Leihquelle {
        heim: Arc::new(Mutex::new(Some(b))),
        starts: AtomicUsize::new(0),
    }
}

impl Aufbau {
    /// Ein leerer Ordner, ein Broker ohne Journal; der Event Store fehlt noch.
    fn neu() -> Aufbau {
        let ordner = tempfile::tempdir().expect("tempdir");
        let wurzel = real(ordner.path());
        Aufbau {
            _ordner: ordner,
            db: pfad(&wurzel.join("events.db")),
            wurzel,
            quelle: leer(),
        }
    }

    fn mit_store() -> Aufbau {
        let a = Aufbau::neu();
        let (code, out, err) = rufen(&["store", "anlegen", "--db", &a.db]);
        assert_eq!(code, 0, "{err}\n{out}");
        a
    }

    fn tm<T>(&self, f: impl FnOnce(&mut TaskManager) -> T) -> T {
        let mut ablage =
            proxy_sandbox::ablage::oeffnen(Path::new(&self.db)).expect("ablage oeffnen");
        f(ablage.tm())
    }

    fn broker_args(&self, wort: &str, db: &str, extra: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = ["broker", wort, "--db", db, "--broker"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        v.push(pfad(&self.wurzel.join("broker.exe")));
        v.push("--broker-konfig".into());
        v.push(pfad(&self.wurzel.join("broker.conf")));
        v.extend(extra.iter().map(|s| (*s).to_owned()));
        v
    }

    fn einrichten(
        &self,
        extra: &[&str],
        antwort: impl FnMut(&str) -> Option<String>,
    ) -> (i32, String, String) {
        let mut e = vec!["--von", "alice", "--grund", "K2 Vorpruefung"];
        e.extend_from_slice(extra);
        rufen_mit_mensch(
            &self.broker_args("einrichten", &self.db, &e),
            &self.quelle,
            antwort,
        )
    }

    fn zeigen(&self) -> Value {
        let a = self.broker_args("zeigen", &self.db, &[]);
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        let (code, out, err) = rufen_mit(&a, &self.quelle);
        assert_eq!(code, 0, "{err}\n{out}");
        json_von(&out)
    }

    fn journal(&self) -> Vec<String> {
        let h = self.quelle.heim.lock().expect("heim");
        h.as_ref().expect("Broker zurueck").zeilen.clone()
    }

    fn starts(&self) -> usize {
        self.quelle.starts.load(Ordering::SeqCst)
    }

    /// Freigaben am Broker-Task (Status in Reihenfolge).
    fn broker_freigaben(&self) -> Vec<ApprovalStatus> {
        self.tm(|tm| {
            (1..)
                .map_while(|id| tm.approval(id).ok())
                .filter(|a| a.task_id == BROKER_AUFGABE)
                .map(|a| a.status)
                .collect()
        })
    }

    fn aufgabe(&self, id: &str) -> Value {
        let auftrag = self.wurzel.join("auftrag.txt");
        std::fs::write(&auftrag, "Fix the bug.").expect("auftrag");
        let (code, out, err) = rufen(&[
            "aufgabe",
            "anlegen",
            "--db",
            &self.db,
            "--task",
            id,
            "--titel",
            "Fix",
            "--auftrag-datei",
            &pfad(&auftrag),
            "--von",
            "alice",
        ]);
        assert_eq!(code, 0, "{err}\n{out}");
        json_von(&out)
    }

    fn vorlage(&self, extra: Value) -> String {
        let proj = self.wurzel.join("proj");
        schreiben(&proj, "src/a.c", "int a(void){return 1;}\n");
        let mut v = json!({ "version": 1, "projekt": "clib", "arbeitsordner": pfad(&proj),
                            "rezepte": [rezept(&["src/*.c"])] });
        for (k, w) in extra.as_object().expect("objekt") {
            v[k] = w.clone();
        }
        let p = self.wurzel.join("vorlage.json");
        std::fs::write(&p, v.to_string()).expect("vorlage");
        pfad(&p)
    }

    fn vorlegen(&self, task: &str, extra: &[&str]) -> (i32, String, String) {
        let mut v = vec!["plan", "vorlegen", "--db", &self.db, "--task", task];
        v.extend_from_slice(extra);
        rufen_mit(&v, &self.quelle)
    }
}

// ---------------------------------------------------------------------------------------------
// AK-12

/// AK-12: neu nur, wo nichts ist; eine vorhandene Datei bleibt Byte für Byte gleich, daneben entsteht
/// nichts.
#[test]
fn ak_12_store_anlegen_ersetzt_nichts() {
    let a = Aufbau::mit_store();
    let (code, out, _) = rufen(&["pruefen", "--db", &a.db]);
    assert_eq!(code, 0, "{out}");
    let ablehnen = |a: &Aufbau, teil: &str| {
        let vorher = inhalt(&a.wurzel);
        let (code, out, err) = rufen(&["store", "anlegen", "--db", &a.db]);
        assert_eq!(code, 1, "{out}");
        assert!(err.contains(teil), "{err}");
        assert_eq!(inhalt(&a.wurzel), vorher, "nichts veraendert");
    };
    ablehnen(&a, "gibt es schon");
    // eine Datei, die kein Event Store ist, und jede Begleitdatei
    for name in ["events.db", "events.db-wal", "events.db-shm"] {
        let a = Aufbau::neu();
        std::fs::write(a.wurzel.join(name), "fremd").expect("schreiben");
        ablehnen(&a, "gibt es schon");
    }
    // Ordner statt Datei; Ordner fehlt
    let a = Aufbau::neu();
    std::fs::create_dir(a.wurzel.join("events.db")).expect("mkdir");
    ablehnen(&a, "gibt es schon");
    let (code, _, err) = rufen(&[
        "store",
        "anlegen",
        "--db",
        &pfad(&a.wurzel.join("fehlt").join("events.db")),
    ]);
    assert_eq!(code, 1, "{err}");
    assert!(!a.wurzel.join("fehlt").exists());
    // ohne --db oder mit fremder Option
    assert_eq!(rufen(&["store", "anlegen"]).0, 1);
    assert_eq!(
        rufen(&["store", "anlegen", "--db", &a.db, "--neu", "ja"]).0,
        1
    );
}

/// Name und Inhalt aller Einträge eines Ordners (Ordner ohne Inhalt).
fn inhalt(ordner: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    let mut v: Vec<_> = std::fs::read_dir(ordner)
        .expect("ordner")
        .map(|e| {
            let e = e.expect("eintrag");
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read(e.path()).ok(),
            )
        })
        .collect();
    v.sort();
    v
}

/// AK-12: Link (auch ein toter), Ordner über einen Link und für andere beschreibbarer Ordner.
#[cfg(unix)]
#[test]
fn ak_12_store_anlegen_links_und_rechte() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let a = Aufbau::neu();
    let ziel = a.wurzel.join("ziel.db");
    symlink(&ziel, &a.db).expect("toter Link");
    let (code, _, err) = rufen(&["store", "anlegen", "--db", &a.db]);
    assert_eq!(code, 1, "{err}");
    assert!(!ziel.exists(), "dem Link nicht gefolgt");
    assert_eq!(inhalt(&a.wurzel).len(), 1, "nichts angelegt");

    let a = Aufbau::neu();
    let echt = a.wurzel.join("echt");
    std::fs::create_dir(&echt).expect("mkdir");
    std::fs::set_permissions(&echt, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    symlink(&echt, a.wurzel.join("link")).expect("ln");
    let (code, _, err) = rufen(&[
        "store",
        "anlegen",
        "--db",
        &pfad(&a.wurzel.join("link").join("events.db")),
    ]);
    assert_eq!(code, 1, "{err}");
    assert!(inhalt(&echt).is_empty());

    for m in [0o770, 0o707, 0o777] {
        std::fs::set_permissions(&echt, std::fs::Permissions::from_mode(m)).expect("chmod");
        let (code, _, err) = rufen(&["store", "anlegen", "--db", &pfad(&echt.join("events.db"))]);
        assert_eq!(code, 1, "{m:o}: {err}");
        assert!(err.contains("Rechte"), "{err}");
        assert!(inhalt(&echt).is_empty(), "{m:o}");
    }
}

// ---------------------------------------------------------------------------------------------
// KK-3.3 mit dem Testbroker, AK-10, AK-11

/// KK-3.3 (Testbroker): vom leeren Ordner bis zum freigegebenen Prüfplan nur über Befehle.
#[test]
fn kk_3_3_einrichten_nur_ueber_befehle() {
    let a = Aufbau::mit_store();
    let z = a.zeigen();
    assert_eq!(z["lage"], "ohne_journal", "{z}");
    let hinweis = z["naechster_schritt"].as_str().expect("hinweis");
    assert!(hinweis.contains("broker einrichten"), "{hinweis}");
    assert!(a.journal().is_empty());

    let mut frage = String::new();
    let (code, out, err) = a.einrichten(&[], |f| {
        frage = f.to_owned();
        bestaetigen(f)
    });
    assert_eq!(code, 0, "{err}\n{out}");
    assert!(frage.contains("K2 Vorpruefung"), "{frage}");
    assert!(frage.contains("alice"), "{frage}");
    let e = json_von(&out);
    assert_eq!(e["lage"], "bereit", "{e}");
    assert_eq!(e["von"], "alice");
    assert_eq!(a.broker_freigaben(), [ApprovalStatus::Consumed]);
    let entschieden = a.tm(|tm| tm.approval(1).expect("a").decided_by);
    assert_eq!(entschieden.as_deref(), Some("user:alice"));
    assert!(a.journal()[0].contains("genesis"), "{:?}", a.journal());
    assert!(a.tm(|tm| anker_lesen(tm).expect("anker")).is_some());
    assert_eq!(a.zeigen()["lage"], "bereit");

    // Vorlage: Ablaufzeit und Broker-Bindung füllt der Befehl vom laufenden Broker
    a.aufgabe("wf");
    let vorlage = a.vorlage(json!({ "max_laeufe": 3, "gueltigkeit_minuten": 60 }));
    let vor = a.tm(|tm| tm.store().now_ms());
    let broker = pfad(&a.wurzel.join("broker.exe"));
    let konfig = pfad(&a.wurzel.join("broker.conf"));
    let mit = ["--broker", broker.as_str(), "--broker-konfig", &konfig];
    let mut extra = vec!["--vorlage", vorlage.as_str()];
    extra.extend(mit);
    let (code, out, err) = a.vorlegen("wf", &extra);
    assert_eq!(code, 0, "{err}\n{out}");
    let nach = a.tm(|tm| tm.store().now_ms());
    let e = json_von(&out);
    assert_eq!(e["status"], "PENDING", "{e}");
    assert_eq!(e["max_laeufe"], 3);
    let bis = e["gueltig_bis_ms"].as_i64().expect("bis");
    assert!((vor + 3_600_000..=nach + 3_600_000).contains(&bis), "{bis}");
    let plan: Value =
        serde_json::from_str(e["kanonisch"].as_str().expect("kanonisch")).expect("json");
    assert_eq!(plan["broker"]["version"], info().version.as_str());
    assert_eq!(
        plan["broker"]["konfig_sha256"],
        info().konfig_sha256.as_str()
    );
    let sha = e["sha256"].as_str().expect("sha").to_owned();
    let (code, out, err) = rufen(&[
        "plan",
        "freigeben",
        "--db",
        &a.db,
        "--task",
        "wf",
        "--sha256",
        &sha,
        "--von",
        "alice",
    ]);
    assert_eq!(code, 0, "{err}\n{out}");
}

/// F-K6: genau eine Quelle des Plans, die Vorlage nur mit Broker; ohne Aufgabe startet kein Broker,
/// und eine ungültige Vorlage legt nichts vor.
#[test]
fn vorlage_nur_mit_broker_und_gueltig() {
    let a = Aufbau::mit_store();
    assert_eq!(a.einrichten(&[], ganzer_hash).0, 0);
    a.aufgabe("wf");
    let starts = a.starts();
    let v = a.vorlage(json!({}));
    let broker = [
        "--broker",
        "/b/broker.exe",
        "--broker-konfig",
        "/b/broker.conf",
    ];
    let faelle: [Vec<&str>; 5] = [
        vec![],
        vec!["--vorlage", &v],
        vec!["--vorlage", &v, "--broker", "/b/broker.exe"],
        [
            vec!["--vorlage", v.as_str(), "--plan", v.as_str()],
            broker.to_vec(),
        ]
        .concat(),
        [vec!["--plan", v.as_str()], broker.to_vec()].concat(),
    ];
    for f in &faelle {
        let (code, out, err) = a.vorlegen("wf", f);
        assert_eq!(code, 1, "{f:?}: {out}");
        assert!(
            err.contains("--vorlage") || err.contains("--broker"),
            "{err}"
        );
    }
    let mut gut = vec!["--vorlage", v.as_str()];
    gut.extend(broker);
    let (code, _, err) = a.vorlegen("fehlt", &gut);
    assert_eq!(code, 1, "{err}");
    // unbekanntes Feld (eine Vorlage bindet keinen Broker), kaputtes JSON
    a.vorlage(json!({ "gueltig_bis_ms": 1 }));
    assert_eq!(a.vorlegen("wf", &gut).0, 1);
    assert_eq!(a.starts(), starts, "bis hier startet kein Broker");
    // Inhalt ungültig: erst mit dem Broker geprüft, nichts vorgelegt
    a.vorlage(json!({ "gueltigkeit_minuten": 1441 }));
    let (code, _, err) = a.vorlegen("wf", &gut);
    assert_eq!(code, 1);
    assert!(err.contains("gueltigkeit_minuten"), "{err}");
    a.vorlage(json!({ "max_laeufe": 9 }));
    assert_eq!(a.vorlegen("wf", &gut).0, 1);
    assert!(a.tm(|tm| tm.check_plan("wf").expect("plan")).is_none());
}

/// AK-10: verknüpfter Event Store (kein Broker startet, Journal gleich) und Broker mit fremdem Journal.
#[test]
fn ak_10_nur_das_erste_journal() {
    let a = Aufbau::mit_store();
    assert_eq!(a.einrichten(&[], bestaetigen).0, 0);
    let (journal, starts) = (a.journal(), a.starts());
    let mut gefragt = false;
    let (code, out, err) = a.einrichten(&[], |f| {
        gefragt = true;
        bestaetigen(f)
    });
    assert_eq!(code, 1, "{out}");
    assert!(err.contains("already belongs to a sandbox broker"), "{err}");
    assert!(!gefragt, "keine Frage");
    assert_eq!(a.starts(), starts, "kein Broker gestartet");
    assert_eq!(a.journal(), journal, "Journal unveraendert");
    assert_eq!(a.broker_freigaben(), [ApprovalStatus::Consumed]);

    // zweiter Event Store, derselbe Broker (Journal vorhanden)
    let zweiter = pfad(&a.wurzel.join("zweiter.db"));
    assert_eq!(rufen(&["store", "anlegen", "--db", &zweiter]).0, 0);
    let b = Aufbau { db: zweiter, ..a };
    let (code, out, err) = b.einrichten(&[], |f| {
        gefragt = true;
        bestaetigen(f)
    });
    assert_eq!(code, 1, "{out}");
    assert!(err.contains("already has a journal"), "{err}");
    assert!(!gefragt, "keine Frage");
    assert_eq!(b.journal(), journal, "Journal unveraendert");
    assert!(b.broker_freigaben().is_empty());
    assert!(b.tm(|tm| anker_lesen(tm).expect("anker")).is_none());
}

/// AK-11: falsche, fehlende und zu späte Bestätigung: Freigabe zurückgezogen, nichts angelegt; ohne
/// `--von` oder ohne Standardeingabe startet kein Broker. Danach gelingt es.
#[test]
fn ak_11_ohne_gueltige_bestaetigung() {
    let a = Aufbau::mit_store();
    let versuch = |extra: &[&str], f: &mut dyn FnMut(&str) -> Option<String>, teil: &str| {
        let (code, out, err) = a.einrichten(extra, f);
        assert_eq!(code, 1, "{out}");
        assert!(err.contains(teil), "{err}");
        assert!(err.contains("nothing created"), "{err}");
        assert!(a.journal().is_empty(), "kein Journal");
        assert!(a.tm(|tm| anker_lesen(tm).expect("anker")).is_none());
    };
    let falsch = "the confirmation does not match";
    versuch(&[], &mut |_| Some("0123456789abcdef".into()), falsch);
    versuch(&[], &mut |f| Some(bestaetigen(f)?[..15].to_owned()), falsch);
    versuch(&[], &mut |_| Some("yes".into()), falsch);
    versuch(&[], &mut |_| None, falsch);
    versuch(
        &["--frist-s", "1"],
        &mut |f| {
            std::thread::sleep(Duration::from_millis(1_200));
            bestaetigen(f)
        },
        "the time for the confirmation has passed",
    );
    assert_eq!(a.broker_freigaben(), [ApprovalStatus::Cancelled; 5]);
    let starts = a.starts();
    // ohne --von, ohne Standardeingabe, falsche Frist
    let ohne_von = a.broker_args("einrichten", &a.db, &["--grund", "x"]);
    let (code, _, err) = rufen_mit_mensch(&ohne_von, &a.quelle, bestaetigen);
    assert_eq!(code, 1);
    assert!(err.contains("--von is required"), "{err}");
    let ohne_eingabe = a.broker_args("einrichten", &a.db, &["--von", "alice", "--grund", "x"]);
    let v: Vec<&str> = ohne_eingabe.iter().map(String::as_str).collect();
    let (code, _, err) = rufen_mit(&v, &a.quelle);
    assert_eq!(code, 1);
    assert!(err.contains("standard input"), "{err}");
    assert_eq!(a.einrichten(&["--frist-s", "0"], bestaetigen).0, 1);
    assert_eq!(a.starts(), starts, "kein Broker gestartet");
    assert_eq!(a.einrichten(&[], bestaetigen).0, 0);
}

// ---------------------------------------------------------------------------------------------
// KK-3.4

/// K-V4: Lesende Befehle warten nicht auf einen Schreiber und ändern nichts (F-K9: `kennzahlen`
/// während eines Zuges). Hier hält ein anderer Prozess die Schreibsperre die ganze Zeit.
#[test]
fn lesende_befehle_neben_einem_schreiber() {
    let a = Aufbau::mit_store();
    a.tm(|tm| {
        tm.create("wf", "wf", None, &[], &Principal::System)
            .expect("create")
    });
    let schreiber = rusqlite::Connection::open(&a.db).expect("db");
    schreiber.execute_batch("BEGIN IMMEDIATE").expect("sperre");
    let ordner = a.wurzel.to_str().expect("utf-8").to_owned();
    for args in [
        &["kennzahlen", "--task", "wf"][..],
        &["aufgabe", "zeigen", "--task", "wf"],
        &["sitzungen"],
        &["pruefen"],
        &["wissen", "zeigen", "--arbeitsordner", &ordner],
    ] {
        let mut alle = args.to_vec();
        alle.extend(["--db", &a.db]);
        let (code, _, err) = rufen(&alle);
        assert_eq!(code, 0, "{args:?}: {err}");
    }
    schreiber.execute_batch("ROLLBACK").expect("ende");
}

/// KK-3.4: Summen über Aufgabe, Schritte und Prüf-Tasks gleich den Ereignissen; fehlende Tokens und
/// Dauern gezählt, eine andere Aufgabe zählt nicht mit, der Befehl ändert nichts.
#[test]
fn kk_3_4_kennzahlen_gleich_den_ereignissen() {
    let a = Aufbau::mit_store();
    let sys = Principal::System;
    a.tm(|tm| {
        for (id, eltern) in [
            ("wf", None),
            ("wf.schritt-s1", Some("wf")),
            ("wf.pruef-1", Some("wf")),
            ("anderer", None),
        ] {
            tm.create(id, id, eltern, &[], &sys).expect("create");
        }
        let mut auf = |task: &str, p: Value| {
            tm.record_goose(task, "goose.modell_aufruf", p, &sys)
                .expect("ereignis");
        };
        let p = |server: &str, ein: Value, aus: Value, dauer: Value, ergebnis: &str| {
            json!({ "profil": "tief", "server": server, "stufe": "S2", "eingabe_tokens": ein,
                    "ausgabe_tokens": aus, "dauer_ms": dauer, "ergebnis": ergebnis })
        };
        auf("wf", p("k1", json!(100), json!(10), json!(1_000), "ok"));
        auf(
            "wf.schritt-s1",
            p("k1", json!(200), json!(20), json!(2_000), "ok"),
        );
        auf(
            "wf.schritt-s1",
            p("k1", json!(300), Value::Null, json!(500), "ok"),
        );
        auf(
            "wf.schritt-s1",
            p("s1", Value::Null, Value::Null, Value::Null, "abgebrochen"),
        );
        auf(
            "wf.schritt-s1",
            json!({ "profil": "tief", "server": "k1", "ergebnis": "kein_slot" }),
        );
        auf(
            "anderer",
            p("k1", json!(9_999), json!(9_999), json!(9_999), "ok"),
        );
        for (phase, ausgang) in [("beginn", None), ("ende", Some("grenze")), ("beginn", None)] {
            let mut z = json!({ "phase": phase, "session_id": "s", "zugart": "schritt" });
            if let Some(x) = ausgang {
                z["ausgang"] = json!(x);
            }
            tm.record_goose("wf.schritt-s1", "goose.zug", z, &sys)
                .expect("zug");
        }
        for e in ["ANGEHALTEN", "PASS"] {
            tm.record_goose(
                "wf.schritt-s1",
                "goose.stop_gate",
                json!({ "ergebnis": e }),
                &sys,
            )
            .expect("tor");
        }
        tm.record_goose(
            "wf.schritt-s1",
            "goose.verdichtung",
            json!({ "nr": 1 }),
            &sys,
        )
        .expect("verdichtung");
        tm.transition("wf", TaskState::Cancelled, TransitionInput::default(), &sys)
            .expect("ende");
    });
    let vorher = a.tm(|tm| tm.store().events().expect("e").len());
    let (code, out, err) = rufen(&["kennzahlen", "--db", &a.db, "--task", "wf"]);
    assert_eq!(code, 0, "{err}");
    let k = json_von(&out);
    let m = &k["modellaufrufe"];
    assert_eq!(m["gesamt"], 4, "{k}");
    assert_eq!(m["je_ergebnis"], json!({ "abgebrochen": 1, "ok": 3 }));
    assert_eq!(m["ohne_slot"], 1);
    assert_eq!(m["eingabe_tokens"], 600);
    assert_eq!(m["ausgabe_tokens"], 30);
    assert_eq!(m["ohne_eingabe_tokens"], 1);
    assert_eq!(m["ohne_ausgabe_tokens"], 2);
    assert_eq!(m["modellzeit_ms"], 3_500);
    assert_eq!(m["ohne_dauer"], 1);
    let je = k["je_server"].as_array().expect("je_server");
    assert_eq!(je.len(), 2, "{k}");
    assert_eq!(je[0]["server"], "k1");
    assert_eq!(je[0]["gesamt"], 3);
    assert_eq!(k["zuege"]["begonnen"], 2);
    assert_eq!(k["zuege"]["je_ausgang"], json!({ "grenze": 1 }));
    assert_eq!(k["zuege"]["ohne_ende"], 1);
    assert_eq!(
        k["stop_gate"],
        json!({ "entscheidungen": 2, "letzte": "PASS" })
    );
    assert_eq!(k["verdichtungen"], 1);
    assert_eq!(k["zustand"], "CANCELLED");
    assert_eq!(k["ausgang"], "abgebrochen");
    assert_eq!(k["ohne_pruefplan"], false);
    assert_eq!(k["prueflaeufe"]["gezogen"], 0);
    // Nur gezogene Prüfläufe zählen; den offenen Lauf prüft tests/steuerung.rs (KK-4.3).
    assert_eq!(k["prueflaeufe"]["offen"], 0, "{k}");
    let aufgaben = k["aufgaben"].as_array().expect("aufgaben");
    assert_eq!(aufgaben.len(), 3);
    assert_eq!(aufgaben[0]["task_id"], "wf", "{k}");
    assert_eq!(aufgaben[2]["task_id"], "wf.schritt-s1", "{k}");
    assert_eq!(aufgaben[2]["modellaufrufe"], 3);
    assert!(
        k["erstes_ereignis_ms"].as_i64() <= k["letztes_ereignis_ms"].as_i64(),
        "{k}"
    );
    assert_eq!(a.tm(|tm| tm.store().events().expect("e").len()), vorher);
    // unbekannte Aufgabe
    assert_eq!(rufen(&["kennzahlen", "--db", &a.db, "--task", "x"]).0, 1);
}
