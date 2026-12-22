//! AP 4.J-a, J-V5 (Plan `ap4/AP4_4J_PLAN.md`, A-J8, L-6; ADR-026): Nachweis „Gruppe E:
//! Abbruch/Neustart ohne doppelte Schritte“ im echten Ablauf, **ohne Modell**: Das Modell ist der
//! Skript-Server (Antworten je Schritt über die Marke des Schritt-Task); keine Aussage über ein
//! Modell oder seine Leistung. Testbroker mit nachgebautem GCC. Szenario in der Form von E01
//! (`gemeinsam::gruppe_e`): Funktion, Test, Registry-Eintrag, Changelog.
//!
//! Abgebrochen wird mit dem externen Killer (ADR-014): `proxy-goose schritt` als eigener Prozess
//! (ohne Broker), hart beendet, während der Skript-Server eine Antwort zurückhält. Neu gestartet
//! wird im Prozess mit dem Testbroker.
//!
//! - KJ-5.1 (E-a): Abbruch nach Abschluss von Schritt 2 (der nächste Aufruf endet im ersten
//!   Modellaufruf von Schritt 3, bevor etwas geschrieben ist).
//! - KJ-5.2 (E-b): Abbruch mitten in Schritt 3 nach einem Schreibaufruf.
//! - KJ-5.3 (E-c): Verlust des Brokers im Prüflauf von Schritt 3 (Testbroker), Recovery mit
//!   `broker recover` (J-V4). Mit echtem Broker und Abbruch des Prozesses während `cc1`:
//!   `e2e_wiederaufnahme.rs` (nur Windows-CI).
//! - KJ-5.4 (E-d): K = 2, zwei unabhängige Schritte, Abbruch während beider Züge.
//! - KJ-5.5: zwei Abbrüche hintereinander ohne Fortschritt.
//! - KJ-5.6 (AJ-3): manipulierte Projektion nach dem Abbruch: Halt vor jeder Änderung (wie
//!   KI-8.3); stimmt sie wieder, geht es ohne Doppel weiter.
//!
//! Zählung je Fall (Messgröße 4.J ohne Modell, Plan 7.3 G-E1 und G-E2 im Proxy): je Schritt genau
//! eine Ziehung und genau ein Abschluss, ein Start und ein Abschluss des Workflow, keine
//! Modellanfrage für einen Schritt, nachdem er abgeschlossen war, kein Schreibaufruf auf die Datei
//! eines abgeschlossenen Schritts, Workflow `COMPLETED`, Hash-Kette gültig,
//! `projection_matches_events`. Jeder Fall druckt seine Zählung (`--nocapture`).

mod gemeinsam;

use std::collections::BTreeMap;
use std::sync::MutexGuard;

use gemeinsam::abbruchhilfe::{abbrechen_bei, abschluesse, haengt, prozess_befehl, ziehungen_von};
use gemeinsam::ablaufhilfe::Ablauf;
use gemeinsam::bestaetigung::bestaetigen;
use gemeinsam::gruppe_e::{datei_von, marke, plan_e, plan_e_k2, REGISTRY_C, SCHRITTE};
use gemeinsam::skriptserver::{props_json, Chat, Props, Skriptserver};
use gemeinsam::strangdateien::{lies, relativ};
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{
    bauaufruf, chat_anfragen, json_von, laufzeit, profiltext, skript, text, ALIAS, KONTEXT, MODELL,
};
use proxy_goose_bridge::ablauf::PROJEKTION_ABWEICHEND;
use proxy_goose_bridge::gedaechtnis::EREIGNIS;
use proxy_goose_bridge::wiederaufnahme::HINWEIS_PRAEFIX;
use proxy_knowledge::gedaechtnis::sha256_hex;
use proxy_tasks::TaskState;
use serde_json::{json, Value};

fn task(id: &str) -> String {
    format!("wf.schritt-{id}")
}

/// Ein Gruppe-E-Lauf: Ablauf mit Testbroker, Skript-Server und je abgeschlossenem Schritt die
/// Zahl der Modellanfragen und die Folgenummer im Event Store bei seinem Abschluss.
struct Lauf {
    x: Ablauf,
    server: Skriptserver,
    belegt: BTreeMap<&'static str, (usize, i64)>,
    _rt: tokio::runtime::Runtime,
    _n: MutexGuard<'static, ()>,
}

