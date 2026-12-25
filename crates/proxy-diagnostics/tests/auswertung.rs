//! AP 4.L, L-2: Auswertung eines Laufs mit bekannten Zeiten. Der Event Store und die Spur entstehen
//! hier aus festen Angaben; jede erwartete Zahl ist von Hand nachgerechnet.
//!
//! - Laufzeit und Wartezeit getrennt, keine negativen Laufzeiten, fehlende Werte bleiben leer.
//! - Fehler beim richtigen Modul, Wiederholungen und Engpässe mit Gegenprobe unter der Schwelle.
//! - Fehlende Ereignisse werden erkannt, parallele Zweige bleiben getrennt.
//! - Keine Texte aus Auftrag, Code oder Meldungen im technischen Bericht (AK-4).

use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use proxy_diagnostics::auswertung::{auswerten, Ausgang, Auswertung, Quellen, Serverdaten};
use proxy_diagnostics::befunde::{Befundart, Schwellen, Schwere};
use proxy_diagnostics::bestand::Bestand;
use proxy_diagnostics::eintrag::{sha256_hex, trace_id};
use proxy_diagnostics::lesen::{self, Spurdatei};
use proxy_diagnostics::ressourcen::{self, Reihe};
use proxy_diagnostics::zeiten::Zeitart;
use proxy_diagnostics::{bericht, Status};
use proxy_store::{Clock, NewEvent, Store};
use serde_json::{json, Value};

/// Beginn aller Läufe, UTC in Millisekunden.
const T0: i64 = 1_800_000_000_000;

/// Wörter, die nur in Texten vorkommen: Auftrag, Begründung, Meldung, Ausgabe.
const GEHEIM: [&str; 4] = [
    "Quantenkaffee",
    "Nebelbegruendung",
    "Fehlertextwort",
    "<script>alert(1)</script>",
];

#[derive(Clone)]
struct Uhr(Arc<AtomicI64>);

impl Clock for Uhr {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// Event Store mit gestellter Uhr.
struct Lager {
    _ordner: tempfile::TempDir,
    store: Store,
    uhr: Uhr,
}

impl Lager {
    fn neu() -> Lager {
        let ordner = tempfile::tempdir().expect("ordner");
        let uhr = Uhr(Arc::new(AtomicI64::new(T0)));
        let store = Store::open_with_clock(&ordner.path().join("events.db"), Box::new(uhr.clone()))
            .expect("store");
        Lager {
            _ordner: ordner,
            store,
            uhr,
        }
    }

    /// Ereignis `ms` Millisekunden nach `T0`; gibt seine Kennung im Bericht zurück.
    fn um(&mut self, ms: i64, task: &str, art: &str, inhalt: Value) -> String {
        self.uhr.0.store(T0 + ms, Ordering::SeqCst);
        let e = self
            .store
            .append(NewEvent::new(Some(task), art, inhalt))
            .expect("ereignis");
        format!("es-{}", e.seq)
    }

    fn zustand(&mut self, ms: i64, task: &str, von: &str, nach: &str) {
        let grund = json!({ "from": von, "to": nach, "input": { "reason": GEHEIM[1] } });
        self.um(ms, task, "task.transition", grund);
    }

    /// Aufgabe `t` mit Auftrag und einer Freigabe, die 1 s wartete.
    fn aufgabe(&mut self) {
        self.um(0, "t", "task.created", json!({ "parent_id": null }));
        let text = format!("Bitte {} und {}", GEHEIM[0], GEHEIM[3]);
        self.um(
            10,
            "t",
            "goose.auftrag",
            json!({ "text": text, "sha256": sha256_hex(text.as_bytes()),
                    "zeichen": text.chars().count() }),
        );
        let subjekt = "arbeitsplan:0123";
        self.um(
            20,
            "t",
            "approval.requested",
            json!({ "approval_id": 1, "subject": subjekt }),
        );
        self.um(
            1020,
            "t",
            "approval.decided",
            json!({ "approval_id": 1, "granted": true, "by": { "type": "user" } }),
        );
        self.zustand(1030, "t", "CREATED", "RUNNING");
    }

    fn zug(&mut self, ms: i64, task: &str, sitzung: &str, ausgang: Option<&str>) -> String {
        let inhalt = match ausgang {
            None => json!({ "phase": "beginn", "session_id": sitzung, "zugart": "ausfuehrung",
                            "stufe": "S2", "nachricht": { "sha256": "aa", "zeichen": 20 } }),
            Some(a) => json!({ "phase": "ende", "session_id": sitzung, "ausgang": a }),
        };
        self.um(ms, task, "goose.zug", inhalt)
    }

    /// Modellaufruf, der bei `ende` fertig war.
    fn modell(&mut self, ende: i64, dauer: u64, warten: u64, tokens: (u64, u64)) -> String {
        self.um(
            ende,
            "t",
            "goose.modell_aufruf",
            json!({ "ergebnis": "ok", "dauer_ms": dauer, "wartezeit_ms": warten,
                    "eingabe_tokens": tokens.0, "ausgabe_tokens": tokens.1,
                    "stufe": "S2", "profil": "tief", "server": "k1" }),
        )
    }

    fn entscheidung(&mut self, ms: i64, werkzeug: &str, aufruf: &str, wirkung: &str) -> String {
        self.um(
            ms,
            "t",
            "policy.decision",
            json!({ "decision": { "effect": wirkung },
                    "goose": { "session_id": "s1", "werkzeug": werkzeug,
                               "tool_request_id": aufruf } }),
        )
    }

