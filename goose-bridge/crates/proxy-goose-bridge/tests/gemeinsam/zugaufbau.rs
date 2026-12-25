//! Aufbau für ganze Züge (`proxy-goose zug` im Prozess, AP 4.G, G-V5; gemeinsam seit AP 4.H):
//! Event Store mit Task `t1` (RUNNING), abgeglichener Testbroker, Projekt, Regeln, Profile,
//! Goose-Sitzung, `GOOSE_PATH_ROOT` auf den Goose-Ordner des Event Store.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use proxy_goose_bridge::cli::{BrokerAngaben, BrokerQuelle};
use proxy_goose_bridge::pruefung::BrokerZugang;
use proxy_goose_bridge::umgebung::{self, Umgebung};
use proxy_sandbox::harness::SandboxDienst;
use proxy_sandbox::testbroker::{self, TestBroker};
use proxy_tasks::{TaskManager, TaskState};
use serde_json::Value;

use super::bis_running;
use super::pruefaufbau::{info, mensch, real, schreiben, TestZugang};
use super::zughilfe::{
    pfad, plan_freigeben, profiltext, regeln_text, rufen_mit, sitzung_starten, KONTEXT,
};

/// Die Werkzeuge der Bridge sind prozessweit je Goose-Sitzung angemeldet; Goose vergibt die
/// Kennungen je Goose-Ordner fortlaufend. Züge in diesem Test laufen deshalb nacheinander.
pub static NACHEINANDER: Mutex<()> = Mutex::new(());

pub fn nacheinander() -> MutexGuard<'static, ()> {
    NACHEINANDER.lock().unwrap_or_else(|e| e.into_inner())
}

/// Broker für `zug`: der vorab abgeglichene Testbroker (einmal), zählt die Starts.
pub struct TestQuelle {
    pub broker: Mutex<Option<TestBroker>>,
    pub starts: AtomicUsize,
}

impl BrokerQuelle for TestQuelle {
    fn starten(
        &self,
        _angaben: &BrokerAngaben,
        _tm: &mut TaskManager,
    ) -> Result<Box<dyn BrokerZugang>, String> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        let broker = self
            .broker
            .lock()
            .expect("broker")
            .take()
            .ok_or("Testbroker schon vergeben")?;
        Ok(Box::new(TestZugang {
            broker,
            verbindungen: 0,
            ablage: None,
        }))
    }
}

/// Event Store mit Task `t1` (RUNNING) und abgeglichenem Testbroker, Projekt, Regeln, Profile,
/// Goose-Sitzung aus `starten`.
pub struct Zugaufbau {
    pub _ordner: tempfile::TempDir,
    pub wurzel: PathBuf,
    pub db: String,
    pub proj: PathBuf,
    pub regeln: String,
    pub profile: String,
    pub session: String,
    pub quelle: TestQuelle,
    pub tabelle: u32,
}

impl Zugaufbau {
    pub fn neu(port: u16, mit_regel: bool) -> Zugaufbau {
        let ordner = tempfile::tempdir().expect("tempdir");
        let wurzel = real(ordner.path());
        let proj = wurzel.join("proj");
        schreiben(
            &proj,
            "src/a.c",
            "#include \"a.h\"\nint a(void){return 1;}\n",
        );
        schreiben(&proj, "src/b.c", "int b(void){return 2;}\n");
        schreiben(&proj, "include/a.h", "int a(void);\n");
        let db = wurzel.join("events.db");
        let (broker, tabelle) = {
            let mut ablage = proxy_sandbox::ablage::oeffnen(&db).expect("ablage");
            bis_running(ablage.tm(), "t1");
            let mut b = testbroker::bereit(ablage.tm(), &mensch());
            b.mit_gcc();
            let t = b.garantien().tabelle_version;
            (b, t)
        };
        let regeln = wurzel.join("regeln.toml");
        std::fs::write(&regeln, regeln_text(&proj)).expect("regeln");
        let profile = wurzel.join("profile.toml");
        std::fs::write(&profile, profiltext(port, 1, mit_regel)).expect("profile");
        let mut a = Zugaufbau {
            _ordner: ordner,
            db: pfad(&db),
            proj: proj.clone(),
            regeln: pfad(&regeln),
            profile: pfad(&profile),
            session: String::new(),
            quelle: TestQuelle {
                broker: Mutex::new(Some(broker)),
                starts: AtomicUsize::new(0),
            },
            tabelle,
            wurzel,
        };
        // Goose liest Konfiguration und Vorlagen aus dem Goose-Ordner dieses Event Store, wie
        // im Programm `proxy-goose` (`umgebung::Umgebung::anwenden`); sonst startet kein Zug
        // (AP 4.H, D-H5). Prozessweit: die Züge laufen nacheinander (`nacheinander`).
        a.goose_ordner_setzen();
        a.session = a.starten("t1", &proj);
        a
    }

    /// Erlaubt dem Modell das Werkzeug `write` (Kategorie `mcp`); geschrieben wird nur, was
    /// auch die Regel für den Pfad (`write`) erlaubt.
    pub fn schreiben_erlauben(&self) {
        let mut r = std::fs::read_to_string(&self.regeln).expect("regeln");
        r.push_str(
            "\n[[rule]]\nid = \"werkzeug-write\"\neffect = \"allow\"\ncategories = [\"mcp\"]\n\
             tools = [\"write\"]\n",
        );
        std::fs::write(&self.regeln, r).expect("regeln");
    }

