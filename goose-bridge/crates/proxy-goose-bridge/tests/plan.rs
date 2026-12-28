//! AP 4.G, G-V4 (D-G6): Prüfplan per Befehl vorlegen, freigeben, ablehnen. RM-6: Freigabe mit
//! falschem Hash, nach einer Planänderung, nach Ablauf oder doppelt wird abgelehnt.

mod gemeinsam;

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gemeinsam::pruefaufbau::{info, rezept};
use proxy_goose_bridge::cli::run;
use proxy_sandbox::prueflauf::freigegebener_plan;
use proxy_sandbox::pruefplan::{BrokerBindung, Pruefplan};
use proxy_store::Store;
use proxy_tasks::TaskManager;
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

fn jetzt_ms() -> i64 {
    let d = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("Uhr nach 1970");
    i64::try_from(d.as_millis()).expect("ms")
}

struct Aufbau {
    ordner: tempfile::TempDir,
    db: String,
}

impl Aufbau {
    fn neu() -> Aufbau {
        let ordner = tempfile::tempdir().expect("tempdir");
        let db = ordner.path().join("events.db");
        {
            let mut ablage = proxy_sandbox::ablage::oeffnen(&db).expect("ablage");
            gemeinsam::bis_running(ablage.tm(), "t1");
        }
        Aufbau {
            db: db.to_string_lossy().into_owned(),
            ordner,
        }
    }

    /// Plan mit `max` Läufen, gültig `gueltig_ms` ab jetzt, als Datei `name`.
    fn plandatei(&self, name: &str, max: u32, gueltig_ms: i64) -> (String, Pruefplan) {
        let arbeit = self.ordner.path().join("arbeit");
        let plan = Pruefplan {
            version: 1,
            projekt: "clib".into(),
            arbeitsordner: arbeit.to_string_lossy().into_owned(),
            rezepte: vec![rezept(&["src/*.c", "include/*.h"])],
            max_laeufe: max,
            max_starts: None,
            gueltig_bis_ms: jetzt_ms() + gueltig_ms,
            broker: BrokerBindung::from(&info()),
            tabelle_version: 1,
        };
        let pfad = self.ordner.path().join(name);
        std::fs::write(&pfad, serde_json::to_string_pretty(&plan).expect("json")).expect("datei");
        (pfad.to_string_lossy().into_owned(), plan)
    }

    fn vorlegen(&self, datei: &str) -> (i32, String, String) {
        rufen(&[
            "plan", "vorlegen", "--db", &self.db, "--task", "t1", "--plan", datei,
        ])
    }

    fn entscheiden(&self, wie: &str, sha: &str) -> (i32, String, String) {
        rufen(&[
            "plan", wie, "--db", &self.db, "--task", "t1", "--sha256", sha, "--von", "mensch",
        ])
    }

    fn tm(&self) -> TaskManager {
        TaskManager::new(Store::open(Path::new(&self.db)).expect("store")).expect("tm")
    }

    /// Entscheidungen über Prüfplan-Freigaben (ohne die Freigabe aus `bis_running`).
    fn entscheidungen(&self) -> Vec<Value> {
        let ereignisse: Vec<(String, Value)> = self
            .tm()
            .store()
            .events()
            .expect("events")
            .into_iter()
            .map(|e| (e.kind.clone(), e.payload_value().expect("payload")))
            .collect();
        let plaene: Vec<i64> = ereignisse
            .iter()
            .filter(|(k, p)| {
                k == "approval.requested"
                    && p["subject"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("pruefplan:"))
            })
            .filter_map(|(_, p)| p["approval_id"].as_i64())
            .collect();
        ereignisse
            .into_iter()
            .filter(|(k, p)| {
                k == "approval.decided"
                    && p["approval_id"]
                        .as_i64()
                        .is_some_and(|i| plaene.contains(&i))
            })
            .map(|(_, p)| p)
            .collect()
    }
}

