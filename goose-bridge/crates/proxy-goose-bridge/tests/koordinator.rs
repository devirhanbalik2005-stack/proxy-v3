//! AP 4.I-b, I-V12 (Spezifikation `ap4/AP4_4I_B_SPEZIFIKATION.md`, Abschnitt 5, S-C): Koordinator
//! mit bis zu K Strängen. `proxy-goose schritt` arbeitet bei `parallel` > 1 im freigegebenen Plan
//! als Koordinator: je Aufruf eine Runde, je Strang eine Arbeitskopie (I-V11). Skript-Server
//! (**kein Modell**, keine Leistungsaussage; Antworten je Strang über die Marke des Schritt-Task),
//! Testbroker mit nachgebautem GCC.
//!
//! - KI-12.4 (AK-11): K = 3, Server mit 2 Slots: zwei Stränge, der dritte Schritt wird nicht
//!   gezogen; Stränge mit verschiedener Kontextgröße laufen nacheinander (F-P7).
//! - KI-12.5 (AK-14): zwei Stränge gleichzeitig, ein Brokerzugang, Prüfläufe nacheinander, kein
//!   `BUSY`, der wartende Strang ohne Zustandswechsel; Übernahme als Vorlauf, der zweite Strang
//!   wird aufgefrischt und im nächsten Aufruf neu gebaut; der abhängige Schritt beginnt erst danach.
//! - KI-12.6: ein Strang scheitert (`NOT_VERIFIED`): der andere endet regulär, keine neue Ziehung,
//!   Workflow `BLOCKED`.
//! - KI-12.7: Planänderung aus einem Strang: der Zug des anderen wird an Goose abgebrochen, offene
//!   Schritte `CANCELLED`, Kopien bleiben. AP 4.J, KJ-1.5: Ende der Züge mit Ausgang
//!   `planaenderung` und `abgebrochen`.
//! - KI-12.8: Abbruch des Prozesses mit zwei laufenden Strängen (externer Killer, ADR-014): der
//!   nächste Aufruf setzt beide in ihren Sitzungen fort, ohne zweite Ziehung.
//! - KI-12.9 (AK-10): `--straenge` senkt K, hebt es nie; ungültige Werte abgelehnt.
//! - KI-12.10 (AK-16): manipulierte Projektion (zweiter aktiver Schritt bei K = 1, freier Platz
//!   bei K = 2): nichts läuft.
//!
//! - AP 4.K-a, K-V4: Frist und Mitschrift einer Runde.
//! - AP 4.J-a, KJ-2.7: Befund eines unterbrochenen Strangs aus seiner Kopie (externer Killer).
//! - AP 4.J-a, KJ-3.4: nur der unterbrochene Strang bekommt den Hinweis (externer Killer).
//! - KI-12.8b (UW-8, Befund I-V12): solange eine begonnene Übernahme nicht beendet ist, kein Zug
//!   und keine andere Übernahme.
//! - I-V13, KI-13.1 bis KI-13.3 (AK-7, AK-8, AK-13): parallele Stränge ohne Kollision, genau ein
//!   Konflikt bei überlappender Datei, abhängiger Schritt erst nach beiden Übernahmen. KI-13.4
//!   (Windows, echter Broker und GCC) steht in `e2e_straenge.rs`.
//!
//! KI-12.1 bis KI-12.3 stehen in `proxy-plan` und `proxy-tasks`.

mod gemeinsam;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use gemeinsam::abbruchhilfe::ohne_broker;
use gemeinsam::ablaufhilfe::{plan_mit, schritt_json, Ablauf, KAPUTT};
use gemeinsam::skriptserver::{props_json, Chat, Props, Skriptserver};
use gemeinsam::strangdateien::{lies, relativ, stand_von};
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{
    chat_anfragen, json_von, laufzeit, profiltext, rufen_mit, skript, text, texte, ALIAS, KONTEXT,
    MODELL,
};
use proxy_goose_bridge::ablauf::PROJEKTION_ABWEICHEND;
use proxy_goose_bridge::cli::{BrokerAngaben, BrokerQuelle};
use proxy_goose_bridge::planung::WERKZEUG_NEU_VOLL;
use proxy_goose_bridge::pruefung::{BrokerZugang, Verbindung};
use proxy_goose_bridge::strang;
use proxy_goose_bridge::wiederaufnahme::HINWEIS_PRAEFIX;
use proxy_tasks::{TaskManager, TaskState};
use serde_json::{json, Value};

const ALIAS2: &str = "coder-test-2";
const C_H: &str = "int c(void);\n";
const C_C: &str = "int c(void){return 3;}\n";
const D_C: &str = "int d(void){return 4;}\n";

/// Das Programm `proxy-goose` aus diesem Paket (externer Killer, KI-12.8).
const PROGRAMM: &str = env!("CARGO_BIN_EXE_proxy-goose");

// ---------------------------------------------------------------------------------------------
// Aufbau

/// Plan mit `parallel` = `k`.
fn plan_k(k: u32, schritte: Vec<Value>) -> Value {
    let mut p = plan_mit(schritte);
    p["parallel"] = json!(k);
    p
}

/// Ein Schritt der Rolle `rolle`.
fn schritt_rolle(id: &str, datei: &str, dep: &[&str], rolle: &str) -> Value {
    let mut s = schritt_json(id, &format!("Write {datei}"), datei, dep);
    s["rolle"] = json!(rolle);
    s
}

/// Profil mit einem Server `k1` (alle Stufen) mit `slots` Slots, Regel `coder` → S2.
fn profil_ein_server(port: u16, slots: u32) -> String {
    profiltext(port, slots, true)
}

/// Profil mit zwei Servern gleicher Slots, aber verschiedener Kontextgröße: `k1` (S1, S2,
/// Kontext [`KONTEXT`]) für `coder`, `k2` (S3, halber Kontext) für `coder2`.
fn profil_zwei_kontexte(port1: u16, port2: u16) -> String {
    format!(
        "format = 1\n[[gpu]]\nnr = 0\nspeicher_mib = 16000\n\
         [[profil]]\nname = \"tief\"\n\
         [[profil.server]]\nname = \"k1\"\nstufen = [\"S1\", \"S2\"]\nengine = \"llama.cpp\"\n\
         url = \"http://127.0.0.1:{port1}\"\nmodell_alias = \"{ALIAS}\"\n\
         modell_datei = \"{MODELL}\"\nmodell_sha256 = \"{sha}\"\nkontext = {KONTEXT}\nslots = 2\n\
         vram_mib = [6000]\n\
         [[profil.server]]\nname = \"k2\"\nstufen = [\"S3\"]\nengine = \"llama.cpp\"\n\
         url = \"http://127.0.0.1:{port2}\"\nmodell_alias = \"{ALIAS2}\"\n\
         modell_datei = \"{MODELL}\"\nmodell_sha256 = \"{sha}\"\nkontext = {klein}\nslots = 2\n\
         vram_mib = [6000]\n\
         [routing]\nstandard_stufe = \"S2\"\n\
         stufen = {{ S1 = \"tief\", S2 = \"tief\", S3 = \"tief\" }}\n\
         rollen = {{ coder = \"S2\", coder2 = \"S3\" }}\n",
        sha = "cd".repeat(32),
        klein = KONTEXT / 2
    )
}

/// Marke eines Strangs in jeder Anfrage seines Zuges (Nachricht des Schritt-Zuges).
fn marke(id: &str) -> String {
    format!("(step task wf.schritt-{id})")
}

fn verzoegert(mut c: Chat, ms: u64) -> Chat {
    c.verzoegerung = Duration::from_millis(ms);
    c
}

/// Eine Antwort, die erst nach Ende des Tests käme: der Zug wartet im Modellaufruf.
fn haengt() -> Chat {
    verzoegert(text("Thinking."), 600_000)
}

/// Broker, der vor jeder Verbindung `pause` wartet (ein langer Prüflauf, NB-2).
struct Langsam {
    innen: Box<dyn BrokerZugang>,
    pause: Duration,
}

