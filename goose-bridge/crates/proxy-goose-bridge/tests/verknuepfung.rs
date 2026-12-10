//! G-3: Verknüpfung Goose-Sitzung ↔ Task (Ereignisse plus dünne Tabelle im
//! Event Store, keine zweite Sitzungsdatenbank).

mod gemeinsam;

use gemeinsam::{anfrage, aufbau, bridge_oeffnen, erlaubt, pruefen, sitzung};
use proxy_goose_bridge::verknuepfung::{self, ABGEMELDET, ANGEMELDET};
use proxy_goose_bridge::VerknuepfungsFehler;
use proxy_policy::fs::FakeFs;
use proxy_tasks::Principal;
use serde_json::json;

fn goose_ereignisse(bridge: &proxy_goose_bridge::Bridge<FakeFs>) -> Vec<(String, String)> {
    bridge
        .mit_ablage(|a| {
            a.tm()
                .store()
                .events()
                .expect("events")
                .into_iter()
                .filter(|e| e.kind.starts_with("goose."))
                .map(|e| (e.kind, e.task_id.unwrap_or_default()))
                .collect()
        })
        .expect("ablage")
}

#[tokio::test]
async fn verknuepfung_ueberlebt_den_neustart() {
    let a = aufbau(FakeFs::default());
    let write = anfrage("w", "write", json!({"path": "a.c", "content": ""}));
    assert!(erlaubt(
        &pruefen(&a.bridge, "s1", std::slice::from_ref(&write)).await[0]
    ));
    assert_eq!(
        goose_ereignisse(&a.bridge),
        [(ANGEMELDET.to_owned(), "t1".to_owned())]
    );

    // Neustart: Bridge (und Sperre) frei, neu öffnen, Sitzung ist noch bekannt.
    let pfad = a.ordner.path().to_path_buf();
    drop(a.bridge);
    let neu = bridge_oeffnen(&pfad, FakeFs::default());
    assert!(erlaubt(
        &pruefen(&neu, "s1", std::slice::from_ref(&write)).await[0]
    ));
    let v = neu.verknuepfungen().expect("lesen");
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].session_id, "s1");
    assert_eq!(v[0].sitzung, sitzung("t1"));
    assert!(v[0].aktiv);

    // Abmelden wirkt sofort und nach einem weiteren Neustart.
    neu.sitzung_abmelden("s1").expect("abmelden");
    assert!(!erlaubt(
        &pruefen(&neu, "s1", std::slice::from_ref(&write)).await[0]
    ));
    drop(neu);
    let wieder = bridge_oeffnen(&pfad, FakeFs::default());
    assert!(!erlaubt(&pruefen(&wieder, "s1", &[write]).await[0]));
    assert!(!wieder.verknuepfungen().expect("lesen")[0].aktiv);
    assert_eq!(
        goose_ereignisse(&wieder),
        [
            (ANGEMELDET.to_owned(), "t1".to_owned()),
            (ABGEMELDET.to_owned(), "t1".to_owned())
        ]
    );
    // abgemeldete session_id wird nicht wieder vergeben
    assert!(matches!(
        wieder.sitzung_anmelden("s1", sitzung("t1")),
        Err(VerknuepfungsFehler::Abgemeldet(_))
    ));
    wieder
        .mit_ablage(|ab| {
            ab.tm().store().verify_chain().expect("Kette");
            assert!(verknuepfung::pruefen(ab.tm()).expect("pruefen"));
        })
        .expect("ablage");
}

#[test]
fn eine_sitzung_gehoert_genau_einem_task() {
    let a = aufbau(FakeFs::default());
    a.bridge
        .mit_ablage(|ab| {
            ab.tm()
                .create("t2", "goose", None, &[], &Principal::System)
                .expect("create");
        })
        .expect("ablage");
    // gleiche Anmeldung noch einmal: ohne Wirkung, kein zweites Ereignis
    a.bridge
        .sitzung_anmelden("s1", sitzung("t1"))
        .expect("idempotent");
    assert_eq!(goose_ereignisse(&a.bridge).len(), 1);
    assert!(matches!(
        a.bridge.sitzung_anmelden("s1", sitzung("t2")),
        Err(VerknuepfungsFehler::SchonVerknuepft { .. })
    ));
    // ein Task, mehrere Sitzungen (Stränge)
    a.bridge
        .sitzung_anmelden("s1-b", sitzung("t1"))
        .expect("zweiter Strang");
    a.bridge
        .sitzung_anmelden("s2", sitzung("t2"))
        .expect("anderer Task");
    let ids: Vec<String> = a
        .bridge
        .verknuepfungen()
        .expect("lesen")
        .into_iter()
        .map(|v| format!("{}={}", v.session_id, v.sitzung.task_id))
        .collect();
    assert_eq!(ids, ["s1=t1", "s1-b=t1", "s2=t2"]);
}

#[test]
fn ungueltige_anmeldungen_hinterlassen_nichts() {
    let a = aufbau(FakeFs::default());
    assert!(matches!(
        a.bridge.sitzung_anmelden("s9", sitzung("gibt-es-nicht")),
        Err(VerknuepfungsFehler::Task(_))
    ));
    for id in ["", "a b", "x/../y", &"x".repeat(129)] {
        assert!(
            matches!(
                a.bridge.sitzung_anmelden(id, sitzung("t1")),
                Err(VerknuepfungsFehler::Ungueltig(_))
            ),
            "{id:?}"
        );
    }
    assert!(matches!(
        a.bridge.sitzung_abmelden("nie-angemeldet"),
        Err(VerknuepfungsFehler::NichtAngemeldet(_))
    ));
    assert_eq!(a.bridge.verknuepfungen().expect("lesen").len(), 1);
    assert_eq!(goose_ereignisse(&a.bridge).len(), 1);
}

#[test]
fn tabelle_wird_gegen_die_ereignisse_geprueft() {
    let a = aufbau(FakeFs::default());
    a.bridge
        .mit_ablage(|ab| {
            assert!(verknuepfung::pruefen(ab.tm()).expect("pruefen"));
            // Tabelle an den Ereignissen vorbei ändern: wird erkannt.
            ab.tm()
                .store()
                .conn()
                .execute(
                    "UPDATE goose_sitzungen SET task_id = 'fremd' WHERE session_id = 's1'",
                    [],
                )
                .expect("update");
            assert!(!verknuepfung::pruefen(ab.tm()).expect("pruefen"));
        })
        .expect("ablage");
}
