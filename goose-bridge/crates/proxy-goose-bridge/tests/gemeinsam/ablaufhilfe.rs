//! AP 4.I: Aufbau für die Tests der Schritt-Ausführung (I-V6) und der Planänderung (I-V7):
//! Workflow `wf` mit Auftrag, vom Menschen vorgelegtem und freigegebenem Arbeitsplan und optional
//! freigegebenem Prüfplan; `proxy-goose schritt` im Prozess mit einem verliehenen Testbroker. Das
//! Modell ist der Skript-Server (**kein Modell**).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use proxy_goose_bridge::cli::{AbgeglichenerBroker, BrokerAngaben, BrokerQuelle};
use proxy_goose_bridge::pruefung::{BrokerZugang, Verbindung};
use proxy_sandbox::abgleich::{verbinden, Lage};
use proxy_sandbox::harness::SandboxDienst;
use proxy_sandbox::testbroker::{TestBroker, TOKEN};
use proxy_tasks::{TaskManager, TaskState, PLAN_DRAWN};
use serde_json::{json, Value};

use super::bestaetigung::rufen_mit_mensch;
use super::pruefaufbau::info;
use super::skriptserver::Chat;
use super::zugaufbau::Zugaufbau;
use super::zughilfe::{
    json_von, pfad, plan_freigeben_mit, rufen, rufen_mit, schichten, schreibaufruf,
};

pub const AUFTRAG: &str = "Add the functions c() and d() to the library.";
pub const KAPUTT: &str = "int c(void) { FEHLER }\n";

// ---------------------------------------------------------------------------------------------
// Broker über mehrere Aufrufe

/// Der abgeglichene Testbroker, je Aufruf von `schritt` verliehen und danach zurückgegeben (ein
/// echter Aufruf startet je Prozess einen Broker; das Journal bleibt im Modell erhalten).
pub struct Leihquelle {
    pub heim: Arc<Mutex<Option<TestBroker>>>,
    pub starts: AtomicUsize,
}

struct Leihe {
    broker: Option<TestBroker>,
    heim: Arc<Mutex<Option<TestBroker>>>,
}

impl BrokerZugang for Leihe {
    fn verbinden(&mut self, _tm: &mut TaskManager) -> Result<Verbindung<'_>, String> {
        let b = self.broker.as_mut().ok_or("kein Broker")?;
        Ok(Verbindung {
            programme: b.programmnamen(),
            dienst: b,
            info: info(),
            ablage: None,
        })
    }
}

impl Drop for Leihe {
    fn drop(&mut self) {
        if let Some(b) = self.broker.take() {
            *self.heim.lock().unwrap_or_else(|e| e.into_inner()) = Some(b);
        }
    }
}

/// AP 4.J-a, J-V4: der neu gestartete Testbroker nach dem Abgleich (gibt ihn am Ende zurück).
struct LeiheLage {
    lage: Lage,
    broker: Option<TestBroker>,
    heim: Arc<Mutex<Option<TestBroker>>>,
}

impl AbgeglichenerBroker for LeiheLage {
    fn lage(&self) -> &Lage {
        &self.lage
    }

    fn dienst(&mut self) -> &mut dyn SandboxDienst {
        self.broker.as_mut().expect("broker")
    }
}

impl Drop for LeiheLage {
    fn drop(&mut self) {
        if let Some(b) = self.broker.take() {
            *self.heim.lock().unwrap_or_else(|e| e.into_inner()) = Some(b);
        }
    }
}

impl BrokerQuelle for Leihquelle {
    /// J-V4: wie ein neuer Prozess des Brokers: ein neuer Testbroker aus dem Journal des bisherigen
    /// (mit dem GCC-Modell), dann `abgleich::verbinden`. Der neue bleibt danach verliehen.
    fn abgleichen(
        &self,
        _angaben: &BrokerAngaben,
        tm: &mut TaskManager,
    ) -> Result<Box<dyn AbgeglichenerBroker>, String> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        let alt = self
            .heim
            .lock()
            .expect("heim")
            .take()
            .ok_or("Testbroker noch verliehen")?;
        // AP 4.K-a: ohne Zeilen hat der Broker noch kein Journal
        let journal = (!alt.zeilen.is_empty()).then(|| alt.zeilen.clone());
        let mut neu = TestBroker::neu(journal);
        neu.mit_gcc();
        let lage = verbinden(tm, &mut neu, TOKEN);
        let mut l = LeiheLage {
            lage: Lage::Bereit,
            broker: Some(neu),
            heim: Arc::clone(&self.heim),
        };
        l.lage = lage.map_err(|e| format!("sandbox broker not reconciled: {e}"))?;
        Ok(Box::new(l))
    }

    fn starten(
        &self,
        _angaben: &BrokerAngaben,
        _tm: &mut TaskManager,
    ) -> Result<Box<dyn BrokerZugang>, String> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        let broker = self
            .heim
            .lock()
            .expect("heim")
            .take()
            .ok_or("Testbroker noch verliehen")?;
        Ok(Box::new(Leihe {
            broker: Some(broker),
            heim: Arc::clone(&self.heim),
        }))
    }
}