impl BrokerZugang for Langsam {
    fn verbinden(&mut self, tm: &mut TaskManager) -> Result<Verbindung<'_>, String> {
        std::thread::sleep(self.pause);
        self.innen.verbinden(tm)
    }
}

/// Quelle mit dem verliehenen Testbroker des Ablaufs, dessen Verbindungen `pause` warten.
struct LangsameQuelle<'a> {
    innen: &'a dyn BrokerQuelle,
    pause: Duration,
}

impl BrokerQuelle for LangsameQuelle<'_> {
    fn starten(
        &self,
        angaben: &BrokerAngaben,
        tm: &mut TaskManager,
    ) -> Result<Box<dyn BrokerZugang>, String> {
        Ok(Box::new(Langsam {
            innen: self.innen.starten(angaben, tm)?,
            pause: self.pause,
        }))
    }
}

/// Workflow `wf` mit freigegebenem Plan (mit `parallel`) und Prüfplan.
struct Fall {
    x: Ablauf,
    server: Skriptserver,
    zweiter: Option<Skriptserver>,
    _rt: tokio::runtime::Runtime,
    _n: std::sync::MutexGuard<'static, ()>,
}

impl Fall {
    /// Ein Server mit `slots` Slots; Prüfplan mit `laeufe` Läufen.
    fn neu(plan: Value, slots: u32, laeufe: u32) -> Fall {
        let n = nacheinander();
        let rt = laufzeit();
        let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
        server.aendern(|sk| {
            sk.props = Props::Antwort(200, props_json(ALIAS, MODELL, KONTEXT, u64::from(slots)))
        });
        let x = Ablauf::neu_mit_profil(
            server.port,
            plan,
            Some((laeufe, 3_600_000)),
            Some(profil_ein_server(server.port, slots)),
        );
        Fall {
            x,
            server,
            zweiter: None,
            _rt: rt,
            _n: n,
        }
    }

    /// Zwei Server mit verschiedener Kontextgröße (je 2 Slots).
    fn zwei_kontexte(plan: Value) -> Fall {
        let n = nacheinander();
        let rt = laufzeit();
        let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
        let zweiter = rt.block_on(Skriptserver::starten(skript(ALIAS2, Vec::new())));
        server.aendern(|sk| sk.props = Props::Antwort(200, props_json(ALIAS, MODELL, KONTEXT, 2)));
        zweiter.aendern(|sk| {
            sk.props = Props::Antwort(200, props_json(ALIAS2, MODELL, KONTEXT / 2, 2))
        });
        let x = Ablauf::neu_mit_profil(
            server.port,
            plan,
            Some((8, 3_600_000)),
            Some(profil_zwei_kontexte(server.port, zweiter.port)),
        );
        Fall {
            x,
            server,
            zweiter: Some(zweiter),
            _rt: rt,
            _n: n,
        }
    }

    /// Antworten für den Strang des Schritts `id` (auf dem Server `s`).
    fn je_auf(s: &Skriptserver, id: &str, folge: Vec<Chat>) {
        s.aendern(|sk| {
            sk.je.retain(|(m, _)| *m != marke(id));
            sk.je.push((marke(id), folge.into()));
        });
    }

    fn je(&self, id: &str, folge: Vec<Chat>) {
        Self::je_auf(&self.server, id, folge);
    }

    /// Argumente von `schritt` mit höchstens `max` Modellschritten und `extra`.
    fn args(&self, max: &str, extra: &[&str]) -> Vec<String> {
        let mut a = self.x.schritt_args(max);
        a.extend(extra.iter().map(|s| (*s).to_owned()));
        a
    }

    /// Eine Runde im Prozess (Testbroker des Ablaufs, über `quelle`).
    fn rufen_ueber(
        &self,
        quelle: &dyn BrokerQuelle,
        max: &str,
        extra: &[&str],
    ) -> (i32, String, String) {
        let args = self.args(max, extra);
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        rufen_mit(&a, quelle)
    }

    fn rufen(&self, max: &str, extra: &[&str]) -> (i32, String, String) {
        self.rufen_ueber(&self.x.quelle, max, extra)
    }

    fn runde(&self) -> Value {
        self.runde_mit("10", &[])
    }

    fn runde_mit(&self, max: &str, extra: &[&str]) -> Value {
        let (code, out, err) = self.rufen(max, extra);
        assert_eq!(code, 0, "{err}\n{out}");
        json_von(&out)
    }

    fn fehler(&self, extra: &[&str]) -> String {
        let (code, out, err) = self.rufen("10", extra);
        assert_eq!(code, 1, "schritt sollte scheitern: {out}");
        err
    }

    fn proj(&self) -> &Path {
        &self.x.a.proj
    }

    fn kopie(&self, id: &str) -> PathBuf {
        self.x
            .a
            .wurzel
            .join(strang::ORDNER)
            .join(format!("wf.schritt-{id}"))
    }

    /// Ziehungen eines Schritts (`None`: Start des Workflow).
    fn ziehungen(&self, schritt: Option<&str>) -> usize {
        self.x
            .ziehungen()
            .iter()
            .filter(|e| e["schritt"].as_str() == schritt)
            .count()
    }

    /// Zustände, die `task` durchlaufen hat (Ziel jedes Übergangs, in Folge).
    fn verlauf(&self, task: &str) -> Vec<String> {
        self.x.a.tm(|tm| {
            tm.store()
                .task_events(task)
                .expect("events")
                .into_iter()
                .filter(|e| e.kind == "task.transition")
                .map(|e| {
                    e.payload_value().expect("payload")["to"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned()
                })
                .collect()
        })
    }

    /// Folgenummern der Ereignisse von `task` (erstes, letztes).
    fn spanne(&self, task: &str) -> (i64, i64) {
        self.x.a.tm(|tm| {
            let e = tm.store().task_events(task).expect("events");
            (
                e.first().expect("ereignis").seq,
                e.last().expect("ereignis").seq,
            )
        })
    }

    /// Folgenummern der Ereignisse `kind`, deren Nutzlast `passt`.
    fn folgenummern(&self, kind: &str, passt: impl Fn(&Value) -> bool) -> Vec<i64> {
        self.x.a.tm(|tm| {
            tm.store()
                .events()
                .expect("events")
                .into_iter()
                .filter(|e| e.kind == kind && passt(&e.payload_value().expect("payload")))
                .map(|e| e.seq)
                .collect()
        })
    }

    fn projektion_setzen(&self, sql: &str) {
        let c = rusqlite::Connection::open(&self.x.a.db).expect("db");
        assert_eq!(c.execute(sql, []).expect("sql"), 1, "{sql}");
    }
}

/// Eintrag des Strangs `id` in der Runde.
fn strang_von<'a>(e: &'a Value, id: &str) -> &'a Value {
    e["runde"]
        .as_array()
        .and_then(|r| r.iter().find(|g| g["id"] == id))
        .unwrap_or_else(|| panic!("Strang {id} nicht in der Runde: {e}"))
}