    /// Prüfkette `t.pruef-1` von `ms` bis `ms + 1010` mit einem Bauauftrag (Start 40 ms, Ende
    /// nach 1000 ms).
    fn kette(&mut self, ms: i64, start: i64, exit: i64) {
        let t = "t.pruef-1";
        self.um(ms - 5, t, "task.created", json!({ "parent_id": "t" }));
        self.um(
            ms,
            t,
            "sandbox.kette_begonnen",
            json!({ "kette_id": "k1", "quellen": ["a.c"] }),
        );
        self.auftrag(ms, t, Some("uebersetzen"), start, 1000, exit, json!({}));
        self.um(
            ms + 1010,
            t,
            "sandbox.kette_beendet",
            json!({ "kette_id": "k1", "erfolg": exit == 0 }),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn auftrag(
        &mut self,
        ms: i64,
        task: &str,
        rolle: Option<&str>,
        start: i64,
        dauer: i64,
        exit: i64,
        dazu: Value,
    ) {
        let job = format!("job-{ms}");
        self.um(
            ms,
            task,
            "sandbox.angefordert",
            json!({ "job_id": job, "kette_id": rolle.map(|_| "k1"), "rolle": rolle,
                    "programm": "cc1" }),
        );
        self.um(
            ms + start,
            task,
            "sandbox.gestartet",
            json!({ "job_id": job }),
        );
        let mut p = json!({ "job_id": job, "abbruch": "keiner", "ende": "normal",
                            "exit_code": exit, "wall_ms": dauer - start, "user_ms": 5,
                            "kernel_ms": 2, "prozesse_gesamt": 1, "ausgabe_sha256": "bb",
                            "ausgabe_erzeugt": 7 });
        if let (Some(p), Some(d)) = (p.as_object_mut(), dazu.as_object()) {
            p.extend(d.clone());
        }
        self.um(ms + dauer, task, "sandbox.beendet", p);
    }

    /// Ein verifizierter Lauf: Zug von 2000 bis 13000 ms, zwei Modellaufrufe, eine Prüfkette.
    fn gut() -> Lager {
        let mut l = Lager::neu();
        l.aufgabe();
        l.zug(2000, "t", "s1", None);
        l.modell(6000, 3900, 0, (100, 50));
        l.entscheidung(6010, "edit", "a1", "allow");
        l.modell(10_100, 4000, 0, (150, 60));
        l.entscheidung(10_110, "proxy_verify__build", "a2", "allow");
        l.kette(10_130, 40, 0);
        l.um(
            12_500,
            "t",
            "goose.stop_gate",
            json!({ "ergebnis": "PASS", "nachweise": ["x"], "goose": { "session_id": "s1" } }),
        );
        l.zug(13_000, "t", "s1", Some("gate_pass"));
        l.zustand(13_010, "t", "RUNNING", "COMPLETED");
        l
    }

    fn trace(&self) -> String {
        trace_id(&self.store.events().expect("events")[0].hash, "t")
    }

    fn auswertung(&self) -> Auswertung {
        self.mit(&[], None, &[], &Schwellen::vorgabe().expect("schwellen"))
    }

    fn mit(
        &self,
        spur: &[Spurdatei],
        serverlog: Option<&str>,
        reihen: &[Reihe],
        schwellen: &Schwellen,
    ) -> Auswertung {
        let bestand = Bestand::lesen(&self.store).expect("bestand");
        let server = serverlog.map(|t| Serverdaten::neu(&bestand, t).expect("serverlog"));
        let q = Quellen {
            bestand: &bestand,
            spur,
            server: server.as_ref(),
            ressourcen: reihen,
            schwellen,
        };
        let a = auswerten(&q, "t").expect("auswertung");
        let z = &a.zeiten;
        assert_eq!(
            z.arten.values().map(|t| t.wanduhr_us).sum::<u64>(),
            z.aktiv_us
        );
        assert_eq!(z.aktiv_us + z.pause_us, z.gesamt_us);
        for v in &a.vorgaenge {
            assert!(v.ende_us.is_none_or(|e| e >= v.beginn_us), "{v:?}");
        }
        a
    }

    fn bericht(
        &self,
        ziel: &Path,
        inhalte: bool,
        reihen: &[Reihe],
    ) -> Result<std::path::PathBuf, String> {
        let bestand = Bestand::lesen(&self.store)?;
        let q = Quellen {
            bestand: &bestand,
            spur: &[],
            server: None,
            ressourcen: reihen,
            schwellen: &Schwellen::vorgabe()?,
        };
        bericht::erstellen(&q, "t", ziel, None, inhalte).map(|(o, _)| o)
    }
}

/// Zeilen einer Spurdatei; Zeiten in Millisekunden nach `T0`.
struct Zeilen {
    trace: String,
    prozess: &'static str,
    zeilen: Vec<Value>,
}

impl Zeilen {
    fn neu(l: &Lager, prozess: &'static str) -> Zeilen {
        Zeilen {
            trace: l.trace(),
            prozess,
            zeilen: Vec::new(),
        }
    }

    /// Abschnitt oder Punkt von `von` bis `bis`: (Nummer, Eltern, Zweig), Modul und Schritt.
    fn dazu(
        &mut self,
        nr: [u64; 3],
        name: [&str; 2],
        zeit: (u64, Option<u64>),
        felder: Value,
    ) -> &mut Self {
        let null = |n: u64| (n > 0).then_some(n);
        let mut eine = |art: &str, t: u64, dauer: Option<u64>, status: &str, felder: &Value| {
            let mut z = json!({ "v": 1, "trace": self.trace, "prozess": self.prozess,
                "nr": nr[0], "zeile": 0, "art": art, "t_us": t * 1000,
                "modul": name[0], "funktion": "f", "schritt": name[1], "task": "t",
                "status": status });
            if let Some(z) = z.as_object_mut() {
                for (k, w) in [("eltern", null(nr[1])), ("zweig", null(nr[2]))] {
                    if let Some(w) = w {
                        z.insert(k.into(), w.into());
                    }
                }
                if let Some(d) = dauer {
                    z.insert("dauer_us".into(), (d * 1000).into());
                }
                z.extend(felder.as_object().cloned().unwrap_or_default());
            }
            self.zeilen.push(z);
        };
        eine("beginn", zeit.0, None, "begonnen", &json!({}));
        if let Some(bis) = zeit.1 {
            let status = felder["status"].as_str().unwrap_or("ok").to_owned();
            eine("ende", bis, Some(bis - zeit.0), &status, &felder);
        }
        self
    }

    fn text(&self, schluss: Option<u64>) -> String {
        let mut z = self.zeilen.clone();
        z.sort_by_key(|z| z["t_us"].as_u64());
        // Der Prozess beginnt mit seinem ersten Eintrag
        let anfang = z.first().and_then(|z| z["t_us"].as_u64()).unwrap_or(0);
        for (i, z) in z.iter_mut().enumerate() {
            z["zeile"] = (i as u64 + 1).into();
            z["t_us"] = (z["t_us"].as_u64().unwrap_or(0) - anfang).into();
        }
        let n = z.len() as u64;
        let kopf = json!({ "v": 1, "art": "kopf", "trace": self.trace, "task": "t",
            "prozess": self.prozess, "pid": 7, "programm": "proxy-goose", "version": "0",
            "befehl": "schritt", "os": "test", "utc_us": T0 * 1000 + anfang as i64,
            "inhalte": false });
        z.insert(0, kopf);
        if let Some(t) = schluss {
            z.push(json!({ "v": 1, "art": "schluss", "trace": self.trace,
                "prozess": self.prozess, "status": "ok", "zeile": n + 1,
                "t_us": t * 1000 - anfang,
                "utc_us": (T0 + t as i64) * 1000, "bytes": 1, "verworfen": 0,
                "schreibfehler": 0, "eigen_us": 1 }));
        }
        z.iter().map(|z| format!("{z}\n")).collect()
    }

    fn datei(&self, schluss: Option<u64>) -> Spurdatei {
        lesen::text(&format!("spur-{}.jsonl", self.prozess), &self.text(schluss)).expect("spur")
    }
}

/// Spur zum Lauf [`Lager::gut`]: Befehl 1900 bis 13100 ms.
fn gute_spur(l: &Lager) -> Zeilen {
    let modell = |ein: u64, aus: u64, erstes: u64| {
        json!({ "werte": { "eingabe_tokens": ein, "ausgabe_tokens": aus, "slot_us": 0,
                           "erstes_zeichen_us": erstes, "zweck": "arbeit" } })
    };
    let aufruf = |id: &str, w: &str| json!({ "aufruf": id, "werte": { "werkzeug": w } });
    let mut z = Zeilen::neu(l, "p1");
    z.dazu(
        [1, 0, 0],
        ["cli", "befehl"],
        (1900, Some(13_100)),
        json!({}),
    )
    .dazu(
        [2, 1, 2],
        ["zug", "zug"],
        (2000, Some(13_000)),
        json!({ "sitzung": "s1" }),
    )
    .dazu(
        [3, 2, 2],
        ["goose", "goose.lauf"],
        (2050, Some(12_990)),
        json!({}),
    )
    .dazu(
        [4, 3, 2],
        ["modell", "modell.aufruf"],
        (2100, Some(6000)),
        modell(100, 50, 300_000),
    )
    .dazu(
        [5, 3, 2],
        ["inspector", "richtlinie.entscheidung"],
        (6005, Some(6012)),
        aufruf("a1", "edit"),
    )
    .dazu(
        [6, 3, 2],
        ["goose", "werkzeug.aufruf"],
        (6020, Some(6060)),
        aufruf("a1", "edit"),
    )
    .dazu(
        [7, 3, 2],
        ["modell", "modell.aufruf"],
        (6100, Some(10_100)),
        modell(150, 60, 200_000),
    )
    .dazu(
        [8, 3, 2],
        ["inspector", "richtlinie.entscheidung"],
        (10_102, Some(10_112)),
        aufruf("a2", "proxy_verify__build"),
    )
    .dazu(
        [9, 3, 2],
        ["goose", "werkzeug.aufruf"],
        (10_120, Some(11_160)),
        aufruf("a2", "proxy_verify__build"),
    );
    z
}

fn art(a: &Auswertung, art: Befundart) -> Vec<&str> {
    a.befunde
        .iter()
        .filter(|b| b.art == art)
        .map(|b| b.tatsache.as_str())
        .collect()
}

#[test]
fn zeiten_eines_laufs_ohne_spur() {
    let a = Lager::gut().auswertung();
    let z = &a.zeiten;
    let ms = |us: u64| us / 1000;
    // Erstes Ereignis 0, letztes 13010; aktiv ist der Zug
    assert_eq!(ms(z.gesamt_us), 13_010);
    assert_eq!(ms(z.aktiv_us), 11_000);
    assert_eq!(ms(z.pause_us), 2010);
    assert_eq!(
        ms(z.freigabe_us),
        1000,
        "Warten auf den Menschen, keine Laufzeit"
    );
    assert_eq!(ms(z.arten[&Zeitart::Modell].wanduhr_us), 7900);
    assert_eq!(ms(z.arten[&Zeitart::BuildTest].wanduhr_us), 1010);
    assert_eq!(ms(z.arten[&Zeitart::NichtGetrennt].wanduhr_us), 2090);
    assert_eq!(a.modellaufrufe.gesamt, 2);
    assert_eq!(a.modellaufrufe.modellzeit_us, 7_900_000);
    assert_eq!(
        (
            a.modellaufrufe.eingabe_tokens,
            a.modellaufrufe.ausgabe_tokens
        ),
        (250, 110)
    );
    assert_eq!((a.pruefungen.ketten, a.pruefungen.ketten_ok), (1, 1));
    assert_eq!(a.ergebnis.ausgang, Ausgang::Verifiziert);
    assert!(a.befunde.is_empty(), "{:?}", a.befunde);
    // Was es ohne Spur nicht gibt, steht als nicht verfügbar da
    assert!(a
        .nicht_verfuegbar
        .iter()
        .any(|f| f.grund.contains("--spur")));
    assert_eq!(a.modellaufrufe.prefill_us, None);
    assert_eq!(a.modellaufrufe.cache_tokens, None);
    // Der Auftrag des Brokers hängt an der Kette, die Kette am Zug
    let von = |s: &str| {
        a.vorgaenge
            .iter()
            .find(|v| v.schritt == s)
            .expect("schritt")
    };
    let (zug, kette, auftrag) = (von("zug"), von("build.kette"), von("broker.auftrag"));
    assert_eq!(auftrag.eltern.as_ref(), Some(&kette.id));
    assert_eq!(kette.eltern.as_ref(), Some(&zug.id));
    assert_eq!(auftrag.zahl("start_us"), Some(40_000));
    assert_eq!(auftrag.zahl("laufzeit_us"), Some(960_000));
}

#[test]
fn warten_ist_keine_laufzeit() {
    let mut l = Lager::neu();
    l.aufgabe();
    l.zug(2000, "t", "s1", None);
    // 3 s warten, danach 2 s Antwort
    l.modell(7000, 2000, 3000, (100, 50));
    l.zug(7100, "t", "s1", Some("ohne_gate"));
    let a = l.auswertung();
    assert_eq!(a.modellaufrufe.warteschlange_us, 3_000_000);
    assert_eq!(a.modellaufrufe.modellzeit_us, 2_000_000);
    assert_eq!(
        a.zeiten.arten[&Zeitart::Warteschlange].wanduhr_us,
        3_000_000
    );
    assert_eq!(a.zeiten.arten[&Zeitart::Modell].wanduhr_us, 2_000_000);
    let m = a
        .module
        .iter()
        .find(|m| m.funktion.contains("stream"))
        .expect("modell");
    assert_eq!((m.dauer_us, m.warten_us), (5_000_000, 3_000_000));
    let f = a
        .module
        .iter()
        .find(|m| m.funktion == "decide")
        .expect("freigabe");
    assert_eq!((f.eigen_us, f.warten_us), (0, 1_000_000));
    assert_eq!(
        art(&a, Befundart::LangeWartezeit),
        ["1 Modellaufruf wartete auf einen freien Platz, zusammen 3 s"]
    );
}

/// Zurückgestellte Uhr: keine negative und keine erfundene Dauer.
#[test]
fn keine_negativen_laufzeiten() {
    let mut l = Lager::neu();
    l.aufgabe();
    l.zug(5000, "t", "s1", None);
    let kette = l.um(
        6000,
        "t",
        "sandbox.kette_begonnen",
        json!({ "kette_id": "k", "quellen": [] }),
    );
    l.um(
        4000,
        "t",
        "sandbox.kette_beendet",
        json!({ "kette_id": "k", "erfolg": true }),
    );
    l.zug(3000, "t", "s1", Some("gate_pass"));
    let a = l.auswertung();
    let v = a.vorgaenge.iter().find(|v| v.id == kette).expect("kette");
    assert_eq!((v.dauer_us, v.dauer), (None, None));
    assert_eq!(v.nv, ["dauer_us"]);
    let grund = a.nicht_verfuegbar.iter().find(|f| f.wert == "dauer_us");
    assert!(grund.is_some_and(|f| f.grund.contains("zurückgestellt")));
}

/// Fehlende Angaben bleiben leer, auch wenn sie sich schätzen ließen.
#[test]
fn fehlende_werte_werden_nicht_erfunden() {
    let mut l = Lager::neu();
    l.aufgabe();
    l.zug(2000, "t", "s1", None);
    let ohne = l.um(
        6000,
        "t",
        "goose.modell_aufruf",
        json!({ "ergebnis": "abgebrochen", "dauer_ms": null, "eingabe_tokens": null }),
    );
    let a = l.auswertung();
    let v = a.vorgaenge.iter().find(|v| v.id == ohne).expect("aufruf");
    assert_eq!((v.dauer_us, v.menge("eingabe_tokens")), (None, None));
    for f in ["dauer_us", "eingabe_tokens", "ausgabe_tokens", "slot_us"] {
        assert!(v.nv.iter().any(|n| n == f), "{f}: {:?}", v.nv);
    }
    assert_eq!(
        (a.modellaufrufe.ohne_tokens, a.modellaufrufe.modellzeit_us),
        (1, 0)
    );
    let zug = a
        .vorgaenge
        .iter()
        .find(|v| v.schritt == "zug")
        .expect("zug");
    assert_eq!((zug.ende_us, zug.status), (None, Status::Unterbrochen));
    // Der Zug zählt nur so weit, wie er belegt ist
    assert_eq!(a.zeiten.aktiv_us, 4_000_000);
    assert_eq!(a.zeiten.ohne_ende, 1);
    assert_eq!(a.ergebnis.ausgang, Ausgang::Offen);
}

#[test]
fn spur_und_event_store_ergeben_einen_lauf() {
    let l = Lager::gut();
    let spur = [gute_spur(&l).datei(Some(13_100))];
    let vorgabe = Schwellen::vorgabe().expect("schwellen");
    let a = l.mit(&spur, None, &[], &vorgabe);
    assert!(a.luecken.is_empty(), "{:?}", a.luecken);
    assert!(a.befunde.is_empty(), "{:?}", a.befunde);
    // Jeder Modellaufruf, Zug und jede Entscheidung einmal, belegt im Event Store
    for (schritt, n) in [
        ("modell.aufruf", 2),
        ("zug", 1),
        ("richtlinie.entscheidung", 2),
    ] {
        let v: Vec<_> = a
            .vorgaenge
            .iter()
            .filter(|v| v.schritt == schritt)
            .collect();
        assert_eq!(v.len(), n, "{schritt}");
        assert!(v.iter().all(|v| v.beleg.is_some()), "{v:?}");
    }
    let ms = |x: Zeitart| a.zeiten.arten[&x].wanduhr_us / 1000;
    assert_eq!(a.zeiten.aktiv_us, 11_200_000);
    assert_eq!(ms(Zeitart::Modell), 7900);
    assert_eq!(ms(Zeitart::BuildTest), 1010);
    // Werkzeuge: 40 ms und 1040 ms, davon 1010 ms Prüfkette
    assert_eq!(ms(Zeitart::Werkzeug), 40 + 1040 - 1010);
    assert_eq!(ms(Zeitart::OhneZuordnung), 200, "Befehl ohne Schritt darin");
    assert_eq!(ms(Zeitart::NichtGetrennt), 0);
    // Der Prüflauf hängt am Zug, auch wenn sein Task ein anderer ist
    assert_eq!(a.trace, l.trace());
    assert!(a
        .vorgaenge
        .iter()
        .all(|v| v.schritt != "build.kette" || v.eltern.is_some()));
}

#[test]
fn fehlende_ereignisse_werden_erkannt() {
    let l = Lager::gut();
    let vorgabe = Schwellen::vorgabe().expect("schwellen");
    let ganz = gute_spur(&l).text(Some(13_100));
    let arten = |text: &str| -> Vec<&'static str> {
        let d = lesen::text("spur-p1.jsonl", text).expect("spur");
        let a = l.mit(&[d], None, &[], &vorgabe);
        a.luecken.iter().map(|l| l.art).collect()
    };
    assert!(arten(&ganz).is_empty(), "Gegenprobe");
    // Beginn und Ende des zweiten Modellaufrufs fehlen
    let ohne = |nr: u64, art: &str| -> String {
        ganz.lines()
            .filter(|z| {
                let z: Value = serde_json::from_str(z).expect("json");
                !(z["nr"] == nr && (art.is_empty() || z["art"] == art))
            })
            .map(|z| format!("{z}\n"))
            .collect()
    };
    assert_eq!(arten(&ohne(7, "")), ["zeilen_fehlen", "nicht_in_der_spur"]);
    assert_eq!(arten(&ohne(6, "beginn")), ["zeilen_fehlen", "beginn_fehlt"]);
    assert_eq!(arten(&ohne(6, "ende")), ["zeilen_fehlen", "ende_fehlt"]);
    // Prozess ohne geordnetes Ende, letzte Zeile halb geschrieben
    let bis = ganz.trim_end().rfind('\n').expect("zeilen");
    assert_eq!(arten(&ganz[..bis + 1]), ["schluss_fehlt"]);
    let halb = &ganz[..bis - 20];
    assert!(arten(halb).contains(&"schluss_fehlt") && arten(halb).contains(&"zeilen_unlesbar"));
    // In der Spur, aber nicht im Event Store
    let mut z = gute_spur(&l);
    z.dazu(
        [20, 3, 2],
        ["modell", "modell.aufruf"],
        (12_000, Some(12_400)),
        json!({ "werte": { "eingabe_tokens": 1, "ausgabe_tokens": 1 } }),
    );
    let a = l.mit(&[z.datei(Some(13_100))], None, &[], &vorgabe);
    assert_eq!(a.luecken[0].art, "nicht_im_event_store");
    assert_eq!(a.luecken[0].belege, ["p1-20"]);
    // Eine Spur einer anderen Aufgabe zählt nicht
    let mut fremd = gute_spur(&l);
    fremd.trace = "0".repeat(32);
    for z in &mut fremd.zeilen {
        z["trace"] = "0".repeat(32).into();
    }
    let a = l.mit(&[fremd.datei(Some(13_100))], None, &[], &vorgabe);
    assert!(a.prozesse.is_empty());
}

/// Zwei gleichzeitige Züge: getrennte Zweige, Summe größer als die Wanduhr.
#[test]
fn parallele_zweige() {
    let mut l = Lager::neu();
    l.aufgabe();
    for (t, s) in [("t.schritt-a", "sa"), ("t.schritt-b", "sb")] {
        l.um(1900, t, "task.created", json!({ "parent_id": "t" }));
        l.zug(2000, t, s, None);
    }
    for t in ["t.schritt-a", "t.schritt-b"] {
        l.um(
            5000,
            t,
            "goose.modell_aufruf",
            json!({ "ergebnis": "ok", "dauer_ms": 2500, "wartezeit_ms": 0 }),
        );
    }
    l.zug(6000, "t.schritt-a", "sa", Some("gate_pass"));
    l.zug(6000, "t.schritt-b", "sb", Some("gate_fail"));
    let a = l.auswertung();
    let m = a.zeiten.arten[&Zeitart::Modell];
    assert_eq!((m.summe_us, m.wanduhr_us), (5_000_000, 2_500_000));
    assert_eq!(a.zeiten.aktiv_us, 4_000_000);
    for (task, zug) in [("t.schritt-a", "sa"), ("t.schritt-b", "sb")] {
        let z = a
            .vorgaenge
            .iter()
            .find(|v| v.schritt == "zug" && v.sitzung.as_deref() == Some(zug))
            .expect("zug");
        let v = a
            .vorgaenge
            .iter()
            .find(|v| v.schritt == "modell.aufruf" && v.task.as_deref() == Some(task))
            .expect("aufruf");
        assert_eq!(v.eltern.as_ref(), Some(&z.id));
        assert_eq!(v.zweig, z.zweig);
    }
}

/// Jede Art von Befund, ausgelöst durch genau eine Änderung am verifizierten Lauf ohne Befunde.
#[test]
fn befunde_aus_dem_event_store() {
    type Aenderung = fn(&mut Lager);
    let faelle: [(&str, Aenderung, Befundart, &str, &str); 12] = [
        (
            "Netzwerk",
            |l| {
                l.um(
                    11_500,
                    "t",
                    "goose.modell_aufruf",
                    json!({ "ergebnis": "fehler", "dauer_ms": 10, "wartezeit_ms": 0,
                            "fehler": format!("Network error: {}", GEHEIM[2]) }),
                );
            },
            Befundart::Netzwerkproblem,
            "modell",
            "1 Modellaufruf endete mit einem Fehler (Art: network)",
        ),
        (
            "Modellfehler",
            |l| {
                l.um(
                    11_500,
                    "t",
                    "goose.modell_aufruf",
                    json!({ "ergebnis": "fehler", "dauer_ms": 10, "wartezeit_ms": 0,
                            "fehler": "Context length exceeded: 9" }),
                );
            },
            Befundart::Modellfehler,
            "modell",
            "context_length",
        ),
        (
            "kein Platz",
            |l| {
                l.um(
                    11_500,
                    "t",
                    "goose.modell_aufruf",
                    json!({ "ergebnis": "kein_slot", "dauer_ms": 0, "wartezeit_ms": 0,
                            "fehler": "x" }),
                );
            },
            Befundart::LangeWartezeit,
            "modell",
            "kein_slot",
        ),
        (
            "Ablehnung",
            |l| {
                l.entscheidung(11_500, "shell", "a9", "deny");
            },
            Befundart::Ablehnung,
            "proxy-policy",
            "1 Aufruf von „shell“ abgelehnt",
        ),
        (
            "Freigabe nötig",
            |l| {
                l.entscheidung(11_500, "write", "a9", "require_approval");
            },
            Befundart::Ablehnung,
            "proxy-policy",
            "„write“",
        ),
        (
            "Compiler",
            |l| {
                l.auftrag(
                    11_500,
                    "t.pruef-1",
                    Some("uebersetzen"),
                    5,
                    50,
                    1,
                    json!({}),
                );
            },
            Befundart::BuildTestfehler,
            "proxy-sandbox",
            "1 Bauschritt „uebersetzen“ fehlgeschlagen",
        ),
        (
            "Tests",
            |l| l.auftrag(11_500, "t.pruef-1", None, 5, 50, 1, json!({})),
            Befundart::BuildTestfehler,
            "proxy-sandbox",
            "1 Testlauf endete mit fehlgeschlagenen Tests",
        ),
        (
            "Zeitgrenze",
            |l| {
                l.auftrag(
                    11_500,
                    "t.pruef-1",
                    None,
                    5,
                    50,
                    1,
                    json!({ "ende": "wandzeit" }),
                );
            },
            Befundart::Frist,
            "proxy-sandbox",
            "Frist überschritten",
        ),
        (
            "Speichergrenze",
            |l| {
                l.auftrag(
                    11_500,
                    "t.pruef-1",
                    None,
                    5,
                    50,
                    1,
                    json!({ "speicher_grenze": true }),
                );
            },
            Befundart::Ressourcenengpass,
            "proxy-sandbox",
            "1 Auftrag erreichte eine Grenze der Sandbox",
        ),
        (
            "Abbruch",
            |l| {
                l.auftrag(
                    11_500,
                    "t.pruef-1",
                    None,
                    5,
                    50,
                    1,
                    json!({ "abbruch": "angefordert" }),
                );
            },
            Befundart::Abbruch,
            "proxy-sandbox",
            "abgebrochen",
        ),
        (
            "Stop-Gate",
            |l| {
                l.um(
                    11_500,
                    "t",
                    "goose.stop_gate",
                    json!({ "ergebnis": "NOT_VERIFIED",
                            "grund": "all 10 check runs of this step are used" }),
                );
            },
            Befundart::NichtVerifiziert,
            "stopgate",
            "alle freigegebenen Prüfläufe sind verbraucht",
        ),
        (
            "gekürzter Kontext",
            |l| {
                l.um(
                    11_500,
                    "t",
                    "goose.kontext",
                    json!({ "session_id": "s1", "anlass": "verdichtung", "sha256": "cc",
                            "zeichen": 9, "schichten": [{ "art": "dateien", "sha256": "dd",
                            "zeichen": 5, "gekuerzt": true }] }),
                );
            },
            Befundart::UnvollstaendigerKontext,
            "kontext",
            "1-mal wurde eine Kontextschicht gekürzt",
        ),
    ];
    for (name, aenderung, erwartet, modul, text) in faelle {
        let mut l = Lager::gut();
        aenderung(&mut l);
        let a = l.auswertung();
        let b: Vec<_> = a.befunde.iter().filter(|b| b.art == erwartet).collect();
        assert_eq!(b.len(), 1, "{name}: {:?}", a.befunde);
        assert_eq!(b[0].modul, modul, "{name}");
        assert!(b[0].tatsache.contains(text), "{name}: {}", b[0].tatsache);
        assert!(!b[0].belege.is_empty(), "{name}: ohne Beleg");
        for b in &b[0].belege {
            assert!(a.vorgaenge.iter().any(|v| v.id == *b), "{name}: {b}");
        }
    }
}

/// Schwellen: genau darunter kein Befund, darüber einer.
#[test]
fn schwellen_mit_gegenprobe() {
    let lauf = |dauer: u64, luecke: i64, start: i64| {
        let mut l = Lager::neu();
        l.aufgabe();
        l.zug(1100, "t", "s1", None);
        l.modell(1200 + dauer as i64, dauer, 0, (100, 50));
        let b = 1200 + dauer as i64 + luecke;
        l.modell(b + 100, 100, 0, (120, 5));
        l.kette(b + 200, start, 0);
        l.zug(b + 1300, "t", "s1", Some("gate_pass"));
        l.auswertung()
    };
    assert!(lauf(25_000, 400, 104).befunde.is_empty(), "Gegenprobe");
    let a = lauf(25_001, 400, 104);
    assert_eq!(
        art(&a, Befundart::LangsamerSchritt),
        ["1 Modellaufruf über 25 s, längste Dauer 25 s"]
    );
    let b = &a.befunde[0];
    assert_eq!(
        (b.schwelle, b.schwere, b.moegliche_ursachen.is_empty()),
        (Some("modellaufruf_lang"), Schwere::Hinweis, false),
        "Ursachen stehen getrennt von der Tatsache"
    );
    let a = lauf(5000, 401, 104);
    assert_eq!(
        art(&a, Befundart::LangeWartezeit).len(),
        1,
        "{:?}",
        a.befunde
    );
    let a = lauf(5000, 400, 105);
    assert!(art(&a, Befundart::LangsamerSchritt)[0].contains("Broker-Auftrags"));

    // Eigene Schwellen ersetzen nur, was sie nennen
    let eigene =
        Schwellen::mit("[modellaufruf_lang]\nwert = 3.0\neinheit = \"s\"\ngrundlage = \"Test\"\n")
            .expect("schwellen");
    let l = Lager::gut();
    let a = l.mit(&[], None, &[], &eigene);
    assert!(art(&a, Befundart::LangsamerSchritt)[0].starts_with("2 Modellaufrufe über 3 s"));
    assert!(Schwellen::mit("[gibt_es_nicht]\nwert=1.0\neinheit=\"s\"\ngrundlage=\"x\"").is_err());
}

/// Wiederholte Werkzeugaufrufe und eine veränderte Übergabe sind nur mit Spur erkennbar.
#[test]
fn befunde_aus_der_spur() {
    let l = Lager::gut();
    let vorgabe = Schwellen::vorgabe().expect("schwellen");
    let mit_aufrufen = |hashes: &[&str]| {
        let mut z = gute_spur(&l);
        for (i, h) in hashes.iter().enumerate() {
            let t = 11_200 + 50 * i as u64;
            z.dazu(
                [30 + i as u64, 3, 2],
                ["modell", "modell.aufruf"],
                (t, Some(t + 20)),
                json!({ "aus": [{ "art": "werkzeugaufruf", "sha256": h, "zeichen": 5 }] }),
            );
        }
        l.mit(&[z.datei(Some(13_100))], None, &[], &vorgabe)
    };
    let a = mit_aufrufen(&["x", "x", "y", "x", "x"]);
    assert!(
        art(&a, Befundart::Wiederholung).is_empty(),
        "{:?}",
        a.befunde
    );
    let a = mit_aufrufen(&["x", "x", "x", "y"]);
    assert_eq!(
        art(&a, Befundart::Wiederholung),
        ["Das Modell verlangte denselben Werkzeugaufruf 3-mal direkt hintereinander"]
    );
    let a = mit_aufrufen(&["x", "y", "x", "y", "x", "z", "x", "y", "x"]);
    assert_eq!(
        art(&a, Befundart::Wiederholung),
        ["Derselbe Werkzeugaufruf kam im ganzen Lauf 5-mal vor"]
    );

    let mit_uebergabe = |sha: &str| {
        let mut z = gute_spur(&l);
        let nachricht = |s: &str| json!([{ "art": "zugnachricht", "sha256": s, "zeichen": 20 }]);
        z.dazu(
            [40, 2, 2],
            ["goose", "uebergabe.goose"],
            (2040, Some(2041)),
            json!({ "aus": nachricht(sha) }),
        );
        for x in &mut z.zeilen {
            if x["schritt"] == "zug" && x["art"] == "beginn" {
                x["ein"] = nachricht("aa");
            }
        }
        l.mit(&[z.datei(Some(13_100))], None, &[], &vorgabe)
    };
    assert!(art(&mit_uebergabe("aa"), Befundart::Uebergabefehler).is_empty());
    assert_eq!(
        art(&mit_uebergabe("ab"), Befundart::Uebergabefehler).len(),
        1
    );

    // Fehler im innersten Modul, nicht bei allen darüber
    let mut z = gute_spur(&l);
    for x in &mut z.zeilen {
        if x["art"] == "ende" && (x["nr"] == 1 || x["nr"] == 2) {
            x["status"] = "fehler".into();
        }
    }
    z.dazu(
        [50, 2, 2],
        ["gedaechtnis", "kontext.gedaechtnis"],
        (2010, Some(2020)),
        json!({ "status": "fehler" }),
    );
    let a = l.mit(&[z.datei(Some(13_100))], None, &[], &vorgabe);
    let b: Vec<_> = a
        .befunde
        .iter()
        .filter(|b| b.art == Befundart::Modulfehler)
        .map(|b| b.modul.as_str())
        .collect();
    assert_eq!(b, ["gedaechtnis"]);
}

/// Neustart: zwei Prozesse, zwei Züge derselben Aufgabe; Ereignisse gehören zum laufenden Zug.
#[test]
fn neustart_nach_hartem_ende() {
    let mut l = Lager::neu();
    l.aufgabe();
    let erster = l.zug(2000, "t", "s1", None);
    l.modell(4000, 1000, 0, (10, 5));
    // Kein Ende des ersten Zuges; 10 Minuten später geht es weiter
    let zweiter = l.zug(604_000, "t", "s2", None);
    let aufruf = l.modell(606_000, 1000, 0, (12, 6));
    l.zug(607_000, "t", "s2", Some("gate_pass"));
    let a = l.auswertung();
    let v = a.vorgaenge.iter().find(|v| v.id == aufruf).expect("aufruf");
    assert_eq!(v.eltern.as_ref(), Some(&zweiter));
    let z = a.vorgaenge.iter().find(|v| v.id == erster).expect("zug");
    assert_eq!(z.status, Status::Unterbrochen);
    assert_eq!(a.zeiten.aktiv_us, 2_000_000 + 3_000_000, "ohne die Pause");
    assert_eq!(art(&a, Befundart::LangeWartezeit).len(), 0);
    assert!(a
        .ergebnis
        .gruende
        .iter()
        .any(|g| g.belege == [zweiter.clone()]));
}

/// AK-4: Texte stehen nur in der getrennten Datei, dort maskiert.
#[test]
fn inhalte_nur_auf_wunsch_und_getrennt() {
    let mut l = Lager::gut();
    l.um(
        12_000,
        "t",
        "goose.modell_aufruf",
        json!({ "ergebnis": "fehler", "dauer_ms": 1, "fehler": GEHEIM[2],
                "server": "Text mit Leerzeichen" }),
    );
    let ziel = tempfile::tempdir().expect("ziel");
    let ordner = l
        .bericht(&ziel.path().join("ohne"), false, &[])
        .expect("bericht");
    let dateien = |o: &Path| -> Vec<(String, String)> {
        let mut d: Vec<_> = std::fs::read_dir(o)
            .expect("ordner")
            .map(|e| {
                let e = e.expect("eintrag");
                let text = std::fs::read_to_string(e.path()).expect("text");
                (e.file_name().to_string_lossy().into_owned(), text)
            })
            .collect();
        d.sort();
        d
    };
    let technisch = dateien(&ordner);
    let namen: Vec<&str> = technisch.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(namen, ["bericht.html", "ereignisse.csv", "trace.json"]);
    for (name, text) in &technisch {
        for w in GEHEIM.iter().chain(&["Text mit Leerzeichen"]) {
            assert!(!text.contains(w), "{w} in {name}");
        }
    }
    let ordner = l
        .bericht(&ziel.path().join("mit"), true, &[])
        .expect("bericht");
    let alle = dateien(&ordner);
    assert_eq!(alle.len(), 4);
    for (name, text) in &alle {
        if name == "inhalte.html" {
            for w in &GEHEIM[..3] {
                assert!(text.contains(w), "{w}");
            }
            assert!(!text.contains(GEHEIM[3]), "nicht maskiert");
            assert!(text.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        } else {
            assert!(!GEHEIM.iter().any(|w| text.contains(w)), "{name}");
        }
    }
}

/// Ein abgeschlossener Lauf lässt sich später wieder auswerten; vorhandene Berichte bleiben.
#[test]
fn nachtraeglich_gleich_und_nie_ueberschrieben() {
    let l = Lager::gut();
    let ziel = tempfile::tempdir().expect("ziel");
    let eins = l
        .bericht(&ziel.path().join("a"), false, &[])
        .expect("bericht");
    let zwei = l
        .bericht(&ziel.path().join("b"), false, &[])
        .expect("bericht");
    for datei in ["trace.json", "ereignisse.csv", "bericht.html"] {
        let text = |o: &Path| std::fs::read(o.join(datei)).expect("datei");
        assert_eq!(text(&eins), text(&zwei), "{datei}");
    }
    let vorher = std::fs::read(eins.join("trace.json")).expect("datei");
    assert!(l.bericht(&ziel.path().join("a"), false, &[]).is_err());
    assert_eq!(
        std::fs::read(eins.join("trace.json")).expect("datei"),
        vorher
    );
    // trace.json trägt alles, was der Bericht zeigt, auch die Bedeutung der Felder
    let j: Value = serde_json::from_slice(&vorher).expect("json");
    for f in [
        "trace",
        "task",
        "ergebnis",
        "zeiten",
        "befunde",
        "module",
        "uebergaben",
        "nicht_verfuegbar",
        "schwellen",
        "felder",
        "vorgaenge",
    ] {
        assert!(!j[f].is_null(), "{f}");
    }
    // CSV: eine Zeile je Ereignis, überall gleich viele Spalten
    let csv = std::fs::read_to_string(eins.join("ereignisse.csv")).expect("csv");
    let zeilen: Vec<&str> = csv.lines().collect();
    assert_eq!(
        zeilen.len(),
        j["vorgaenge"].as_array().map_or(0, Vec::len) + 1
    );
    let spalten = zeilen[0].matches("\";\"").count();
    assert!(zeilen.iter().all(|z| z.matches("\";\"").count() == spalten));
}

/// Messreihe zweier Grafikkarten: getrennt, zeitlich zugeordnet, fehlende Werte bleiben leer.
#[test]
fn ressourcen_im_bericht() {
    let l = Lager::gut();
    let mut text = json!({ "art": "kopf", "v": 1, "programm": "proxy-ressourcen", "version": "1",
        "os": "windows", "utc_us": T0 * 1000, "intervall_ms": 500, "kerne": 2,
        "ram_bytes": 32_000_000_000_u64,
        "gpus": [{ "nr": 0, "name": "Karte A", "vram_bytes": 16_000_000_000_u64 },
                 { "nr": 1, "name": "Karte B", "vram_bytes": 16_000_000_000_u64 }],
        "nv": [{ "wert": "gpu1.leistung_w", "grund": "von der Karte nicht gemeldet" }] })
    .to_string();
    for i in 0..28_u64 {
        let t = i * 500;
        // Karte A arbeitet nur während des ersten Modellaufrufs (2100 bis 6000)
        let a = if (2100..=6000).contains(&t) {
            90.0
        } else {
            0.0
        };
        text.push('\n');
        text.push_str(
            &json!({ "art": "messung", "t_us": t * 1000, "cpu": 25.0, "kerne": [20.0, 30.0],
                     "ram_belegt_bytes": 8_000_000_000_u64, "ram_frei_bytes": 24_000_000_000_u64,
                     "gpu": [{ "nr": 0, "last": a, "vram_bytes": 9, "temperatur_c": 60.0,
                               "leistung_w": 200.0 },
                             { "nr": 1, "last": 70.0, "vram_bytes": 8, "temperatur_c": 55.0,
                               "leistung_w": null }],
                     "prozesse": [{ "pid": 7, "name": "proxy-goose", "ram_bytes": 104_857_600,
                                    "cpu": 12.5 }] })
            .to_string(),
        );
    }
    let r = ressourcen::text("ressourcen.jsonl", &text).expect("reihe");
    let a = l.mit(
        &[],
        None,
        std::slice::from_ref(&r),
        &Schwellen::vorgabe().expect("schwellen"),
    );
    let aufrufe: Vec<_> = a
        .vorgaenge
        .iter()
        .filter(|v| v.schritt == "modell.aufruf")
        .map(|v| &a.auslastung[&v.id])
        .collect();
    let last = |i: usize, g: usize| aufrufe[i].gpu[g].last.map(|s| s.mittel);
    assert_eq!((last(0, 0), last(0, 1)), (Some(90.0), Some(70.0)));
    assert_eq!((last(1, 0), last(1, 1)), (Some(0.0), Some(70.0)));
    assert!(aufrufe[0].gpu[1].leistung_w.is_none());
    assert!(a
        .nicht_verfuegbar
        .iter()
        .any(|f| f.wert.starts_with("gpu1.leistung_w") && f.grund.contains("nicht gemeldet")));
    // Nur Messungen während des Laufs
    assert_eq!(a.ressourcen[0].verlauf.len(), 27);
    let csv = bericht::ressourcen_csv(&a).expect("csv");
    let kopf = csv.lines().next().expect("kopf");
    for s in [
        "gpu1_prozent",
        "gpu2_prozent",
        "gpu2_leistung_w",
        "kern1_prozent",
        "prozess_proxy-goose_ram_bytes",
    ] {
        assert!(kopf.contains(s), "{s}");
    }
    assert!(
        csv.lines()
            .nth(1)
            .is_some_and(|z| z.ends_with("\"55\";\"\";\"104857600\";\"12.5\"")),
        "leer statt 0"
    );
    let ziel = tempfile::tempdir().expect("ordner");
    let ordner = l.bericht(ziel.path(), false, &[r]).expect("bericht");
    let html = std::fs::read_to_string(ordner.join("bericht.html")).expect("html");
    for s in [
        "GPU 2: Karte B (nicht verfügbar)",
        "<tr><td class=\"k\">proxy-goose<td class=\"z\">100<td class=\"z\">100<td class=\"z\">12,5",
        "<tr><td>1<td class=\"z\">30<td class=\"z\">30</tr>",
    ] {
        assert!(html.contains(s), "{s}");
    }
}

/// Serverlog: Zeiten für Eingabe und Antwort bei den passenden Aufrufen, sonst nicht verfügbar.
#[test]
fn serverlog_ergaenzt_die_aufrufe() {
    let log = "\
slot launch_slot_: id  0 | task 0 | processing task, is_child = 0
slot update_slots: id  0 | task 0 | new prompt, n_ctx_slot = 32768, task.n_tokens = 100
slot print_timing: id  0 | task 0 |
prompt eval time =    1000.00 ms /   100 tokens
       eval time =    2500.00 ms /    50 tokens
      total time =    3500.00 ms /   150 tokens
slot      release: id  0 | task 0 | stop processing: n_tokens = 149, truncated = 0
";
    let l = Lager::gut();
    let a = l.mit(
        &[],
        Some(log),
        &[],
        &Schwellen::vorgabe().expect("schwellen"),
    );
    let m = &a.modellaufrufe;
    assert_eq!(
        (m.mit_serverzeiten, m.prefill_us, m.generierung_us),
        (1, Some(1_000_000), Some(2_500_000))
    );
    let v: Vec<_> = a
        .vorgaenge
        .iter()
        .filter(|v| v.schritt == "modell.aufruf")
        .collect();
    assert_eq!(v[0].menge("rest_us"), Some(400_000));
    assert!(v[1].nv.contains(&"prefill_us".to_owned()));
    // 50 Tokens in 2,5 s sind 20 je Sekunde
    assert_eq!(
        art(&a, Befundart::LangsamerSchritt),
        ["1 Antwort entstand langsamer als 85 Tokens/s, die langsamste mit 20"]
    );
}