#[test]
fn vorlegen_zeigt_den_plan_und_wartet_auf_einen_menschen() {
    let a = Aufbau::neu();
    let (datei, plan) = a.plandatei("plan.json", 3, 3_600_000);
    let (code, out, err) = a.vorlegen(&datei);
    assert_eq!(code, 0, "{err}");
    let v = json(&out);
    assert_eq!(v["sha256"].as_str(), Some(plan.sha256().as_str()));
    assert_eq!(v["status"], "PENDING");
    assert_eq!(v["max_laeufe"], 3);
    assert_eq!(v["gueltig_bis_ms"].as_i64(), Some(plan.gueltig_bis_ms));
    assert_eq!(v["kanonisch"].as_str(), Some(plan.kanonisch().as_str()));
    assert!(v["zusammenfassung"]
        .as_str()
        .is_some_and(|z| z.contains("hoechstens 3 Laeufe")));
    // vorgelegt, aber nicht freigegeben
    let tm = a.tm();
    assert!(freigegebener_plan(&tm, "t1").is_err_and(|e| e.contains("wartet auf einen Menschen")));
    assert!(a.entscheidungen().is_empty());
}

#[test]
fn rm6_freigabe_nur_mit_dem_hash_des_letzten_plans() {
    let a = Aufbau::neu();
    let (erste, p1) = a.plandatei("p1.json", 2, 3_600_000);
    assert_eq!(a.vorlegen(&erste).0, 0);
    let h1 = p1.sha256().as_str().to_owned();

    // falscher Hash (wohlgeformt) und kein Hash
    let (code, _, err) = a.entscheiden("freigeben", &"0".repeat(64));
    assert_eq!(code, 1);
    assert!(
        err.contains("is not the latest check plan of task t1"),
        "{err}"
    );
    assert!(err.contains(&format!("latest: {h1}")), "{err}");
    for falsch in ["abc", &h1.to_uppercase(), &format!("{h1}0")] {
        let (code, _, err) = a.entscheiden("freigeben", falsch);
        assert_eq!(code, 1, "{falsch}");
        assert!(err.contains("64 lowercase hex digits"), "{err}");
    }

    // nach einer Änderung gilt nur der neue Plan
    let (zweite, p2) = a.plandatei("p2.json", 4, 3_600_000);
    assert_eq!(a.vorlegen(&zweite).0, 0);
    let h2 = p2.sha256().as_str().to_owned();
    assert_ne!(h1, h2);
    let (code, _, err) = a.entscheiden("freigeben", &h1);
    assert_eq!(code, 1);
    assert!(err.contains("is not the latest check plan"), "{err}");
    assert!(a.entscheidungen().is_empty());

    let (code, out, err) = a.entscheiden("freigeben", &h2);
    assert_eq!(code, 0, "{err}");
    let v = json(&out);
    assert_eq!(
        (
            v["status"].as_str(),
            v["von"].as_str(),
            v["max_laeufe"].as_u64()
        ),
        (Some("GRANTED"), Some("mensch"), Some(4))
    );
    let tm = a.tm();
    let f = freigegebener_plan(&tm, "t1").expect("freigegeben");
    assert_eq!(f.plan.sha256().as_str(), h2);
    let e = a.entscheidungen();
    assert_eq!(e.len(), 1);
    assert_eq!(e[0]["granted"], true);
    assert_eq!(
        e[0]["by"],
        serde_json::json!({ "type": "user", "name": "mensch" })
    );

    // doppelt: weder noch einmal freigeben noch danach ablehnen
    for wie in ["freigeben", "ablehnen"] {
        let (code, _, err) = a.entscheiden(wie, &h2);
        assert_eq!(code, 1, "{wie}");
        assert!(err.contains("is already GRANTED"), "{wie}: {err}");
    }
    assert_eq!(a.entscheidungen().len(), 1);
}

#[test]
fn rm6_abgelaufen_nur_noch_ablehnen() {
    let a = Aufbau::neu();
    let (datei, plan) = a.plandatei("kurz.json", 1, 1_500);
    let (code, _, err) = a.vorlegen(&datei);
    assert_eq!(code, 0, "{err}");
    std::thread::sleep(Duration::from_millis(1_700));
    let h = plan.sha256().as_str().to_owned();
    let (code, _, err) = a.entscheiden("freigeben", &h);
    assert_eq!(code, 1);
    assert!(err.contains("expired; present a new plan"), "{err}");
    assert!(a.entscheidungen().is_empty());
    // ablehnen geht auch nach Ablauf
    let (code, out, err) = a.entscheiden("ablehnen", &h);
    assert_eq!(code, 0, "{err}");
    assert_eq!(json(&out)["status"], "DENIED");
    let (code, _, err) = a.entscheiden("ablehnen", &h);
    assert_eq!(code, 1);
    assert!(err.contains("is already DENIED"), "{err}");
    let tm = a.tm();
    assert!(freigegebener_plan(&tm, "t1").is_err());
}