impl Lauf {
    /// K = 1 (vier Schritte in Reihe) oder K = 2 (Server mit 2 Slots).
    fn neu(k2: bool) -> Lauf {
        let n = nacheinander();
        let rt = laufzeit();
        let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
        let x = if k2 {
            server.aendern(|sk| {
                sk.props = Props::Antwort(200, props_json(ALIAS, MODELL, KONTEXT, 2))
            });
            Ablauf::neu_mit_profil(
                server.port,
                plan_e_k2(),
                Some((8, 3_600_000)),
                Some(profiltext(server.port, 2, true)),
            )
        } else {
            Ablauf::neu(server.port, plan_e(), Some((8, 3_600_000)))
        };
        Lauf {
            x,
            server,
            belegt: BTreeMap::new(),
            _rt: rt,
            _n: n,
        }
    }

    fn anfragen(&self) -> usize {
        chat_anfragen(&self.server).len()
    }

    /// Antworten für den Zug des Schritts `id`.
    fn antwort(&self, id: &str, folge: Vec<Chat>) {
        self.server.aendern(|sk| {
            sk.je.retain(|(m, _)| *m != marke(id));
            sk.je.push((marke(id), folge.into()));
        });
    }

    /// Der Schritt schreibt seine Datei und ist fertig (das Stop-Gate baut).
    fn normal(&self, id: &str) {
        let (datei, inhalt) = datei_von(id);
        self.antwort(id, vec![relativ(datei, inhalt), text("Done.")]);
    }

    /// Neu abgeschlossene Schritte mit Anfragezahl und Folgenummer vermerken.
    fn vermerken(&mut self) {
        let n = self.anfragen();
        let seq = self.x.a.anzahl_ereignisse() as i64;
        for (s, _, _) in SCHRITTE {
            if !self.belegt.contains_key(s)
                && self.x.existiert(&task(s))
                && self.x.zustand(&task(s)) == TaskState::Completed
            {
                self.belegt.insert(s, (n, seq));
            }
        }
    }

    /// Ein Aufruf von `schritt` im Prozess (Neustart).
    fn aufruf(&mut self) -> Value {
        let e = self.x.schritt();
        self.vermerken();
        e
    }

    /// Weitere Aufrufe, bis der Workflow abgeschlossen ist.
    fn bis_fertig(&mut self) {
        for _ in 0..12 {
            if self.x.zustand("wf") == TaskState::Completed {
                return;
            }
            self.aufruf();
        }
        panic!("Workflow nicht abgeschlossen: {:?}", self.x.zustand("wf"));
    }

    /// `proxy-goose schritt` als eigener Prozess, hart beendet, sobald der Skript-Server
    /// `anfragen` Modellanfragen erhalten hat.
    fn abbrechen_nach(&mut self, anfragen: usize) {
        let server = &self.server;
        abbrechen_bei(&self.x, || chat_anfragen(server).len() >= anfragen);
        self.vermerken();
    }

    /// Schritte 1 und 2 regulär.
    fn zwei_schritte(&mut self) {
        for s in ["s1", "s2"] {
            self.normal(s);
            let e = self.aufruf();
            assert_eq!(e["schritt"]["id"], s, "{e}");
            assert_eq!(e["schritt"]["zustand"], "COMPLETED", "{e}");
        }
    }

    /// Schreibaufrufe (Entscheidungen der Richtlinie, Kategorie `write`) auf `datei` nach `seq`.
    fn schreibaufrufe(&self, datei: &str, seq: i64) -> usize {
        self.x.a.tm(|tm| {
            tm.store()
                .events()
                .expect("events")
                .into_iter()
                .filter(|e| e.seq > seq && e.kind == "policy.decision")
                .map(|e| e.payload_value().expect("payload"))
                .filter(|p| {
                    p["action"]["category"] == "write"
                        && p["action"]["path"]
                            .as_str()
                            .is_some_and(|x| x.replace('\\', "/").ends_with(datei))
                })
                .count()
        })
    }