// ---------------------------------------------------------------------------------------------
// Aufbau

pub fn schritt_json(id: &str, titel: &str, datei: &str, dep: &[&str]) -> Value {
    json!({ "id": id, "titel": titel, "beschreibung": format!("Write {datei}."),
            "abhaengig_von": dep, "dateien": [datei], "kriterien": ["the library builds"],
            "rolle": "coder" })
}

/// Vier Schritte in Reihe.
pub fn plan4() -> Value {
    json!({
        "format": 1,
        "task": "wf",
        "ziel": "Add c and d",
        "schritte": [
            schritt_json("s1", "Declare c", "include/c.h", &[]),
            schritt_json("s2", "Implement c", "src/c.c", &["s1"]),
            schritt_json("s3", "Declare d", "include/d.h", &["s2"]),
            schritt_json("s4", "Implement d", "src/d.c", &["s3"]),
        ]
    })
}

pub fn plan_mit(schritte: Vec<Value>) -> Value {
    json!({ "format": 1, "task": "wf", "ziel": "Add c and d", "schritte": schritte })
}

/// Workflow `wf` mit Auftrag (`aufgabe anlegen`), Arbeitsplan (vom Menschen als Datei vorgelegt und
/// freigegeben) und optional freigegebenem Prüfplan; Schreiben im Projekt erlaubt.
pub struct Ablauf {
    pub a: Zugaufbau,
    pub quelle: Leihquelle,
    pub sha: String,
}

impl Ablauf {
    pub fn neu(port: u16, plan: Value, pruefplan: Option<(u32, i64)>) -> Ablauf {
        Self::neu_mit_profil(port, plan, pruefplan, None)
    }

    /// Wie [`Ablauf::neu`]; `profil`: eigene Profildatei (Text), vor dem Vorlegen des Plans
    /// geschrieben (AP 4.I-b, I-V12: Slots und Server für Runden).
    pub fn neu_mit_profil(
        port: u16,
        plan: Value,
        pruefplan: Option<(u32, i64)>,
        profil: Option<String>,
    ) -> Ablauf {
        Self::neu_mit_auftrag(port, plan, pruefplan, profil, AUFTRAG)
    }

    /// Wie [`Ablauf::neu_mit_profil`], mit eigenem Auftrag des Workflow (AP 4.K-e).
    pub fn neu_mit_auftrag(
        port: u16,
        plan: Value,
        pruefplan: Option<(u32, i64)>,
        profil: Option<String>,
        text: &str,
    ) -> Ablauf {
        let a = Zugaufbau::neu(port, true);
        if let Some(text) = profil {
            std::fs::write(&a.profile, text).expect("profile");
        }
        a.schreiben_erlauben();
        let broker = a.quelle.broker.lock().expect("broker").take();
        let auftrag = a.wurzel.join("auftrag.txt");
        std::fs::write(&auftrag, text).expect("auftrag");
        let datei = a.wurzel.join("arbeitsplan.json");
        std::fs::write(&datei, plan.to_string()).expect("plan");
        let x = Ablauf {
            a,
            quelle: Leihquelle {
                heim: Arc::new(Mutex::new(broker)),
                starts: AtomicUsize::new(0),
            },
            sha: String::new(),
        };
        x.ok(&[
            "aufgabe",
            "anlegen",
            "--task",
            "wf",
            "--titel",
            "Add c and d",
            "--auftrag-datei",
            &pfad(&auftrag),
            "--von",
            "alice",
        ]);
        let v = x.ok(&[
            "arbeitsplan",
            "vorlegen",
            "--task",
            "wf",
            "--datei",
            &pfad(&datei),
            "--profile",
            &x.a.profile,
            "--von",
            "alice",
        ]);
        let sha = v["sha256"].as_str().expect("sha256").to_owned();
        x.ok(&[
            "arbeitsplan",
            "freigeben",
            "--task",
            "wf",
            "--sha256",
            &sha,
            "--von",
            "alice",
        ]);
        if let Some((max, gueltig)) = pruefplan {
            x.pruefplan(max, gueltig);
        }
        Ablauf { sha, ..x }
    }

    /// Prüfplan für `wf` mit `max_laeufe` und `gueltig_ms` ab jetzt, vom Menschen freigegeben.
    pub fn pruefplan(&self, max_laeufe: u32, gueltig_ms: i64) {
        let jetzt = self.a.tm(|tm| tm.store().now_ms());
        plan_freigeben_mit(
            &self.a.db,
            &self.a.wurzel,
            "wf",
            &self.a.proj,
            (&info(), self.a.tabelle),
            max_laeufe,
            jetzt + gueltig_ms,
        );
    }

    pub fn rufen(&self, args: &[&str]) -> (i32, String, String) {
        let mut v = vec![args[0], args[1], "--db", self.a.db.as_str()];
        v.extend_from_slice(&args[2..]);
        rufen(&v)
    }

