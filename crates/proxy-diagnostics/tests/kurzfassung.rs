//! AP 4, Schritt 6 (Plan „Teil A“): was die Kurzfassung „Einsicht“ aus der Auswertung nimmt:
//! Gruppen der Laufzeit, Warten auf den Menschen, abgelehnte Aufrufe und der langsamste Schritt. Der
//! Event Store entsteht aus festen Angaben; jede erwartete Zahl ist von Hand nachgerechnet.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use proxy_diagnostics::auswertung::{auswerten, Auswertung, Quellen};
use proxy_diagnostics::befunde::Schwellen;
use proxy_diagnostics::bestand::{ablehnungsgrund, Bestand};
use proxy_diagnostics::lesen;
use proxy_diagnostics::zeiten::{Gruppe, Zeitart};
use proxy_diagnostics::{bericht, Status};
use proxy_store::{Clock, NewEvent, Store};
use serde_json::{json, Value};

const T0: i64 = 1_800_000_000_000;

#[derive(Clone)]
struct Uhr(Arc<AtomicI64>);

impl Clock for Uhr {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

struct Lager {
    ordner: tempfile::TempDir,
    store: Store,
    uhr: Uhr,
}

impl Lager {
    fn neu(projekt: &str) -> Lager {
        let ordner = tempfile::tempdir().expect("ordner");
        let uhr = Uhr(Arc::new(AtomicI64::new(T0)));
        let store = Store::open_with_clock(&ordner.path().join("events.db"), Box::new(uhr.clone()))
            .expect("store");
        let mut l = Lager { ordner, store, uhr };
        l.um(0, "task.created", json!({ "parent_id": null }));
        l.um(
            0,
            "goose.projekt",
            json!({ "ordner": projekt, "name": "p" }),
        );
        l
    }

    /// Ereignis `ms` Millisekunden nach dem Beginn.
    fn um(&mut self, ms: i64, art: &str, inhalt: Value) -> String {
        self.uhr.0.store(T0 + ms, Ordering::SeqCst);
        let e = self
            .store
            .append(NewEvent::new(Some("t"), art, inhalt))
            .expect("ereignis");
        format!("es-{}", e.seq)
    }

    fn zug(&mut self, von: i64, bis: i64) {
        self.um(
            von,
            "goose.zug",
            json!({ "phase": "beginn", "session_id": "s" }),
        );
        self.um(
            bis,
            "goose.zug",
            json!({ "phase": "ende", "session_id": "s", "ausgang": "gate_pass" }),
        );
    }

    /// Entscheidung zu einem Aufruf; ohne `grund` erlaubt.
    fn entscheidung(&mut self, aufruf: &str, pfad: Option<&str>, grund: Option<&str>) {
        let wirkung = if grund.is_some() { "deny" } else { "allow" };
        self.um(
            100,
            "policy.decision",
            json!({ "action": { "category": "write", "path": pfad },
                    "decision": { "effect": wirkung, "reason": grund.unwrap_or("Allow") },
                    "goose": { "session_id": "s", "werkzeug": "write",
                               "tool_request_id": aufruf } }),
        );
    }