    /// Die Zählung des Falls (siehe Modul); druckt sie und prüft „doppelte Schritte = 0“.
    fn zaehlung(&self, fall: &str) {
        assert_eq!(self.x.zustand("wf"), TaskState::Completed, "{fall}");
        let anfragen = chat_anfragen(&self.server);
        let (mut ziehungen, mut abschluss, mut doppelt) = (Vec::new(), Vec::new(), 0);
        let (mut nach_anfragen, mut nach_schreiben) = (0, 0);
        for (s, datei, inhalt) in SCHRITTE {
            let z = ziehungen_von(&self.x, Some(s));
            let a = abschluesse(&self.x, &task(s));
            doppelt += z.saturating_sub(1) + a.saturating_sub(1);
            ziehungen.push(z);
            abschluss.push(a);
            assert_eq!(z, 1, "{fall}: Ziehungen von {s}");
            assert_eq!(a, 1, "{fall}: Abschlüsse von {s}");
            assert_eq!(
                lies(&self.x.a.proj, datei).as_deref(),
                Some(inhalt),
                "{fall}: {datei}"
            );
            let (ab, seq) = self.belegt[s];
            nach_anfragen += anfragen[ab..]
                .iter()
                .filter(|a| a.to_string().contains(&marke(s)))
                .count();
            nach_schreiben += self.schreibaufrufe(datei, seq);
        }
        assert_eq!(
            ziehungen_von(&self.x, None),
            1,
            "{fall}: Start des Workflow"
        );
        assert_eq!(
            abschluesse(&self.x, "wf"),
            1,
            "{fall}: Abschluss des Workflow"
        );
        assert_eq!(doppelt, 0, "{fall}: doppelte Schritte");
        assert_eq!(
            nach_anfragen, 0,
            "{fall}: Modellanfragen für abgeschlossene Schritte"
        );
        assert_eq!(
            nach_schreiben, 0,
            "{fall}: Schreibaufrufe auf abgeschlossene Dateien"
        );
        // AP 4.J-b, KJ-7.1: genau ein Memory-Eintrag, mit den Dateien aller Schritte im Endstand
        let wissen = self.x.a.ereignisse(EREIGNIS);
        assert_eq!(wissen.len(), 1, "{fall}: {wissen:?}");
        let mut dateien: Vec<Value> = SCHRITTE
            .iter()
            .map(|(_, d, i)| json!({ "pfad": d, "sha256": sha256_hex(i.as_bytes()) }))
            .collect();
        dateien.sort_by_key(|d| d["pfad"].to_string());
        assert_eq!(wissen[0]["eintrag"]["dateien"], json!(dateien), "{fall}");
        self.x.kette_ok();
        println!(
            "{fall}: Ziehungen je Schritt {ziehungen:?}, Abschlüsse je Schritt {abschluss:?}, \
             doppelte Schritte (G-E1) {doppelt}, Schreibaufrufe auf Dateien abgeschlossener \
             Schritte (G-E2) {nach_schreiben}, Modellanfragen für abgeschlossene Schritte \
             {nach_anfragen}, Modellanfragen gesamt {}, Workflow COMPLETED, Hash-Kette und \
             Projektion gültig",
            anfragen.len()
        );
    }
}