#[test]
fn ablehnen_sperrt_den_plan() {
    let a = Aufbau::neu();
    let (datei, plan) = a.plandatei("plan.json", 2, 3_600_000);
    assert_eq!(a.vorlegen(&datei).0, 0);
    let h = plan.sha256().as_str().to_owned();
    let (code, out, err) = a.entscheiden("ablehnen", &h);
    assert_eq!(code, 0, "{err}");
    assert_eq!(json(&out)["status"], "DENIED");
    let (code, _, err) = a.entscheiden("freigeben", &h);
    assert_eq!(code, 1);
    assert!(err.contains("is already DENIED"), "{err}");
    let tm = a.tm();
    assert!(freigegebener_plan(&tm, "t1").is_err_and(|e| e.contains("DENIED")));
    let e = a.entscheidungen();
    assert_eq!((e.len(), &e[0]["granted"]), (1, &Value::Bool(false)));
}

#[test]
fn ungueltige_vorlagen_und_eingaben() {
    let a = Aufbau::neu();
    // ohne vorgelegten Plan
    let (code, _, err) = a.entscheiden("freigeben", &"a".repeat(64));
    assert_eq!(code, 1);
    assert!(err.contains("kein Pruefplan vorgelegt"), "{err}");

    // Plan ungültig: null Läufe, abgelaufen, unbekanntes Feld, zu groß, keine Datei
    let (datei, _) = a.plandatei("null.json", 0, 3_600_000);
    assert!(a.vorlegen(&datei).2.contains("max_laeufe muss"));
    let (datei, _) = a.plandatei("alt.json", 1, -1_000);
    assert!(a
        .vorlegen(&datei)
        .2
        .contains("gueltig_bis_ms muss in der Zukunft"));
    let (datei, _) = a.plandatei("feld.json", 1, 3_600_000);
    let mut v: Value =
        serde_json::from_str(&std::fs::read_to_string(&datei).expect("lesen")).expect("json");
    v["zusatz"] = Value::Bool(true);
    std::fs::write(&datei, v.to_string()).expect("schreiben");
    assert!(a.vorlegen(&datei).2.contains("Plan ungueltig"));
    let gross = a.ordner.path().join("gross.json");
    std::fs::write(&gross, " ".repeat(64 * 1024 + 1)).expect("schreiben");
    let (code, _, err) = a.vorlegen(&gross.to_string_lossy());
    assert_eq!(code, 1);
    assert!(err.contains("is larger than 65536 bytes"), "{err}");
    let (code, _, _) = a.vorlegen(&a.ordner.path().join("fehlt.json").to_string_lossy());
    assert_eq!(code, 1);

    // unbekannter Task, leerer Name, kein Event Store
    let (datei, plan) = a.plandatei("ok.json", 1, 3_600_000);
    let (code, _, err) = rufen(&[
        "plan", "vorlegen", "--db", &a.db, "--task", "t9", "--plan", &datei,
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("t9"), "{err}");
    assert_eq!(a.vorlegen(&datei).0, 0);
    let (code, _, err) = rufen(&[
        "plan",
        "freigeben",
        "--db",
        &a.db,
        "--task",
        "t1",
        "--sha256",
        plan.sha256().as_str(),
        "--von",
        " ",
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("1 to 64 characters"), "{err}");
    let fehlt = a
        .ordner
        .path()
        .join("fehlt.db")
        .to_string_lossy()
        .into_owned();
    let (code, _, err) = rufen(&[
        "plan",
        "freigeben",
        "--db",
        &fehlt,
        "--task",
        "t1",
        "--sha256",
        &"a".repeat(64),
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("does not exist"), "{err}");
    assert!(a.entscheidungen().is_empty());
}

#[test]
fn hilfe_nennt_die_planbefehle() {
    let hilfe = rufen(&["--help"]).1;
    for b in ["plan vorlegen", "plan freigeben", "plan ablehnen"] {
        assert!(hilfe.contains(b), "{b}");
    }
    assert_eq!(rufen(&["plan"]).0, 1);
    assert_eq!(rufen(&["plan", "zeigen"]).0, 1);
    assert_eq!(rufen(&["plan", "freigeben", "--falsch", "x"]).0, 1);
}