    fn auswerten(&self, spur: &[lesen::Spurdatei]) -> Auswertung {
        let bestand = Bestand::lesen(&self.store).expect("bestand");
        let schwellen = Schwellen::vorgabe().expect("schwellen");
        let q = Quellen {
            bestand: &bestand,
            spur,
            server: None,
            ressourcen: &[],
            schwellen: &schwellen,
        };
        auswerten(&q, "t").expect("auswertung")
    }
}

const START: &str = "invariant: this file can start programs outside the sandbox, it is locked in \
                     every folder of the project";

/// Je Werkzeug, Ordner und Regel eine Zeile, die häufigste zuerst; Dateinamen kommen nicht vor.
#[test]
fn ablehnungen_nach_ordner_und_regel() {
    let mut l = Lager::neu("/arbeit/p");
    l.zug(50, 200);
    for (n, pfad, grund) in [
        ("a", "/arbeit/p/Makefile", START),
        ("b", "/arbeit/p/src/mein Netz/start.bat", START),
        ("c", "/arbeit/p/src/mein Netz/HEAD", START),
        (
            "d",
            "/arbeit/p2/x.c",
            "no rule allows this action (deny by default)",
        ),
        ("e", "/arbeit/p/.git/config", "Deny by rule(s) git-gesperrt"),
    ] {
        l.entscheidung(n, Some(pfad), Some(grund));
    }
    // Erst erlaubt, dann am Pfad abgelehnt: ein Aufruf. Erlaubte zählen nicht
    l.entscheidung("f", None, None);
    l.entscheidung(
        "f",
        Some("/arbeit/p/docs/x.md"),
        Some("path is not absolute"),
    );
    l.entscheidung("g", Some("/arbeit/p/src/gut.c"), None);
    l.um(
        150,
        "goose.werkzeug_nicht_angeboten",
        json!({ "werkzeug": "shell", "goose": { "session_id": "s", "tool_request_id": "h" } }),
    );
    let a = l.auswerten(&[]);
    let zeilen: Vec<(&str, Option<&str>, &str, usize)> = a
        .ablehnungen
        .iter()
        .map(|x| {
            (
                x.werkzeug.as_str(),
                x.ordner.as_deref(),
                x.regel.as_str(),
                x.belege.len(),
            )
        })
        .collect();
    assert_eq!(
        zeilen,
        [
            ("write", Some("src/mein Netz"), "Datei mit Startwirkung", 2),
            ("shell", None, "feste Sperre: Werkzeug nicht angeboten", 1),
            ("write", Some("."), "Datei mit Startwirkung", 1),
            ("write", Some(".git"), "Regel git-gesperrt", 1),
            (
                "write",
                Some("außerhalb des Projekts"),
                "keine Regel erlaubt es",
                1
            ),
            ("write", Some("docs"), "unzulässiger Pfad", 1),
        ]
    );
    // Was die Auswertung weitergibt, nennt keine der Dateien
    let ziel = l.ordner.path().join("bericht");
    let ordner = bericht::ablegen(&a, &ziel).expect("bericht");
    for d in ["trace.json", "ereignisse.csv", "bericht.html"] {
        let t = std::fs::read_to_string(ordner.join(d)).expect(d);
        for name in ["Makefile", "start.bat", "HEAD", "x.md", "gut.c"] {
            assert!(!t.contains(name), "{name} steht in {d}");
        }
    }
    // Ein vorhandener Bericht wird nie überschrieben
    assert!(bericht::ablegen(&a, &ziel).is_err());
}

/// Der Wortlaut eines Grundes kann Pfade enthalten; weitergegeben werden nur feste Worte.
#[test]
fn gruende_in_festen_worten() {
    for (grund, soll) in [
        ("invariant: path goes through a link or reparse point at /x/geheim", "feste Sperre: Link im Pfad"),
        ("invariant: /x/geheim is spelled differently on disk (upper/lower case or Unicode form)", "feste Sperre: andere Schreibweise"),
        ("invariant: etwas Neues", "feste Sperre: Richtlinie"),
        ("RequireApproval by rule(s) a, b", "Regel a, b"),
        ("geheim", "anderer Grund"),
        ("", "anderer Grund"),
    ] {
        assert_eq!(ablehnungsgrund(grund), soll);
    }
}

/// Während der Planung gesperrt oder nach ihrem Ende: Das sind zwei Gründe.
#[test]
fn gesperrt_in_der_planung_oder_danach() {
    for (grund, soll) in [
        (
            "invariant: phase PLAN is read-only (proxy_index, proxy_knowledge, tree, proxy_plan__submit_plan)",
            "feste Sperre: Planung ist nur lesend",
        ),
        (
            "invariant: phase PLAN has ended (work plan submitted or too many invalid plans), no tools",
            "feste Sperre: Planung ist beendet",
        ),
        (
            "invariant: proxy_plan__submit_plan only in phase PLAN",
            "feste Sperre: Planung ist beendet",
        ),
    ] {
        assert_eq!(ablehnungsgrund(grund), soll);
    }
}

/// Eine Rückfrage zählt als Warten, nicht als Laufzeit. Überschneidet sie eine offene Freigabe, zählt
/// die Zeit einmal; was in einen laufenden Zug fiele, gar nicht.
#[test]
fn rueckfragen_sind_wartezeit() {
    let mut l = Lager::neu("/arbeit/p");
    l.um(
        1_000,
        "approval.requested",
        json!({ "approval_id": 1, "subject": "arbeitsplan:0" }),
    );
    let frage = |ms: u64| json!({ "frage": "arbeitsplan", "antwort": "ja", "dauer_ms": ms });
    l.um(4_000, "goose.rueckfrage", frage(2_500));
    l.um(
        4_100,
        "approval.decided",
        json!({ "approval_id": 1, "granted": true, "by": { "type": "user" } }),
    );
    l.zug(5_000, 9_000);
    // gefragt um 8 s, noch im Zug, beantwortet um 12 s
    l.um(12_000, "goose.rueckfrage", frage(4_000));
    l.um(
        13_000,
        "task.transition",
        json!({ "from": "RUNNING", "to": "COMPLETED" }),
    );
    let a = l.auswerten(&[]);
    let z = &a.zeiten;
    assert_eq!(
        (z.gesamt_us, z.aktiv_us, z.pause_us),
        (13_000_000, 4_000_000, 9_000_000)
    );
    assert_eq!(z.freigabe_us, 3_100_000, "1 s bis 4,1 s");
    assert_eq!(z.antwort_us, 3_100_000 + 3_000_000, "dazu 9 s bis 12 s");
    // Ohne Spur ist die Laufzeit nicht getrennt messbar; die Gruppen ergeben sie trotzdem ganz
    let g = z.gruppen();
    assert_eq!(g[&Gruppe::NichtGetrennt], 4_000_000);
    assert_eq!(g.values().sum::<u64>(), z.aktiv_us);
    let v = a
        .vorgaenge
        .iter()
        .find(|v| v.schritt == "rueckfrage")
        .expect("rueckfrage");
    assert_eq!(
        (v.status, v.text("frage")),
        (Status::Ok, Some("arbeitsplan"))
    );
}

/// Jede Zeitart gehört zu genau einer Zeile der Kurzfassung.
#[test]
fn gruppen_sind_vollstaendig() {
    let namen: std::collections::BTreeSet<&str> =
        Zeitart::ALLE.iter().map(|a| a.gruppe().name()).collect();
    assert_eq!(namen.len(), 5);
}

/// Der langsamste Schritt zählt ohne das Warten auf den Modellserver; ohne einen Schritt gibt es
/// keinen.
#[test]
fn langsamster_schritt() {
    let mut l = Lager::neu("/arbeit/p");
    assert_eq!(l.auswerten(&[]).langsamster, None);
    let aufruf = |dauer: u64, warten: u64| {
        json!({ "ergebnis": "ok", "dauer_ms": dauer, "wartezeit_ms": warten, "stufe": "S2",
                "eingabe_tokens": 1, "ausgabe_tokens": 1, "profil": "p", "server": "k" })
    };
    l.um(
        1_000,
        "goose.zug",
        json!({ "phase": "beginn", "session_id": "s" }),
    );
    l.um(3_000, "goose.modell_aufruf", aufruf(2_000, 0));
    // nach 5 s fertig, aber 4 s davon wartete er auf einen freien Platz
    l.um(8_500, "goose.modell_aufruf", aufruf(1_000, 4_000));
    let dritter = l.um(11_500, "goose.modell_aufruf", aufruf(2_500, 0));
    l.um(
        12_000,
        "goose.zug",
        json!({ "phase": "ende", "session_id": "s", "ausgang": "gate_pass" }),
    );
    let s = l.auswerten(&[]).langsamster.expect("Schritt");
    assert_eq!(
        (s.beleg, s.art, s.nummer, s.dauer_us, s.task.as_deref()),
        (dritter, Zeitart::Modell, Some(3), 2_500_000, Some("t"))
    );
}

/// Der ausführliche Bericht entsteht auch, wenn eine Datei der Spur nicht lesbar ist; `ordner`
/// (Befehl `diagnose auswerten`) bleibt streng.
#[test]
fn unlesbare_spur() {
    let o = tempfile::tempdir().expect("ordner");
    std::fs::write(o.path().join("spur-1.jsonl"), "kein JSON\n").expect("datei");
    std::fs::write(o.path().join("andere.txt"), "x").expect("datei");
    let (dateien, unlesbar) = lesen::ordner_teilweise(o.path()).expect("ordner");
    assert_eq!((dateien.len(), unlesbar.len()), (0, 1));
    assert!(lesen::ordner(o.path()).is_err());
    assert!(lesen::ordner_teilweise(&o.path().join("fehlt")).is_err());
}