/// Der fortgesetzte Schritt 3: dieselbe Ziehung, dieselbe Sitzung, abgeschlossen.
fn fortgesetzt(e: &Value) {
    let s = &e["schritt"];
    assert_eq!(s["id"], "s3", "{e}");
    assert_eq!(s["gezogen"], false, "keine zweite Ziehung: {e}");
    assert_eq!(s["sitzung_neu"], false, "dieselbe Sitzung: {e}");
    assert_eq!(s["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert_eq!(s["zustand"], "COMPLETED", "{e}");
}

/// KJ-5.1 (E-a): Abbruch nach Abschluss von Schritt 2. Der nächste Aufruf zieht Schritt 3 und
/// endet im ersten Modellaufruf; der Neustart setzt Schritt 3 fort, ohne Schritt 1 oder 2 noch
/// einmal anzufassen.
#[test]
fn kj_5_1_abbruch_nach_schritt_2() {
    let mut l = Lauf::neu(false);
    l.zwei_schritte();
    l.antwort("s3", vec![haengt()]);
    l.abbrechen_nach(l.anfragen() + 1);
    assert_eq!(l.x.zustand(&task("s3")), TaskState::Running);
    assert_eq!(ziehungen_von(&l.x, Some("s3")), 1);
    assert!(!l.x.existiert(&task("s4")));
    l.x.kette_ok();

    l.normal("s3");
    fortgesetzt(&l.aufruf());
    l.normal("s4");
    l.bis_fertig();
    l.zaehlung("KJ-5.1 (E-a)");
}

/// KJ-5.2 (E-b): Abbruch mitten in Schritt 3, nachdem `src/registry.c` geschrieben ist. Die
/// Arbeit bleibt; der Neustart setzt Schritt 3 mit dem Hinweis fort und schließt nach dem Bau ab.
#[test]
fn kj_5_2_abbruch_mitten_in_schritt_3() {
    let mut l = Lauf::neu(false);
    l.zwei_schritte();
    let (datei, inhalt) = datei_von("s3");
    l.antwort("s3", vec![relativ(datei, inhalt), haengt()]);
    l.abbrechen_nach(l.anfragen() + 2);
    assert_eq!(lies(&l.x.a.proj, datei).as_deref(), Some(REGISTRY_C));
    assert_eq!(l.x.zustand(&task("s3")), TaskState::Running);
    l.x.kette_ok();

    l.antwort("s3", vec![text("Done.")]);
    let n = l.anfragen();
    let e = l.aufruf();
    fortgesetzt(&e);
    assert_eq!(e["schritt"]["wiederaufnahme"]["unterbrochen"], true, "{e}");
    let t = chat_anfragen(&l.server)[n..]
        .iter()
        .map(Value::to_string)
        .find(|a| a.contains(&marke("s3")))
        .expect("Anfrage von s3");
    assert!(t.contains(HINWEIS_PRAEFIX), "{t}");
    assert!(
        t.contains("| file written by this step: src/registry.c"),
        "{t}"
    );
    l.normal("s4");
    l.bis_fertig();
    l.zaehlung("KJ-5.2 (E-b)");
}

/// KJ-5.3 (E-c, Testbroker): Der Broker geht im Prüflauf von Schritt 3 verloren (die Startzeile
/// steht im Journal, das Ende nicht); der Prüf-Task ist `RECOVERY_REQUIRED`. Ein Mensch bestätigt
/// `broker recover`; der Auftrag läuft nie wieder, der Schritt setzt in seiner Sitzung fort und
/// zieht einen neuen Prüflauf.
#[test]
fn kj_5_3_abbruch_im_prueflauf_von_schritt_3() {
    let mut l = Lauf::neu(false);
    l.zwei_schritte();
    {
        let mut heim = l.x.quelle.heim.lock().expect("heim");
        let b = heim.as_mut().expect("broker");
        b.verloren_bei_start = Some(b.starts + 1);
    }
    let (datei, inhalt) = datei_von("s3");
    l.antwort("s3", vec![relativ(datei, inhalt), bauaufruf()]);
    let (code, out, err) = l.x.schritt_mit("2");
    assert_eq!(code, 0, "{err}\n{out}");
    l.vermerken();
    let pruef: Vec<String> =
        l.x.pruef_tasks()
            .into_iter()
            .map(|(t, _)| t)
            .filter(|t| l.x.zustand(t) == TaskState::RecoveryRequired)
            .collect();
    assert_eq!(pruef.len(), 1, "{pruef:?}");
    assert_eq!(l.x.zustand(&task("s3")), TaskState::Running);
    let jobs = l.x.a.ereignisse("sandbox.angefordert").len();

    let (code, out, err) = l.x.broker_recover(
        &[
            "--von",
            "alice",
            "--grund",
            "broker lost during the check run of step 3",
        ],
        bestaetigen,
    );
    assert_eq!(code, 0, "{err}\n{out}");
    assert_eq!(json_von(&out)["pruefauftrag"]["zustand"], "FAILED", "{out}");
    assert_eq!(l.x.zustand(&pruef[0]), TaskState::Failed);

    l.antwort("s3", vec![text("Done.")]);
    fortgesetzt(&l.aufruf());
    let neu = l.x.a.ereignisse("sandbox.angefordert");
    assert!(neu.len() > jobs, "neuer Prüflauf");
    let verloren = &l.x.a.ereignisse("sandbox.recover")[0]["job_id"];
    assert_eq!(
        neu.iter().filter(|p| p["job_id"] == *verloren).count(),
        1,
        "der verlorene Auftrag wurde nie wiederholt"
    );
    l.normal("s4");
    l.bis_fertig();
    l.zaehlung("KJ-5.3 (E-c, Testbroker)");
}

/// KJ-5.4 (E-d): K = 2, Funktion und Test unabhängig; der Prozess wird beendet, während beide
/// Züge im Modellaufruf warten. Die nächsten Runden setzen beide fort, ziehen danach Registry und
/// Changelog je einmal.
#[test]
fn kj_5_4_abbruch_waehrend_zweier_zuege() {
    let mut l = Lauf::neu(true);
    l.antwort("s1", vec![haengt()]);
    l.antwort("s2", vec![haengt()]);
    l.abbrechen_nach(2);
    for s in ["s1", "s2"] {
        assert_eq!(l.x.zustand(&task(s)), TaskState::Running, "{s}");
        assert_eq!(ziehungen_von(&l.x, Some(s)), 1, "{s}");
    }
    assert!(!l.x.existiert(&task("s3")));
    l.x.kette_ok();

    for s in SCHRITTE.map(|(s, _, _)| s) {
        l.normal(s);
    }
    let e = l.aufruf();
    for g in e["runde"].as_array().expect("runde") {
        assert_eq!(g["schritt"]["gezogen"], false, "keine zweite Ziehung: {g}");
        assert_eq!(g["schritt"]["sitzung_neu"], false, "dieselbe Sitzung: {g}");
        assert_eq!(g["schritt"]["wiederaufnahme"]["unterbrochen"], true, "{g}");
    }
    l.bis_fertig();
    l.zaehlung("KJ-5.4 (E-d, K = 2)");
}

/// KJ-5.5: Zwei Abbrüche hintereinander im ersten Modellaufruf von Schritt 3, ohne Fortschritt
/// dazwischen; der dritte Aufruf setzt in derselben Sitzung fort, ohne zweite Ziehung.
#[test]
fn kj_5_5_zwei_abbrueche_hintereinander() {
    let mut l = Lauf::neu(false);
    l.zwei_schritte();
    for _ in 0..2 {
        l.antwort("s3", vec![haengt()]);
        l.abbrechen_nach(l.anfragen() + 1);
        assert_eq!(l.x.zustand(&task("s3")), TaskState::Running);
        assert_eq!(ziehungen_von(&l.x, Some("s3")), 1);
    }
    l.normal("s3");
    fortgesetzt(&l.aufruf());
    l.normal("s4");
    l.bis_fertig();
    l.zaehlung("KJ-5.5 (zwei Abbrüche)");
}

fn projektion_setzen(l: &Lauf, sql: &str) {
    let c = rusqlite::Connection::open(&l.x.a.db).expect("db");
    assert_eq!(c.execute(sql, []).expect("sql"), 1, "{sql}");
}

/// KJ-5.6 (AJ-3): Nach einem Abbruch in Schritt 3 steht Schritt 1 in der Projektion wieder als
/// `RUNNING` (die Ereignisse sagen `COMPLETED`): kein Zug, kein Ereignis, keine Modellanfrage, im
/// Prozess und als eigener Prozess. Stimmt die Projektion wieder, setzt der nächste Aufruf
/// Schritt 3 fort, ohne Doppel.
#[test]
fn kj_5_6_manipulierte_projektion_haelt_an() {
    let mut l = Lauf::neu(false);
    l.zwei_schritte();
    let (datei, inhalt) = datei_von("s3");
    l.antwort("s3", vec![relativ(datei, inhalt), haengt()]);
    l.abbrechen_nach(l.anfragen() + 2);

    projektion_setzen(
        &l,
        "UPDATE tasks SET state = 'RUNNING' WHERE id = 'wf.schritt-s1'",
    );
    let (n, c) = (l.x.a.anzahl_ereignisse(), l.anfragen());
    let err = l.x.fehler();
    assert!(err.contains(PROJEKTION_ABWEICHEND), "{err}");
    let aus = prozess_befehl(&l.x).output().expect("proxy-goose");
    assert_eq!(aus.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&aus.stderr).contains(PROJEKTION_ABWEICHEND),
        "{aus:?}"
    );
    assert_eq!(l.x.a.anzahl_ereignisse(), n, "kein Ereignis");
    assert_eq!(l.anfragen(), c, "keine Modellanfrage");

    projektion_setzen(
        &l,
        "UPDATE tasks SET state = 'COMPLETED' WHERE id = 'wf.schritt-s1'",
    );
    l.antwort("s3", vec![text("Done.")]);
    fortgesetzt(&l.aufruf());
    l.normal("s4");
    l.bis_fertig();
    l.zaehlung("KJ-5.6 (Projektion)");
}