fn ids(e: &Value, feld: &str) -> Vec<String> {
    e[feld]
        .as_array()
        .map(|l| {
            l.iter()
                .filter_map(|g| g["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn grund<'a>(e: &'a Value, id: &str) -> &'a str {
    e["wartend"]
        .as_array()
        .and_then(|r| r.iter().find(|g| g["id"] == id))
        .and_then(|g| g["grund"].as_str())
        .unwrap_or_else(|| panic!("{id} wartet nicht: {e}"))
}

// ---------------------------------------------------------------------------------------------
// KI-12.5: zwei Stränge, Prüfläufe nacheinander, Übernahme, abhängiger Schritt danach

/// KI-12.5: Zwei unabhängige Stränge laufen gleichzeitig (beide Modellaufrufe überlappen), bauen
/// über einen Brokerzugang nacheinander (jeder Prüflauf 1 s verzögert): beide Prüf-Tasks
/// `COMPLETED`, keiner `BLOCKED` (kein `BUSY`), die Läufe überlappen im Event Store nicht, und die
/// Schritt-Tasks wechseln während des Wartens keinen Zustand. `s1` wird als Vorlauf übernommen;
/// `s2` wird danach aufgefrischt (der Hauptordner hat sich geändert) und im nächsten Aufruf in
/// derselben Sitzung ohne neue Ziehung neu gebaut und übernommen. `s3` hängt von beiden ab und
/// beginnt erst in der dritten Runde; dann schließt der Workflow ab.
#[test]
fn ki_12_5_zwei_straenge_pruefen_nacheinander() {
    let f = Fall::neu(
        plan_k(
            2,
            vec![
                schritt_json("s1", "Declare c", "include/c.h", &[]),
                schritt_json("s2", "Implement d", "src/d.c", &[]),
                schritt_json("s3", "Implement c", "src/c.c", &["s1", "s2"]),
            ],
        ),
        2,
        8,
    );
    let zeigen = f.x.ok(&["arbeitsplan", "zeigen", "--task", "wf"]);
    assert_eq!(zeigen["parallel"], 2, "{zeigen}");
    assert_eq!(zeigen["plan"]["parallel"], 2, "{zeigen}");

    f.je(
        "s1",
        vec![verzoegert(relativ("include/c.h", C_H), 400), text("Done.")],
    );
    f.je(
        "s2",
        vec![verzoegert(relativ("src/d.c", D_C), 400), text("Done.")],
    );
    let quelle = LangsameQuelle {
        innen: &f.x.quelle,
        pause: Duration::from_millis(1000),
    };
    let (code, out, err) = f.rufen_ueber(&quelle, "10", &[]);
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    assert_eq!(e["parallel"], json!({ "k": 2, "wirksam": 2 }), "{e}");
    assert_eq!(ids(&e, "runde"), ["s1", "s2"], "{e}");
    assert!(ids(&e, "wartend").is_empty(), "s3 ist nicht bereit: {e}");
    assert_eq!(e["workflow_gestartet"], true);
    assert!(
        f.server.hoechstens_gleichzeitig() >= 2,
        "die Züge laufen gleichzeitig"
    );
    let s1 = strang_von(&e, "s1");
    let s2 = strang_von(&e, "s2");
    for s in [s1, s2] {
        assert_eq!(s["schritt"]["gezogen"], true, "{s}");
        assert_eq!(s["schritt"]["stop_gate"]["ergebnis"], "PASS", "{s}");
        assert!(s["fehler"].is_null(), "{s}");
    }
    assert_eq!(s1["schritt"]["zustand"], "COMPLETED", "{s1}");
    assert_eq!(s1["strang"]["ergebnis"], "uebernommen", "{s1}");
    assert_eq!(s2["schritt"]["zustand"], "RUNNING", "{s2}");
    assert_eq!(s2["strang"]["ergebnis"], "aufgefrischt", "{s2}");
    assert_eq!(
        s1["schritt"]["wahl"]["herkunft"], "rule",
        "Stufe der Rolle: {s1}"
    );

    // Prüfläufe nacheinander, kein BUSY, keine Überlappung
    let pt = f.x.pruef_tasks();
    assert_eq!(pt.len(), 2, "{pt:?}");
    for (t, _) in &pt {
        assert_eq!(f.x.zustand(t), TaskState::Completed, "{t}");
        assert!(!f.verlauf(t).contains(&"BLOCKED".to_owned()), "{t}");
    }
    let (a, b) = (f.spanne(&pt[0].0), f.spanne(&pt[1].0));
    assert!(a.1 < b.0 || b.1 < a.0, "Läufe überlappen: {a:?} {b:?}");
    // Wartende Stränge wechseln keinen Zustand (nur der Weg nach RUNNING und der Abschluss)
    assert_eq!(
        f.verlauf("wf.schritt-s2"),
        [
            "ANALYZING",
            "PLANNING",
            "AWAITING_APPROVAL",
            "READY",
            "RUNNING"
        ]
    );
    assert_eq!(lies(f.proj(), "include/c.h").as_deref(), Some(C_H));
    assert_eq!(lies(f.proj(), "src/d.c"), None, "s2 noch nicht übernommen");
    assert_eq!(
        lies(&f.kopie("s2"), "include/c.h").as_deref(),
        Some(C_H),
        "aufgefrischt"
    );

    // Runde 2: s2 baut neu (dieselbe Sitzung, keine Ziehung) und wird übernommen; s3 noch nicht
    f.je("s2", vec![text("Done.")]);
    let e = f.runde();
    assert_eq!(ids(&e, "runde"), ["s2"], "{e}");
    let s2 = strang_von(&e, "s2");
    assert_eq!(s2["schritt"]["gezogen"], false, "{s2}");
    assert_eq!(s2["schritt"]["sitzung_neu"], false, "{s2}");
    assert_eq!(s2["schritt"]["zustand"], "COMPLETED", "{s2}");
    assert_eq!(lies(f.proj(), "src/d.c").as_deref(), Some(D_C));
    assert!(!f.x.existiert("wf.schritt-s3"), "Ziehungen nur zu Beginn");
    assert_eq!(
        f.x.pruef_tasks().len(),
        3,
        "neuer Prüflauf nach dem Auffrischen"
    );

    // Runde 3: s3 baut den gemeinsamen Stand; Workflow abgeschlossen
    f.je("s3", vec![relativ("src/c.c", C_C), text("Done.")]);
    let e = f.runde();
    assert_eq!(ids(&e, "runde"), ["s3"], "{e}");
    assert_eq!(strang_von(&e, "s3")["schritt"]["zustand"], "COMPLETED");
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["abgeschlossen"], true, "{e}");
    for (rel, inhalt) in [("include/c.h", C_H), ("src/d.c", D_C), ("src/c.c", C_C)] {
        assert_eq!(lies(f.proj(), rel).as_deref(), Some(inhalt), "{rel}");
    }
    assert_eq!(f.ziehungen(None), 1);
    for s in ["s1", "s2", "s3"] {
        assert_eq!(f.ziehungen(Some(s)), 1, "{s}");
        assert!(!f.kopie(s).exists(), "Kopie von {s} entfernt");
    }
    f.x.kette_ok();
}

// ---------------------------------------------------------------------------------------------
// KI-12.4: Slots und Kontextgröße

/// KI-12.4 (a): K = 3, aber der Server der Stufe hat 2 Slots: zwei Stränge; der dritte Schritt
/// wartet mit Grund und wird nicht gezogen. Nie mehr als 2 Modellaufrufe gleichzeitig.
#[test]
fn ki_12_4_slots_begrenzen_die_straenge() {
    let f = Fall::neu(
        plan_k(
            3,
            vec![
                schritt_json("s1", "Declare c", "include/c.h", &[]),
                schritt_json("s2", "Implement d", "src/d.c", &[]),
                schritt_json("s3", "Implement c", "src/c.c", &[]),
            ],
        ),
        2,
        8,
    );
    f.je("s1", vec![verzoegert(relativ("include/c.h", C_H), 300)]);
    f.je("s2", vec![verzoegert(relativ("src/d.c", D_C), 300)]);
    let e = f.runde_mit("1", &[]);
    assert_eq!(e["parallel"], json!({ "k": 3, "wirksam": 3 }), "{e}");
    assert_eq!(ids(&e, "runde"), ["s1", "s2"], "{e}");
    assert!(grund(&e, "s3").contains("all 2 slots"), "{e}");
    assert!(!f.x.existiert("wf.schritt-s3"));
    assert_eq!(f.ziehungen(Some("s3")), 0);
    assert!(f.server.hoechstens_gleichzeitig() <= 2);
    f.x.kette_ok();
}

/// KI-12.4 (b): Rollen auf Servern verschiedener Kontextgröße laufen nacheinander (F-P7, NB-4):
/// `s2` (Rolle `coder2`, halber Kontext) wartet, solange `s1` läuft, und wird nicht gezogen; der
/// zweite Server bekommt keine Anfrage. Ist `s1` erledigt, beginnt `s2` auf seinem Server.
#[test]
fn ki_12_4_verschiedene_kontextgroessen_nacheinander() {
    let f = Fall::zwei_kontexte(plan_k(
        2,
        vec![
            schritt_rolle("s1", "include/c.h", &[], "coder"),
            schritt_rolle("s2", "src/d.c", &[], "coder2"),
        ],
    ));
    let zweiter = f.zweiter.as_ref().expect("zweiter Server");
    f.je("s1", vec![relativ("include/c.h", C_H), text("Done.")]);
    let e = f.runde();
    assert_eq!(ids(&e, "runde"), ["s1"], "{e}");
    assert!(grund(&e, "s2").contains("F-P7"), "{e}");
    assert!(!f.x.existiert("wf.schritt-s2"));
    assert!(chat_anfragen(zweiter).is_empty());
    assert_eq!(strang_von(&e, "s1")["schritt"]["zustand"], "COMPLETED");

    Fall::je_auf(zweiter, "s2", vec![relativ("src/d.c", D_C), text("Done.")]);
    let e = f.runde();
    assert_eq!(ids(&e, "runde"), ["s2"], "{e}");
    let s2 = strang_von(&e, "s2");
    assert_eq!(s2["schritt"]["wahl"]["server"], "k2", "{s2}");
    assert_eq!(s2["schritt"]["zustand"], "COMPLETED", "{s2}");
    assert!(!chat_anfragen(zweiter).is_empty());
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    f.x.kette_ok();
}

// ---------------------------------------------------------------------------------------------
// KI-12.6: ein Strang scheitert

/// KI-12.6: Zwei Läufe im Prüfplan, geteilt (NB-9). `s2` baut zuerst und besteht; `s1` schreibt
/// später kaputten Code und verbraucht den letzten Lauf mit einem Fehlschlag: `NOT_VERIFIED`. `s2`
/// endet regulär (übernommen, `COMPLETED`); danach ist der Workflow `BLOCKED`, `s3` wird nie
/// gezogen und der nächste Aufruf tut nichts.
#[test]
fn ki_12_6_ein_strang_scheitert() {
    let f = Fall::neu(
        plan_k(
            2,
            vec![
                schritt_json("s1", "Implement c", "src/c.c", &[]),
                schritt_json("s2", "Implement d", "src/d.c", &[]),
                schritt_json("s3", "Declare c", "include/c.h", &[]),
            ],
        ),
        2,
        2,
    );
    f.je(
        "s1",
        vec![verzoegert(relativ("src/c.c", KAPUTT), 2500), text("Done.")],
    );
    f.je("s2", vec![relativ("src/d.c", D_C), text("Done.")]);
    let e = f.runde();
    assert!(grund(&e, "s3").contains("at most 2"), "{e}");
    let s1 = strang_von(&e, "s1");
    let s2 = strang_von(&e, "s2");
    assert_eq!(s1["schritt"]["zustand"], "NOT_VERIFIED", "{s1}");
    assert_eq!(s2["schritt"]["zustand"], "COMPLETED", "{s2}");
    assert_eq!(lies(f.proj(), "src/d.c").as_deref(), Some(D_C));
    assert_eq!(lies(f.proj(), "src/c.c"), None, "nichts vom gescheiterten");
    assert_eq!(e["zustand"], "BLOCKED", "{e}");
    assert!(
        e["meldung"]
            .as_str()
            .is_some_and(|m| m.contains("no further step is drawn")),
        "{e}"
    );
    let vorher = chat_anfragen(&f.server).len();
    let err = f.fehler(&[]);
    assert!(err.contains("BLOCKED"), "{err}");
    assert_eq!(chat_anfragen(&f.server).len(), vorher);
    assert!(!f.x.existiert("wf.schritt-s3"));
    assert_eq!(f.ziehungen(Some("s3")), 0);
    f.x.kette_ok();
}

// ---------------------------------------------------------------------------------------------
// KI-12.7: Planänderung beendet alle Stränge

/// KI-12.7: `s1` verlangt eine Planänderung, während der Zug von `s2` im Modellaufruf wartet
/// (Antwort erst nach 60 s): der Koordinator bricht den Zug von `s2` an Goose ab, die Runde
/// endet sofort. Beide Schritte `CANCELLED`, Freigabe zurückgezogen, Workflow `PLANNING`; die
/// Kopien bleiben liegen.
#[test]
fn ki_12_7_planaenderung_beendet_alle() {
    let f = Fall::neu(
        plan_k(
            2,
            vec![
                schritt_json("s1", "Declare c", "include/c.h", &[]),
                schritt_json("s2", "Implement d", "src/d.c", &[]),
            ],
        ),
        2,
        8,
    );
    let mut r = std::fs::read_to_string(&f.x.a.regeln).expect("regeln");
    r.push_str(&format!(
        "\n[[rule]]\nid = \"plan-werkzeuge\"\neffect = \"allow\"\ncategories = [\"mcp\"]\n\
         tools = [\"{WERKZEUG_NEU_VOLL}\"]\n"
    ));
    std::fs::write(&f.x.a.regeln, r).expect("regeln");
    f.je(
        "s1",
        vec![
            verzoegert(
                Chat {
                    werkzeug: Some((
                        WERKZEUG_NEU_VOLL.to_owned(),
                        json!({ "reason": "Step s2 must come first." }),
                    )),
                    ..Chat::default()
                },
                500,
            ),
            text("Stopping."),
        ],
    );
    f.je("s2", vec![verzoegert(text("Thinking."), 60_000)]);
    let start = Instant::now();
    let e = f.runde();
    assert!(
        start.elapsed() < Duration::from_secs(40),
        "abgebrochen, nicht abgewartet: {:?}",
        start.elapsed()
    );
    let s1 = strang_von(&e, "s1");
    let s2 = strang_von(&e, "s2");
    assert!(s1["schritt"]["planaenderung"].is_object(), "{s1}");
    assert!(
        s2["meldung"]
            .as_str()
            .is_some_and(|m| m.contains("cancelled")),
        "{s2}"
    );
    assert!(s2["fehler"].is_null(), "{s2}");
    assert_eq!(e["zustand"], "PLANNING", "{e}");
    assert!(
        e["meldung"]
            .as_str()
            .is_some_and(|m| m.contains("plan change")),
        "{e}"
    );
    for s in ["s1", "s2"] {
        assert_eq!(
            f.x.zustand(&format!("wf.schritt-{s}")),
            TaskState::Cancelled
        );
        assert!(f.kopie(s).is_dir(), "Kopie von {s} bleibt");
    }
    let err = f.fehler(&[]);
    assert!(
        err.contains("waits for approval") || err.contains("PLANNING") || err.contains("CANCELLED"),
        "{err}"
    );
    // AP 4.J, KJ-1.5: das Ende jedes Zuges nennt, warum er endete (`s1` verlangte die Änderung,
    // der Zug von `s2` wurde abgebrochen)
    for (s, ausgang) in [("s1", "planaenderung"), ("s2", "abgebrochen")] {
        let z: Vec<Value> = f.x.a.tm(|tm| {
            tm.store()
                .task_events(&format!("wf.schritt-{s}"))
                .expect("events")
                .into_iter()
                .filter(|e| e.kind == proxy_goose_bridge::zug::EREIGNIS_ZUG)
                .map(|e| e.payload_value().expect("payload"))
                .collect()
        });
        assert_eq!(z.len(), 2, "{s}: {z:?}");
        assert_eq!(z[0]["phase"], "beginn", "{s}: {z:?}");
        assert_eq!(z[1]["phase"], "ende", "{s}: {z:?}");
        assert_eq!(z[1]["ausgang"], ausgang, "{s}: {z:?}");
    }
    f.x.kette_ok();
}

/// AP 4.K-a, K-V4 (F-K9): Die Frist gilt für die ganze Runde. `s1` ist vorher fertig und wird
/// übernommen; der Zug von `s2` endet an der Frist, sein Task bleibt `RUNNING`, und die nächste
/// Runde setzt ihn in seiner Sitzung fort. Die Mitschrift enthält beide Sitzungen.
#[test]
fn frist_einer_runde() {
    let f = Fall::neu(
        plan_k(
            2,
            vec![
                schritt_json("s1", "Declare c", "include/c.h", &[]),
                schritt_json("s2", "Implement d", "src/d.c", &[]),
            ],
        ),
        2,
        8,
    );
    f.je("s1", vec![relativ("include/c.h", C_H), text("Done.")]);
    f.je("s2", vec![relativ("src/d.c", D_C), haengt()]);
    let mitschrift = f.x.a.wurzel.join("runde.jsonl");
    let datei = gemeinsam::zughilfe::pfad(&mitschrift);
    let start = Instant::now();
    let e = f.runde_mit("10", &["--frist-s", "10", "--mitschrift", &datei]);
    assert!(start.elapsed() < Duration::from_secs(60), "{e}");
    let (s1, s2) = (strang_von(&e, "s1"), strang_von(&e, "s2"));
    assert_eq!(s1["schritt"]["zustand"], "COMPLETED", "{s1}");
    assert!(s1["schritt"].get("frist_abgelaufen").is_none(), "{s1}");
    assert_eq!(s2["schritt"]["frist_abgelaufen"], true, "{s2}");
    assert_eq!(s2["schritt"]["zustand"], "RUNNING", "{s2}");
    assert!(s2["fehler"].is_null(), "{s2}");
    assert!(
        s2["meldung"]
            .as_str()
            .is_some_and(|m| m.contains("--frist-s")),
        "{s2}"
    );
    let sitzungen: std::collections::BTreeSet<String> = std::fs::read_to_string(&mitschrift)
        .expect("mitschrift")
        .lines()
        .map(|z| serde_json::from_str::<Value>(z).expect("json")["session_id"].to_string())
        .collect();
    assert_eq!(sitzungen.len(), 2, "{sitzungen:?}");

    f.je("s2", vec![text("Done.")]);
    let e = f.runde();
    let s2 = strang_von(&e, "s2");
    assert_eq!(s2["schritt"]["sitzung_neu"], false, "{s2}");
    // `s1` hat den Hauptordner geändert: `s2` wurde aufgefrischt und baut noch einmal
    f.je("s2", vec![text("Done.")]);
    let e = f.runde();
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    f.x.kette_ok();
}

// ---------------------------------------------------------------------------------------------
// KI-12.8: Abbruch des Prozesses mit zwei laufenden Strängen (externer Killer)

/// KI-12.8: `proxy-goose schritt` läuft als eigener Prozess (ohne Broker) und wird hart beendet,
/// während beide Stränge im Modellaufruf warten. Der nächste Aufruf (im Prozess, mit Testbroker)
/// setzt beide in ihren Sitzungen und Kopien fort: keine zweite Ziehung, keine neue Sitzung; jeder
/// Schritt schließt genau einmal ab.
#[test]
fn ki_12_8_abbruch_mit_zwei_laufenden_straengen() {
    let f = Fall::neu(
        plan_k(
            2,
            vec![
                schritt_json("s1", "Declare c", "include/c.h", &[]),
                schritt_json("s2", "Implement d", "src/d.c", &[]),
            ],
        ),
        2,
        8,
    );
    f.je("s1", vec![haengt()]);
    f.je("s2", vec![haengt()]);
    let mut args = Vec::new();
    let mut it = f.args("10", &[]).into_iter();
    while let Some(a) = it.next() {
        if a == "--broker" || a == "--broker-konfig" {
            it.next();
        } else {
            args.push(a);
        }
    }
    let mut k = Command::new(PROGRAMM)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("proxy-goose starten");
    let bis = Instant::now() + Duration::from_secs(180);
    while chat_anfragen(&f.server).len() < 2 {
        if let Some(st) = k.try_wait().expect("try_wait") {
            let mut t = String::new();
            if let Some(mut e) = k.stderr.take() {
                let _ = e.read_to_string(&mut t);
            }
            panic!("proxy-goose endete vor dem Abbruch ({st}): {t}");
        }
        assert!(Instant::now() < bis, "beide Stränge im Modellaufruf");
        std::thread::sleep(Duration::from_millis(20));
    }
    k.kill().expect("kill");
    assert!(!k.wait().expect("wait").success());
    assert_eq!(f.x.zustand("wf"), TaskState::Running);
    for s in ["s1", "s2"] {
        assert_eq!(f.x.zustand(&format!("wf.schritt-{s}")), TaskState::Running);
        assert_eq!(f.ziehungen(Some(s)), 1, "{s}");
        assert!(f.kopie(s).is_dir(), "{s}");
    }
    f.x.kette_ok();

    f.je("s1", vec![relativ("include/c.h", C_H), text("Done.")]);
    f.je("s2", vec![relativ("src/d.c", D_C), text("Done.")]);
    let e = f.runde();
    assert_eq!(e["workflow_gestartet"], false);
    for s in ["s1", "s2"] {
        let g = strang_von(&e, s);
        assert_eq!(g["schritt"]["gezogen"], false, "keine zweite Ziehung: {g}");
        assert_eq!(g["schritt"]["sitzung_neu"], false, "dieselbe Sitzung: {g}");
        // AP 4.J, J-V2: jeder Strang meldet seinen unterbrochenen Zug
        assert_eq!(g["schritt"]["wiederaufnahme"]["unterbrochen"], true, "{g}");
    }
    if f.x.zustand("wf") != TaskState::Completed {
        f.je("s2", vec![text("Done.")]);
        let e = f.runde();
        assert_eq!(e["zustand"], "COMPLETED", "{e}");
    }
    assert_eq!(f.ziehungen(None), 1);
    for s in ["s1", "s2"] {
        assert_eq!(f.ziehungen(Some(s)), 1, "{s}");
        let abschluesse = f
            .verlauf(&format!("wf.schritt-{s}"))
            .iter()
            .filter(|z| z.starts_with("COMPLETED"))
            .count();
        assert_eq!(abschluesse, 1, "{s}");
    }
    f.x.kette_ok();
}

/// AP 4.J-a, KJ-2.7: Befund eines Strangs aus seiner Arbeitskopie. `s1` schreibt `include/c.h` in
/// seiner Kopie und wartet dann im Modellaufruf, `s2` wartet von Anfang an; der Prozess wird hart
/// beendet (externer Killer). Die Fortsetzung meldet für `s1` den unterbrochenen Zug und die Datei
/// mit dem SHA-256 aus der Kopie (im Hauptordner fehlt sie noch), für `s2` keine Datei.
#[test]
fn kj_2_7_befund_eines_strangs_aus_der_kopie() {
    let f = Fall::neu(
        plan_k(
            2,
            vec![
                schritt_json("s1", "Declare c", "include/c.h", &[]),
                schritt_json("s2", "Implement d", "src/d.c", &[]),
            ],
        ),
        2,
        8,
    );
    f.je("s1", vec![relativ("include/c.h", C_H), haengt()]);
    f.je("s2", vec![haengt()]);
    let mut k = Command::new(PROGRAMM)
        .args(ohne_broker(f.args("10", &[])))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("proxy-goose starten");
    let bis = Instant::now() + Duration::from_secs(180);
    while chat_anfragen(&f.server).len() < 3 {
        if let Some(st) = k.try_wait().expect("try_wait") {
            let mut t = String::new();
            if let Some(mut e) = k.stderr.take() {
                let _ = e.read_to_string(&mut t);
            }
            panic!("proxy-goose endete vor dem Abbruch ({st}): {t}");
        }
        assert!(Instant::now() < bis, "beide Stränge im Modellaufruf");
        std::thread::sleep(Duration::from_millis(20));
    }
    k.kill().expect("kill");
    assert!(!k.wait().expect("wait").success());
    assert!(
        !f.x.a.proj.join("include").join("c.h").exists(),
        "nur in der Kopie geschrieben"
    );
    assert_eq!(lies(&f.kopie("s1"), "include/c.h").as_deref(), Some(C_H));

    f.je("s1", vec![text("Done.")]);
    f.je("s2", vec![relativ("src/d.c", D_C), text("Done.")]);
    let e = f.runde();
    let b1 = &strang_von(&e, "s1")["schritt"]["wiederaufnahme"];
    assert_eq!(b1["unterbrochen"], true, "{e}");
    let sha_c_h = proxy_sandbox::protokoll::Sha256Hex::von_bytes(C_H.as_bytes());
    assert_eq!(
        b1["dateien"],
        json!([{ "pfad": "include/c.h", "zustand": sha_c_h.as_str() }]),
        "aus der Kopie gelesen: {e}"
    );
    let b2 = &strang_von(&e, "s2")["schritt"]["wiederaufnahme"];
    assert_eq!(b2["unterbrochen"], true, "{e}");
    assert_eq!(b2["dateien"], json!([]), "{e}");
    f.x.kette_ok();
}

/// AP 4.J-a, KJ-3.4: Nur der unterbrochene Strang bekommt den Hinweis. Der erste Aufruf läuft als
/// eigener Prozess mit `--straenge 1`: nur `s1` wird gezogen, schreibt `include/c.h` und wartet
/// dann im Modellaufruf; der Prozess wird hart beendet. Die nächste Runde (zwei Stränge) setzt `s1`
/// fort und zieht `s2` neu: die Anfrage von `s1` enthält den Block, die von `s2` nicht.
#[test]
fn kj_3_4_nur_der_unterbrochene_strang_bekommt_den_hinweis() {
    let f = Fall::neu(
        plan_k(
            2,
            vec![
                schritt_json("s1", "Declare c", "include/c.h", &[]),
                schritt_json("s2", "Implement d", "src/d.c", &[]),
            ],
        ),
        2,
        8,
    );
    f.je("s1", vec![relativ("include/c.h", C_H), haengt()]);
    f.je("s2", vec![haengt()]);
    let mut k = Command::new(PROGRAMM)
        .args(ohne_broker(f.args("10", &["--straenge", "1"])))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("proxy-goose starten");
    let bis = Instant::now() + Duration::from_secs(180);
    while chat_anfragen(&f.server).len() < 2 {
        if let Some(st) = k.try_wait().expect("try_wait") {
            let mut t = String::new();
            if let Some(mut e) = k.stderr.take() {
                let _ = e.read_to_string(&mut t);
            }
            panic!("proxy-goose endete vor dem Abbruch ({st}): {t}");
        }
        assert!(Instant::now() < bis, "s1 im Modellaufruf");
        std::thread::sleep(Duration::from_millis(20));
    }
    k.kill().expect("kill");
    assert!(!k.wait().expect("wait").success());
    assert_eq!(f.ziehungen(Some("s1")), 1);
    assert_eq!(f.ziehungen(Some("s2")), 0, "nur ein Strang");
    let n = chat_anfragen(&f.server).len();

    f.je("s1", vec![text("Done.")]);
    f.je("s2", vec![relativ("src/d.c", D_C), text("Done.")]);
    let e = f.runde();
    let nach = &chat_anfragen(&f.server)[n..];
    let erste_von = |id: &str| {
        nach.iter()
            .map(|a| texte(a).join("\n"))
            .find(|t| t.contains(&marke(id)))
            .unwrap_or_else(|| panic!("Anfrage von {id}: {e}"))
    };
    let t1 = erste_von("s1");
    assert_eq!(t1.matches(HINWEIS_PRAEFIX).count(), 1, "{t1}");
    assert!(
        t1.contains("\n| previous turn: interrupted\n| file written by this step: include/c.h"),
        "aus der Kopie: {t1}"
    );
    let t2 = erste_von("s2");
    assert!(
        !t2.contains(HINWEIS_PRAEFIX),
        "neuer Strang ohne Block: {t2}"
    );
    assert!(
        strang_von(&e, "s2")["schritt"]["wiederaufnahme"].is_null(),
        "{e}"
    );
    assert_eq!(strang_von(&e, "s2")["schritt"]["sitzung_neu"], true, "{e}");
    f.x.kette_ok();
}

/// KI-12.8b (UW-8, Befund I-V12): Die Übernahme von `s1` bricht nach `beginn` ab (ein Ordner an
/// der Stelle der Hilfsdatei). `s2` hat bestanden, wird aber nicht übernommen, solange die
/// Übernahme von `s1` nicht beendet ist; der nächste Aufruf beginnt dann keinen Zug. Ist die
/// Sperre weg, beendet der nächste Aufruf die Übernahme von `s1` ohne Zug; `s2` wird aufgefrischt
/// und baut den gemeinsamen Stand, bevor er übernommen wird.
#[test]
fn ki_12_8b_unterbrochene_uebernahme_haelt_die_anderen() {
    let f = Fall::neu(
        plan_k(
            2,
            vec![
                schritt_json("s1", "Declare c", "include/c.h", &[]),
                schritt_json("s2", "Implement d", "src/d.c", &[]),
            ],
        ),
        2,
        8,
    );
    let sperre = f.proj().join("include").join(".c.h.proxy-neu");
    std::fs::create_dir_all(&sperre).expect("sperre");
    f.je("s1", vec![relativ("include/c.h", C_H), text("Done.")]);
    f.je("s2", vec![relativ("src/d.c", D_C), text("Done.")]);
    let (code, out, err) = f.rufen("10", &[]);
    assert_eq!(code, 1, "{err}\n{out}");
    let e = json_von(&out);
    assert_eq!(ids(&e, "runde"), ["s1", "s2"], "{e}");
    let s1 = strang_von(&e, "s1");
    assert!(
        s1["fehler"]
            .as_str()
            .is_some_and(|t| t.contains("takeover not done")),
        "{s1}"
    );
    let s2 = strang_von(&e, "s2");
    assert_eq!(s2["schritt"]["stop_gate"]["ergebnis"], "PASS", "{s2}");
    assert_eq!(s2["schritt"]["zustand"], "RUNNING", "{s2}");
    assert!(s2["fehler"].is_null(), "{s2}");
    assert!(
        s2["meldung"]
            .as_str()
            .is_some_and(|m| m.contains("the takeover of step s1 did not finish")),
        "{s2}"
    );
    assert_eq!(lies(f.proj(), "include/c.h"), None);
    assert_eq!(lies(f.proj(), "src/d.c"), None, "s2 nicht übernommen");

    // Die Sperre bleibt: kein Zug, kein Lauf, keine Ziehung
    let anfragen = chat_anfragen(&f.server).len();
    let laeufe = f.x.pruef_tasks().len();
    let (code, out, err) = f.rufen("10", &[]);
    assert_eq!(code, 1, "{err}\n{out}");
    let e = json_von(&out);
    assert_eq!(ids(&e, "runde"), ["s1"], "{e}");
    assert!(
        strang_von(&e, "s1")["fehler"]
            .as_str()
            .is_some_and(|t| t.contains("takeover not finished")),
        "{e}"
    );
    assert!(
        grund(&e, "s2").contains("the takeover of step s1 was interrupted"),
        "{e}"
    );
    assert_eq!(chat_anfragen(&f.server).len(), anfragen, "kein Zug");
    assert_eq!(f.x.pruef_tasks().len(), laeufe, "kein Lauf");
    assert_eq!(lies(f.proj(), "src/d.c"), None);

    // Sperre weg: s1 ohne Zug übernommen, s2 aufgefrischt
    std::fs::remove_dir(&sperre).expect("sperre weg");
    f.je("s2", vec![text("Done.")]);
    let e = f.runde();
    let s1 = strang_von(&e, "s1");
    assert!(
        s1["meldung"]
            .as_str()
            .is_some_and(|m| m.contains("the interrupted takeover of step s1 was finished")),
        "{s1}"
    );
    assert_eq!(s1["strang"]["ergebnis"], "uebernommen", "{s1}");
    let s2 = strang_von(&e, "s2");
    assert_eq!(s2["strang"]["ergebnis"], "aufgefrischt", "{s2}");
    assert_eq!(s2["schritt"]["zustand"], "RUNNING", "{s2}");
    assert_eq!(lies(f.proj(), "include/c.h").as_deref(), Some(C_H));
    assert_eq!(lies(f.proj(), "src/d.c"), None);

    // s2 baut den gemeinsamen Stand und wird übernommen
    let laeufe = f.x.pruef_tasks().len();
    f.je("s2", vec![text("Done.")]);
    let e = f.runde();
    assert_eq!(
        strang_von(&e, "s2")["schritt"]["zustand"],
        "COMPLETED",
        "{e}"
    );
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    assert_eq!(f.x.pruef_tasks().len(), laeufe + 1, "neuer Lauf");
    assert_eq!(lies(f.proj(), "src/d.c").as_deref(), Some(D_C));
    for s in ["s1", "s2"] {
        assert_eq!(f.ziehungen(Some(s)), 1, "{s}");
    }
    f.x.kette_ok();
}

// ---------------------------------------------------------------------------------------------
// KI-12.9: --straenge

/// KI-12.9: `--straenge 1` bei K = 2: ein Strang, der zweite Schritt wartet und wird nicht
/// gezogen. `--straenge 4` hebt K nicht: zwei Stränge, der dritte wartet. 0, 5 und Text werden
/// abgelehnt, ohne Änderung.
#[test]
fn ki_12_9_straenge_senkt_nie_hebt() {
    let f = Fall::neu(
        plan_k(
            2,
            vec![
                schritt_json("s1", "Declare c", "include/c.h", &[]),
                schritt_json("s2", "Implement d", "src/d.c", &[]),
                schritt_json("s3", "Implement c", "src/c.c", &[]),
            ],
        ),
        4,
        8,
    );
    let n = f.x.a.anzahl_ereignisse();
    for schlecht in ["0", "5", "zwei"] {
        let err = f.fehler(&["--straenge", schlecht]);
        assert!(err.contains("--straenge"), "{schlecht}: {err}");
    }
    assert_eq!(f.x.a.anzahl_ereignisse(), n, "nichts geändert");

    f.je("s1", vec![relativ("include/c.h", C_H)]);
    let e = f.runde_mit("1", &["--straenge", "1"]);
    assert_eq!(e["parallel"], json!({ "k": 2, "wirksam": 1 }), "{e}");
    assert_eq!(ids(&e, "runde"), ["s1"], "{e}");
    assert!(grund(&e, "s2").contains("at most 1"), "{e}");
    assert!(!f.x.existiert("wf.schritt-s2"));

    f.je("s1", vec![text("Thinking.")]);
    f.je("s2", vec![relativ("src/d.c", D_C)]);
    let e = f.runde_mit("1", &["--straenge", "4"]);
    assert_eq!(e["parallel"], json!({ "k": 2, "wirksam": 2 }), "{e}");
    assert_eq!(ids(&e, "runde"), ["s1", "s2"], "{e}");
    assert!(grund(&e, "s3").contains("at most 2"), "{e}");
    assert!(!f.x.existiert("wf.schritt-s3"));
    assert_eq!(f.ziehungen(Some("s1")), 1);
    assert_eq!(f.ziehungen(Some("s2")), 1);
    f.x.kette_ok();
}

// ---------------------------------------------------------------------------------------------
// KI-12.10: manipulierte Projektion

/// KI-12.10 (AK-16): K = 1: `s1` erledigt, `s2` läuft; in der Projektion steht `s1` wieder als
/// `RUNNING` (zwei aktive Schritte bei K = 1). K = 2: zwei laufende Stränge, `s1` steht in der
/// Projektion als `COMPLETED` (ein freier Platz für `s3`). Beide Male läuft nichts: kein Ereignis,
/// keine Anfrage an das Modell, keine Ziehung.
#[test]
fn ki_12_10_manipulierte_projektion() {
    // K = 1
    {
        let f = Fall::neu(
            plan_mit(vec![
                schritt_json("s1", "Declare c", "include/c.h", &[]),
                schritt_json("s2", "Implement d", "src/d.c", &[]),
            ]),
            1,
            8,
        );
        f.server.aendern(|sk| {
            sk.folge = vec![
                gemeinsam::ablaufhilfe::w(&f.x.a, "include/c.h", C_H),
                text("Done."),
                gemeinsam::ablaufhilfe::w(&f.x.a, "src/d.c", D_C),
            ]
            .into()
        });
        let (code, out, err) = f.rufen("10", &[]);
        assert_eq!(code, 0, "{err}\n{out}");
        let (code, out, err) = f.rufen("1", &[]);
        assert_eq!(code, 0, "{err}\n{out}");
        assert_eq!(f.x.zustand("wf.schritt-s2"), TaskState::Running);
        f.projektion_setzen("UPDATE tasks SET state = 'RUNNING' WHERE id = 'wf.schritt-s1'");
        let (n, c) = (f.x.a.anzahl_ereignisse(), chat_anfragen(&f.server).len());
        let err = f.fehler(&[]);
        assert!(err.contains(PROJEKTION_ABWEICHEND), "{err}");
        assert_eq!(f.x.a.anzahl_ereignisse(), n);
        assert_eq!(chat_anfragen(&f.server).len(), c);
    }
    // K = 2
    let f = Fall::neu(
        plan_k(
            2,
            vec![
                schritt_json("s1", "Declare c", "include/c.h", &[]),
                schritt_json("s2", "Implement d", "src/d.c", &[]),
                schritt_json("s3", "Implement c", "src/c.c", &[]),
            ],
        ),
        2,
        8,
    );
    f.je("s1", vec![relativ("include/c.h", C_H)]);
    f.je("s2", vec![relativ("src/d.c", D_C)]);
    let e = f.runde_mit("1", &[]);
    assert_eq!(ids(&e, "runde"), ["s1", "s2"], "{e}");
    f.projektion_setzen("UPDATE tasks SET state = 'COMPLETED' WHERE id = 'wf.schritt-s1'");
    let (n, c) = (f.x.a.anzahl_ereignisse(), chat_anfragen(&f.server).len());
    let err = f.fehler(&[]);
    assert!(err.contains(PROJEKTION_ABWEICHEND), "{err}");
    assert_eq!(f.x.a.anzahl_ereignisse(), n, "kein Ereignis");
    assert_eq!(chat_anfragen(&f.server).len(), c, "kein Zug");
    assert!(!f.x.existiert("wf.schritt-s3"));
    assert_eq!(
        f.x.quelle.starts.load(Ordering::SeqCst),
        1,
        "kein Broker ohne Zug"
    );
}

// ---------------------------------------------------------------------------------------------
// I-V13: Nachweis „parallele Stränge ohne Kollision“ (Skript-Server, kein Modell)

const X_A: &str = "int x(void){return 1;}\n";
const X_B: &str = "int x(void){return 2;}\n";

/// KI-13.1 (AK-13): Zwei unabhängige Stränge mit getrennten Dateien. Beide werden übernommen
/// (der zweite nach Auffrischen und Neubau); der Endstand des Hauptordners ist genau der Stand,
/// den der letzte bestandene Prüflauf gebaut hat. Kein Konflikt, nichts anderes geändert, Kopien
/// entfernt, Hash-Kette und Projektion gültig.
#[test]
fn ki_13_1_zwei_unabhaengige_straenge_ohne_kollision() {
    let f = Fall::neu(
        plan_k(
            2,
            vec![
                schritt_json("s1", "Declare c", "include/c.h", &[]),
                schritt_json("s2", "Implement d", "src/d.c", &[]),
            ],
        ),
        2,
        8,
    );
    let a_vorher = lies(f.proj(), "src/a.c").expect("a.c");
    f.je("s1", vec![relativ("include/c.h", C_H), text("Done.")]);
    f.je("s2", vec![relativ("src/d.c", D_C), text("Done.")]);
    let e = f.runde();
    assert_eq!(ids(&e, "runde"), ["s1", "s2"], "{e}");
    assert_eq!(strang_von(&e, "s1")["strang"]["ergebnis"], "uebernommen");
    assert_eq!(strang_von(&e, "s2")["strang"]["ergebnis"], "aufgefrischt");
    f.je("s2", vec![text("Done.")]);
    let e = f.runde();
    assert_eq!(strang_von(&e, "s2")["strang"]["ergebnis"], "uebernommen");
    assert_eq!(e["zustand"], "COMPLETED", "{e}");

    assert_eq!(lies(f.proj(), "include/c.h").as_deref(), Some(C_H));
    assert_eq!(lies(f.proj(), "src/d.c").as_deref(), Some(D_C));
    assert_eq!(
        lies(f.proj(), "src/a.c").as_deref(),
        Some(a_vorher.as_str())
    );
    let ende = f.x.a.ereignisse(strang::EREIGNIS_UEBERNAHME);
    let ende: Vec<&Value> = ende.iter().filter(|p| p["art"] == "ende").collect();
    assert_eq!(ende.len(), 2, "{ende:?}");
    assert_eq!(
        ende[1]["dateistand"],
        json!([{ "rezept": "lib", "dateistand": stand_von(f.proj()) }]),
        "Endstand gebaut"
    );
    assert!(f
        .x
        .a
        .ereignisse(strang::EREIGNIS_UEBERNAHME)
        .iter()
        .all(|p| p["art"] != "konflikt"));
    for s in ["s1", "s2"] {
        assert_eq!(f.ziehungen(Some(s)), 1, "{s}");
        assert!(!f.kopie(s).exists(), "Kopie von {s} entfernt");
    }
    f.x.kette_ok();
}

/// KI-13.2 (AK-7, AK-13): Zwei Stränge ändern dieselbe Datei verschieden. Der zuerst übernommene
/// Strang (`s1`, Planreihenfolge) gewinnt; `s2` endet in genau einem Konflikt, nichts von `s2`
/// wird geschrieben (kein verlorenes Update), Schritt und Workflow `BLOCKED`, die Kopie bleibt.
/// Der nächste Aufruf tut nichts.
#[test]
fn ki_13_2_ueberlappende_datei_genau_ein_konflikt() {
    let f = Fall::neu(
        plan_k(
            2,
            vec![
                schritt_json("s1", "Implement x", "src/x.c", &[]),
                schritt_json("s2", "Implement x differently", "src/x.c", &[]),
            ],
        ),
        2,
        8,
    );
    f.je("s1", vec![relativ("src/x.c", X_A), text("Done.")]);
    f.je("s2", vec![relativ("src/x.c", X_B), text("Done.")]);
    let (_, out, err) = f.rufen("10", &[]);
    let e = json_von(&out);
    assert_eq!(ids(&e, "runde"), ["s1", "s2"], "{err}\n{e}");
    assert_eq!(strang_von(&e, "s1")["strang"]["ergebnis"], "uebernommen");
    let s2 = strang_von(&e, "s2");
    assert_eq!(s2["strang"]["ergebnis"], "konflikt", "{s2}");
    assert_eq!(s2["strang"]["dateien"], json!(["src/x.c"]), "{s2}");
    assert_eq!(
        lies(f.proj(), "src/x.c").as_deref(),
        Some(X_A),
        "kein verlorenes Update"
    );
    assert_eq!(lies(&f.kopie("s2"), "src/x.c").as_deref(), Some(X_B));
    let konflikte = f.folgenummern(strang::EREIGNIS_UEBERNAHME, |p| p["art"] == "konflikt");
    assert_eq!(konflikte.len(), 1, "genau ein Konflikt");
    assert_eq!(f.x.zustand("wf.schritt-s1"), TaskState::Completed);
    assert_eq!(f.x.zustand("wf.schritt-s2"), TaskState::Blocked);
    assert_eq!(f.x.zustand("wf"), TaskState::Blocked);

    let (anfragen, ziehungen) = (chat_anfragen(&f.server).len(), f.ziehungen(None));
    let _ = f.rufen("10", &[]);
    assert_eq!(chat_anfragen(&f.server).len(), anfragen, "kein Zug");
    assert_eq!(f.ziehungen(None), ziehungen);
    assert_eq!(lies(f.proj(), "src/x.c").as_deref(), Some(X_A));
    assert_eq!(
        f.folgenummern(strang::EREIGNIS_UEBERNAHME, |p| p["art"] == "konflikt")
            .len(),
        1
    );
    f.x.kette_ok();
}

/// KI-13.3 (AK-8): `s3` hängt von `s1` und `s2` ab, die parallel laufen. `s3` wird erst nach
/// beiden Übernahmen gezogen (Ereignisfolge), seine Kopie enthält beider Dateien, und sein
/// bestandener Lauf baut genau den gemeinsamen Stand, der danach im Hauptordner steht.
#[test]
fn ki_13_3_abhaengiger_schritt_nach_beiden_uebernahmen() {
    let f = Fall::neu(
        plan_k(
            2,
            vec![
                schritt_json("s1", "Declare c", "include/c.h", &[]),
                schritt_json("s2", "Implement d", "src/d.c", &[]),
                schritt_json("s3", "Implement c", "src/c.c", &["s1", "s2"]),
            ],
        ),
        2,
        8,
    );
    f.je("s1", vec![relativ("include/c.h", C_H), text("Done.")]);
    f.je("s2", vec![relativ("src/d.c", D_C), text("Done.")]);
    let e = f.runde();
    assert_eq!(ids(&e, "runde"), ["s1", "s2"], "{e}");
    assert!(!f.x.existiert("wf.schritt-s3"));
    // s2 aufgefrischt: s3 ist noch nicht bereit, auch wenn ein Platz frei ist
    f.je("s2", vec![text("Done.")]);
    let e = f.runde();
    assert_eq!(ids(&e, "runde"), ["s2"], "{e}");
    assert_eq!(strang_von(&e, "s2")["strang"]["ergebnis"], "uebernommen");
    assert!(
        !f.x.existiert("wf.schritt-s3"),
        "Ziehungen nur zu Beginn einer Runde"
    );

    f.je("s3", vec![relativ("src/c.c", C_C), text("Done.")]);
    let e = f.runde();
    assert_eq!(ids(&e, "runde"), ["s3"], "{e}");
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    let ende = f.folgenummern(strang::EREIGNIS_UEBERNAHME, |p| p["art"] == "ende");
    let gezogen = f.folgenummern(proxy_tasks::PLAN_DRAWN, |p| p["schritt"] == "s3");
    assert_eq!((ende.len(), gezogen.len()), (3, 1), "{ende:?} {gezogen:?}");
    assert!(
        ende[0] < gezogen[0] && ende[1] < gezogen[0],
        "s3 erst nach beiden Übernahmen"
    );
    // Die Kopie von s3 hat beider Dateien: zwei mehr als die von s1
    let anlegen: Vec<Value> =
        f.x.a
            .ereignisse(strang::EREIGNIS_STRANG)
            .into_iter()
            .filter(|p| p["art"] == "anlegen")
            .collect();
    let dateien_von = |t: &str| {
        anlegen
            .iter()
            .find(|p| p["ordner"].as_str().is_some_and(|o| o.ends_with(t)))
            .and_then(|p| p["dateien"].as_u64())
            .unwrap_or_else(|| panic!("Kopie von {t}: {anlegen:?}"))
    };
    assert_eq!(
        dateien_von("wf.schritt-s3"),
        dateien_von("wf.schritt-s1") + 2,
        "{anlegen:?}"
    );
    let ende = f.x.a.ereignisse(strang::EREIGNIS_UEBERNAHME);
    let letzte = ende.iter().rfind(|p| p["art"] == "ende").expect("ende");
    assert_eq!(
        letzte["dateistand"],
        json!([{ "rezept": "lib", "dateistand": stand_von(f.proj()) }]),
        "gemeinsamer Stand gebaut"
    );
    for (rel, inhalt) in [("include/c.h", C_H), ("src/d.c", D_C), ("src/c.c", C_C)] {
        assert_eq!(lies(f.proj(), rel).as_deref(), Some(inhalt), "{rel}");
    }
    f.x.kette_ok();
}