    /// Das Modell hat in einem früheren Zug `src/a.c` geändert, so festgehalten wie in der Bridge
    /// (`aenderungen::EREIGNIS_GEAENDERT`). Für Züge, die nur bauen: ohne jede Änderung fragt das
    /// Stop-Gate seit 4.K-d, V3 nach.
    pub fn frueher_geaendert(&self) {
        self.tm(|tm| {
            tm.record_goose(
                "t1",
                proxy_goose_bridge::aenderungen::EREIGNIS_GEAENDERT,
                serde_json::json!({ "datei": "src/a.c", "werkzeug": "edit",
                    "goose": { "session_id": self.session, "tool_request_id": "frueher" } }),
                &proxy_tasks::Principal::System,
            )
            .expect("ereignis")
        });
    }

    /// Goose-Ordner dieses Event Store (`<Ordner>/goose`).
    pub fn goose_wurzel(&self) -> PathBuf {
        umgebung::goose_wurzel(Path::new(&self.db)).expect("goose-wurzel")
    }

    /// `GOOSE_PATH_ROOT` auf den Goose-Ordner dieses Aufbaus (Ordner angelegt).
    pub fn goose_ordner_setzen(&self) {
        goose_ordner_setzen(Path::new(&self.db));
    }

    pub fn starten(&self, task: &str, ordner: &Path) -> String {
        sitzung_starten(&self.db, task, ordner)
    }

    pub fn plan_freigeben(&self, task: &str, ordner: &Path) {
        let jetzt = self.tm(|tm| tm.store().now_ms());
        plan_freigeben(
            &self.db,
            &self.wurzel,
            task,
            ordner,
            &info(),
            self.tabelle,
            jetzt,
        );
    }

    pub fn zug_args<'a>(
        &'a self,
        task: &'a str,
        session: &'a str,
        ordner: &'a str,
    ) -> Vec<&'a str> {
        vec![
            "zug",
            "--db",
            &self.db,
            "--task",
            task,
            "--session",
            session,
            "--arbeitsordner",
            ordner,
            "--regeln",
            &self.regeln,
            "--profile",
            &self.profile,
            "--auftrag",
            "Build the library and finish.",
            "--max-schritte",
            "10",
        ]
    }

    /// `zug` mit dem Testbroker (`--broker` und `--broker-konfig` nennt nur die Quelle).
    pub fn zug_mit_broker(&self, task: &str, session: &str, ordner: &str) -> (i32, String, String) {
        let exe = pfad(&self.wurzel.join("broker.exe"));
        let konfig = pfad(&self.wurzel.join("broker.conf"));
        let mut args = self.zug_args(task, session, ordner);
        args.extend(["--broker", exe.as_str(), "--broker-konfig", konfig.as_str()]);
        rufen_mit(&args, &self.quelle)
    }

    pub fn tm<T>(&self, f: impl FnOnce(&mut TaskManager) -> T) -> T {
        let mut ablage =
            proxy_sandbox::ablage::oeffnen(Path::new(&self.db)).expect("ablage oeffnen");
        f(ablage.tm())
    }

    pub fn zustand(&self, task: &str) -> TaskState {
        self.tm(|tm| tm.get(task).expect("task").state)
    }

    /// Hängt eine Regel an, die `werkzeuge` (Kategorie `mcp`) erlaubt.
    pub fn erlauben(&self, id: &str, werkzeuge: &[&str]) {
        let mut r = std::fs::read_to_string(&self.regeln).expect("regeln");
        r.push_str(&format!(
            "\n[[rule]]\nid = \"{id}\"\neffect = \"allow\"\ncategories = [\"mcp\"]\ntools = {}\n",
            serde_json::json!(werkzeuge)
        ));
        std::fs::write(&self.regeln, r).expect("regeln");
    }

    /// MA-01: alle Werkzeuge, die der letzte Zug kannte: angeboten oder mit Grund weggelassen.
    pub fn werkzeuge_bestand(&self) -> Vec<String> {
        let v = self.ereignisse(proxy_goose_bridge::grundanweisung::EREIGNIS_WERKZEUGE);
        let e = v.last().expect("goose.werkzeuge");
        let liste = |k: &str| e[k].as_array().expect(k).clone();
        let mut alle: Vec<String> = liste("angeboten")
            .iter()
            .chain(liste("weggelassen").iter().map(|w| &w["werkzeug"]))
            .map(|w| w.as_str().expect("name").to_owned())
            .collect();
        alle.sort();
        alle
    }

    pub fn ereignisse(&self, art: &str) -> Vec<Value> {
        self.tm(|tm| {
            tm.store()
                .events()
                .expect("events")
                .into_iter()
                .filter(|e| e.kind == art)
                .map(|e| e.payload_value().expect("payload"))
                .collect()
        })
    }

    pub fn anzahl_ereignisse(&self) -> usize {
        self.tm(|tm| tm.store().events().expect("events").len())
    }
}

/// `GOOSE_PATH_ROOT` auf den Goose-Ordner des Event Store `db` (Ordner angelegt), wie im
/// Programm `proxy-goose` (`umgebung::Umgebung::anwenden`); sonst startet kein Zug (AP 4.H,
/// D-H5). Prozessweit: Aufrufer lassen ihre Züge nacheinander laufen.
pub fn goose_ordner_setzen(db: &Path) {
    let wurzel = umgebung::goose_wurzel(db).expect("goose-wurzel");
    let u = Umgebung {
        goose_wurzel: wurzel.clone(),
        kontext_tokens: KONTEXT as u32,
    };
    u.ordner_anlegen().expect("goose-ordner");
    std::env::set_var("GOOSE_PATH_ROOT", wurzel);
}