    pub fn ok(&self, args: &[&str]) -> Value {
        let (code, out, err) = self.rufen(args);
        assert_eq!(code, 0, "{args:?}: {err}\n{out}");
        json_von(&out)
    }

    /// `--broker <exe> --broker-konfig <datei>` des Testbrokers (die Pfade sind nur Angaben).
    pub fn broker_args(&self) -> Vec<String> {
        vec![
            "--broker".into(),
            pfad(&self.a.wurzel.join("broker.exe")),
            "--broker-konfig".into(),
            pfad(&self.a.wurzel.join("broker.conf")),
        ]
    }

    /// `broker recover --db … extra … --broker …` (AP 4.J-a, J-V4); der Mensch tippt, was
    /// `antwort` aus der Frage bildet. Exit-Code, Ausgabe, Fehlerausgabe.
    pub fn broker_recover(
        &self,
        extra: &[&str],
        antwort: impl FnMut(&str) -> Option<String>,
    ) -> (i32, String, String) {
        let mut a: Vec<String> = vec![
            "broker".into(),
            "recover".into(),
            "--db".into(),
            self.a.db.clone(),
        ];
        a.extend(extra.iter().map(|s| (*s).to_owned()));
        a.extend(self.broker_args());
        rufen_mit_mensch(&a, &self.quelle, antwort)
    }

    pub fn schritt_args(&self, max: &str) -> Vec<String> {
        let mut args: Vec<String> = [
            "schritt",
            "--db",
            &self.a.db,
            "--task",
            "wf",
            "--arbeitsordner",
            &pfad(&self.a.proj),
            "--regeln",
            &self.a.regeln,
            "--profile",
            &self.a.profile,
            "--projekt",
            "clib",
            "--max-schritte",
            max,
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        args.extend(self.broker_args());
        args
    }

    /// `schritt` mit höchstens `max` Modellschritten; Exit-Code, Ausgabe, Fehler.
    pub fn schritt_mit(&self, max: &str) -> (i32, String, String) {
        let args = self.schritt_args(max);
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        rufen_mit(&a, &self.quelle)
    }

    pub fn schritt(&self) -> Value {
        let (code, out, err) = self.schritt_mit("10");
        assert_eq!(code, 0, "{err}\n{out}");
        json_von(&out)
    }

    pub fn fehler(&self) -> String {
        let (code, out, err) = self.schritt_mit("10");
        assert_eq!(code, 1, "schritt sollte scheitern: {out}");
        err
    }

    pub fn zustand(&self, task: &str) -> TaskState {
        self.a.zustand(task)
    }

    pub fn existiert(&self, task: &str) -> bool {
        self.a.tm(|tm| tm.get(task).is_ok())
    }

    pub fn ziehungen(&self) -> Vec<Value> {
        self.a.ereignisse(PLAN_DRAWN)
    }

    pub fn starts(&self) -> usize {
        self.quelle.starts.load(Ordering::SeqCst)
    }

    /// Nachweise des letzten erfolgreichen Abschlusses von `task`.
    pub fn nachweise(&self, task: &str) -> Vec<Value> {
        self.a.tm(|tm| {
            tm.store()
                .task_events(task)
                .expect("events")
                .into_iter()
                .filter(|e| e.kind == "task.transition")
                .map(|e| e.payload_value().expect("payload"))
                .rfind(|p| p["to"] == "COMPLETED" || p["to"] == "COMPLETED_WITH_WARNINGS")
                .map(|p| {
                    p["input"]["evidence"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                })
                .unwrap_or_default()
        })
    }

    /// Prüf-Tasks (`<wf>.pruef-<n>`) mit ihrem Eltern-Task.
    pub fn pruef_tasks(&self) -> Vec<(String, Option<String>)> {
        self.a.tm(|tm| {
            tm.list()
                .expect("list")
                .into_iter()
                .filter(|t| t.id.contains(".pruef-"))
                .map(|t| (t.id, t.parent_id))
                .collect()
        })
    }

    pub fn kette_ok(&self) {
        self.a.tm(|tm| {
            tm.store().verify_chain().expect("Hash-Kette");
            assert!(tm.projection_matches_events().expect("projektion"));
        });
    }
}

/// Die Schicht des Plans in einer Anfrage: Teil `plan` der letzten Schicht.
pub fn plan_teil(anfrage: &Value) -> String {
    let s = schichten(anfrage).pop().unwrap_or_default();
    let Some(ab) = s.find("--- layer plan ") else {
        return String::new();
    };
    let rest = &s[ab..];
    let bis = rest[1..].find("\n--- layer ").map_or(rest.len(), |i| i + 1);
    rest[..bis].to_owned()
}

pub fn w(a: &Zugaufbau, rel: &str, inhalt: &str) -> Chat {
    schreibaufruf(&a.proj.join(rel), inhalt, 42)
}
