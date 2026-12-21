//! AP 4.G, G-V3: Modellserver aus der Profildatei gegen einen Skript-Server (kein Modell).
//! RM-2 (Identität), RM-5 (Antwort des Entscheiders), RM-8 (Schlüssel), RM-9 (Slots),
//! RM-10 (Grenzen von `/props`).

mod gemeinsam;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gemeinsam::skriptserver::{props_json, Chat, Props, Skript, Skriptserver};
use gemeinsam::{aufbau, Aufbau};
use oi_kit_providers::base::Provider;
use oi_kit_providers::conversation::message::Message;
use proxy_goose_bridge::modell::{
    routing_festhalten, server_pruefen, stufe_erfragen, Modellzugang, Umgebung, CHAT_PFAD,
    EREIGNIS_AUFRUF, EREIGNIS_ROUTING, PROVIDER_NAME,
};
use proxy_models::{Antwort, Herkunft, Profile, Stufe, Wahl};
use proxy_policy::fs::FakeFs;
use serde_json::Value;

const MODELL: &str = "/opt/k1/modelle/test.gguf";
const SCHLUESSEL: &str = "geheim-7f3a9c";
const KURZ: Duration = Duration::from_millis(400);

/// Profil `tief` mit einem Server auf `port`: alle Stufen, `slots` Slots, 8192 Kontext je Slot.
fn profile(port: u16, alias: &str, slots: u32, mit_schluessel: bool) -> Profile {
    let schluessel = if mit_schluessel {
        "api_key_env = \"TEST_MODELL_SCHLUESSEL\"\n"
    } else {
        ""
    };
    let text = format!(
        "format = 1\n[[gpu]]\nnr = 0\nspeicher_mib = 16000\n\
         [[profil]]\nname = \"tief\"\n[[profil.server]]\nname = \"k1\"\n\
         stufen = [\"S1\", \"S2\", \"S3\"]\nengine = \"llama.cpp\"\n\
         url = \"http://127.0.0.1:{port}\"\nmodell_alias = \"{alias}\"\n\
         modell_datei = \"{MODELL}\"\nmodell_sha256 = \"{}\"\nkontext = 8192\nslots = {slots}\n\
         vram_mib = [9000]\n{schluessel}\
         [routing]\nstandard_stufe = \"S2\"\nstufen = {{ S1 = \"tief\", S2 = \"tief\", S3 = \"tief\" }}\n\
         rollen = {{ coder = \"S2\" }}\n",
        "ab".repeat(32)
    );
    Profile::aus_toml(&text).expect("Testprofil")
}

fn umgebung(wert: Option<&str>) -> Umgebung {
    let tabelle: HashMap<String, String> = wert
        .map(|w| ("TEST_MODELL_SCHLUESSEL".to_owned(), w.to_owned()))
        .into_iter()
        .collect();
    Arc::new(move |name: &str| tabelle.get(name).cloned())
}

fn skript(alias: &str, slots: u64) -> Skript {
    Skript {
        props: Props::Antwort(200, props_json(alias, MODELL, 8192, slots)),
        chat: Chat::default(),
        folge: Default::default(),
        schluessel: None,
        je: Vec::new(),
    }
}

fn ereignisse(a: &Aufbau, art: &str) -> Vec<Value> {
    a.bridge
        .mit_ablage(|ab| {
            ab.tm()
                .store()
                .events()
                .expect("events")
                .into_iter()
                .filter(|e| e.kind == art)
                .map(|e| {
                    assert_eq!(e.task_id.as_deref(), Some("t1"));
                    e.payload_value().expect("payload")
                })
                .collect()
        })
        .expect("ablage")
}

fn alle_ereignisse_als_text(a: &Aufbau) -> String {
    a.bridge
        .mit_ablage(|ab| {
            ab.tm()
                .store()
                .events()
                .expect("events")
                .into_iter()
                .map(|e| format!("{} {}\n", e.kind, e.payload))
                .collect()
        })
        .expect("ablage")
}

/// Zugang mit kurzen Fristen: wird ein Slot nie frei, scheitert der Test statt zu hängen.
fn zugang(p: &Profile, u: Umgebung) -> Modellzugang {
    Modellzugang::neu(p.clone(), u).mit_fristen(Duration::from_secs(20), Duration::from_secs(30))
}

fn wahl(p: &Profile) -> Wahl {
    p.waehlen("coder", Antwort::Keine).expect("wahl")
}

async fn fragen(p: &dyn Provider, alias: &str) -> Result<String, String> {
    let mc = oi_kit_providers::model::ModelConfig::new(alias);
    p.complete(&mc, "system", &[Message::user().with_text("hallo")], &[])
        .await
        .map(|(m, _)| m.as_concat_text())
        .map_err(|e| e.to_string())
}

/// RM-2: Der Server muss dem Profil entsprechen; jede Abweichung steht in der Meldung.
#[tokio::test]
async fn rm2_identitaet_ueber_props() {
    let srv = Skriptserver::starten(skript("k1", 1)).await;
    let p = profile(srv.port, "k1", 1, false);
    let s = &p.profil("tief").expect("tief").server[0];
    let a = server_pruefen(s, &umgebung(None), KURZ)
        .await
        .expect("gleich");
    assert_eq!(
        (a.modell_alias.as_str(), a.modell_pfad.as_str()),
        ("k1", MODELL)
    );
    assert_eq!((a.kontext_je_slot, a.slots), (8192, 1));
    let z = zugang(&p, umgebung(None));
    assert_eq!(z.profil_pruefen("tief").await.expect("profil").len(), 1);
    assert!(z
        .profil_pruefen("gibtsnicht")
        .await
        .is_err_and(|e| e.contains("unknown profile \"gibtsnicht\"")));

    srv.aendern(|s| {
        s.props = Props::Antwort(200, props_json("k2", "/anderes/modell.gguf", 4096, 2));
    });
    let e = server_pruefen(s, &umgebung(None), KURZ)
        .await
        .expect_err("abweichend");
    let ort = format!("model server http://127.0.0.1:{} (llama.cpp)", srv.port);
    for teil in [
        ort.as_str(),
        "does not match profile server \"k1\"",
        "k2",
        "/anderes/modell.gguf",
        "4096",
        "2 slots instead of 1",
    ] {
        assert!(e.contains(teil), "{teil} fehlt in: {e}");
    }
    // nur GET /props, ohne Schlüssel
    let empf = srv.empfangen();
    assert!(empf
        .iter()
        .all(|a| a.methode == "GET" && a.pfad == "/props"));
    assert!(empf.iter().all(|a| a.kopfwert("authorization").is_none()));
}

/// RM-10: Grenzen für Größe und Zeit, Fehler des Servers und fehlende Felder.
#[tokio::test]
async fn rm10_props_mit_grenzen() {
    let srv = Skriptserver::starten(skript("k1", 1)).await;
    let p = profile(srv.port, "k1", 1, false);
    let s = &p.profil("tief").expect("tief").server[0];
    let ohne = umgebung(None);
    let fall = |props: Props| {
        srv.aendern(|s| s.props = props);
        server_pruefen(s, &ohne, KURZ)
    };
    let e = fall(Props::Endlos).await.expect_err("zu gross");
    assert!(e.contains("/props larger than 1048576 bytes"), "{e}");
    let e = fall(Props::Stumm).await.expect_err("haengt");
    assert!(e.ends_with("/props not complete within 400ms"), "{e}");
    // jede Pause kurz, aber zusammen zu lang
    let e = fall(Props::Tropfen).await.expect_err("tropft");
    assert!(e.ends_with("/props not complete within 400ms"), "{e}");
    let e = fall(Props::Spaet(Duration::from_secs(30)))
        .await
        .expect_err("spaet");
    assert!(e.ends_with("no answer from /props within 400ms"), "{e}");
    let e = fall(Props::Antwort(200, "<html>".into()))
        .await
        .expect_err("kein JSON");
    assert!(e.contains("/props is not JSON"), "{e}");
    let e = fall(Props::Antwort(200, r#"{"model_alias":"k1"}"#.into()))
        .await
        .expect_err("Felder fehlen");
    assert!(e.contains("/props lacks model_alias, model_path"), "{e}");
    let e = fall(Props::Antwort(500, "{}".into()))
        .await
        .expect_err("500");
    assert!(e.contains("/props answered with status 500"), "{e}");

    // kein Server am Port
    let frei = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = frei.local_addr().expect("adresse").port();
    drop(frei);
    let p = profile(port, "k1", 1, false);
    let e = server_pruefen(
        &p.profil("tief").expect("tief").server[0],
        &umgebung(None),
        KURZ,
    )
    .await
    .expect_err("niemand");
    // Windows wiederholt den Verbindungsaufbau zu einem geschlossenen Port eine Weile: dort
    // greift oft zuerst die Frist.
    assert!(
        e.contains("/props not reachable") || e.ends_with("no answer from /props within 400ms"),
        "{e}"
    );
}

/// RM-8: Der Schlüssel geht als Bearer an den Server und nirgends sonst hin.
#[tokio::test]
async fn rm8_schluessel_nur_an_den_server() {
    let mut sk = skript("k1", 1);
    sk.schluessel = Some(SCHLUESSEL.into());
    let srv = Skriptserver::starten(sk).await;
    let p = profile(srv.port, "k1", 1, true);
    let s = &p.profil("tief").expect("tief").server[0];

    let e = server_pruefen(s, &umgebung(None), KURZ)
        .await
        .expect_err("ohne Variable");
    assert!(
        e.contains("environment variable TEST_MODELL_SCHLUESSEL") && e.contains("is not set"),
        "{e}"
    );
    let e = server_pruefen(s, &umgebung(Some("  ")), KURZ)
        .await
        .expect_err("leer");
    assert!(e.contains("is not set"), "{e}");
    let e = server_pruefen(s, &umgebung(Some("falsch")), KURZ)
        .await
        .expect_err("falscher Schlüssel");
    assert!(e.contains("API key rejected"), "{e}");
    assert!(!e.contains("falsch"), "{e}");
    server_pruefen(s, &umgebung(Some(SCHLUESSEL)), KURZ)
        .await
        .expect("richtiger Schlüssel");
    let k = proxy_goose_bridge::modell::schluessel(s, &umgebung(Some(SCHLUESSEL)))
        .expect("schlüssel")
        .expect("gesetzt");
    assert_eq!(format!("{k:?}"), "Schluessel([hidden])");

    let a = aufbau(FakeFs::default());
    let z = zugang(&p, umgebung(Some(SCHLUESSEL)));
    let prov = z
        .provider(&wahl(&p), "t1", a.bridge.protokoll("t1"))
        .expect("provider");
    assert_eq!(
        fragen(prov.as_ref(), "k1").await.expect("antwort"),
        "fertig"
    );
    // falscher Schlüssel beim Aufruf: Fehler ohne den Wert
    let z2 = zugang(&p, umgebung(Some("falsch-0815")));
    let prov2 = z2
        .provider(&wahl(&p), "t1", a.bridge.protokoll("t1"))
        .expect("provider");
    let e = fragen(prov2.as_ref(), "k1").await.expect_err("401");
    assert!(!e.contains("falsch-0815"), "{e}");

    let chat: Vec<_> = srv
        .empfangen()
        .into_iter()
        .filter(|a| a.pfad == CHAT_PFAD)
        .collect();
    assert_eq!(chat.len(), 2, "kein Wiederholen nach 401");
    assert_eq!(
        chat[0].kopfwert("authorization"),
        Some(format!("Bearer {SCHLUESSEL}").as_str())
    );
    let text = alle_ereignisse_als_text(&a);
    assert!(text.contains(EREIGNIS_AUFRUF));
    for geheim in [SCHLUESSEL, "falsch-0815"] {
        assert!(!text.contains(geheim), "Schlüssel im Event Store: {text}");
    }
    let aufrufe = ereignisse(&a, EREIGNIS_AUFRUF);
    assert_eq!(
        aufrufe
            .iter()
            .map(|e| e["ergebnis"].as_str().unwrap_or_default())
            .collect::<Vec<_>>(),
        vec!["ok", "fehler"]
    );
}

/// D-G8: Jeder Aufruf steht mit Profil, Server, Stufe, Tokens und Dauer im Event Store.
#[tokio::test]
async fn aufruf_steht_im_event_store() {
    let srv = Skriptserver::starten(skript("k1", 1)).await;
    let p = profile(srv.port, "k1", 1, false);
    let a = aufbau(FakeFs::default());
    let z = zugang(&p, umgebung(None));
    let w = wahl(&p);
    let prov = z
        .provider(&w, "t1", a.bridge.protokoll("t1"))
        .expect("provider");
    assert_eq!(prov.get_name(), PROVIDER_NAME);
    assert_eq!(prov.wahl(), &w);
    assert_eq!(prov.get_context_limit("k1", None).await, 8192);
    let mc = z.model_config(&w).expect("model config");
    assert_eq!(
        (mc.model_name.as_str(), mc.context_limit),
        ("k1", Some(8192))
    );

    assert_eq!(
        fragen(prov.as_ref(), "k1").await.expect("antwort"),
        "fertig"
    );
    let e = ereignisse(&a, EREIGNIS_AUFRUF);
    assert_eq!(e.len(), 1);
    let e = &e[0];
    assert_eq!(
        (
            e["profil"].as_str(),
            e["server"].as_str(),
            e["stufe"].as_str(),
            e["ergebnis"].as_str()
        ),
        (Some("tief"), Some("k1"), Some("S2"), Some("ok"))
    );
    assert_eq!(
        (e["eingabe_tokens"].as_i64(), e["ausgabe_tokens"].as_i64()),
        (Some(42), Some(7))
    );
    assert!(e["dauer_ms"].is_u64() && e["wartezeit_ms"].is_u64() && e["slot_anfrage"].is_u64());
    assert!(e.get("fehler").is_none());
    assert_eq!(z.zuteilung("tief").expect("zuteilung").belegt("k1"), 0);
    let r = srv.empfangen();
    let chat = r.iter().find(|a| a.pfad == CHAT_PFAD).expect("chat");
    assert_eq!(chat.json()["model"].as_str(), Some("k1"));
}

/// Ein Alias, der wie ein OpenAI-Modell heißt, geht trotzdem an die Chat-API des Servers.
#[tokio::test]
async fn alias_waehlt_nie_die_responses_api() {
    for alias in ["o3", "gpt-5", "gpt-5.1-mini"] {
        let srv = Skriptserver::starten(skript(alias, 1)).await;
        let p = profile(srv.port, alias, 1, false);
        let a = aufbau(FakeFs::default());
        let z = zugang(&p, umgebung(None));
        let prov = z
            .provider(&wahl(&p), "t1", a.bridge.protokoll("t1"))
            .expect("provider");
        assert_eq!(
            fragen(prov.as_ref(), alias).await.expect("antwort"),
            "fertig",
            "{alias}"
        );
        let pfade: Vec<String> = srv.empfangen().into_iter().map(|a| a.pfad).collect();
        assert_eq!(pfade, vec![CHAT_PFAD.to_owned()], "{alias}");
    }
}

/// RM-9: Nie mehr gleichzeitige Aufrufe als Slots; wer wartet, wartet in der Warteschlange.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rm9_slots_begrenzen_aufrufe() {
    let mut sk = skript("k1", 2);
    sk.chat.verzoegerung = Duration::from_millis(250);
    let srv = Skriptserver::starten(sk).await;
    let p = profile(srv.port, "k1", 2, false);
    let a = aufbau(FakeFs::default());
    let z = zugang(&p, umgebung(None));
    let prov = z
        .provider(&wahl(&p), "t1", a.bridge.protokoll("t1"))
        .expect("provider");
    let laeufe: Vec<_> = (0..5)
        .map(|_| {
            let prov = Arc::clone(&prov);
            tokio::spawn(async move { fragen(prov.as_ref(), "k1").await })
        })
        .collect();
    for l in laeufe {
        assert_eq!(l.await.expect("join").expect("antwort"), "fertig");
    }
    assert_eq!(srv.hoechstens_gleichzeitig(), 2, "höchstens 2 Slots");
    let e = ereignisse(&a, EREIGNIS_AUFRUF);
    assert_eq!(e.len(), 5);
    assert!(e.iter().all(|e| e["ergebnis"] == "ok"));
    // mindestens einer hat auf einen Slot gewartet
    assert!(e
        .iter()
        .any(|e| e["wartezeit_ms"].as_u64().unwrap_or(0) >= 200));
    assert_eq!(z.zuteilung("tief").expect("zuteilung").belegt("k1"), 0);
}

/// RM-9: Nach der Frist ohne Slot scheitert der Aufruf mit `kein_slot`; der Server sieht ihn nie.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rm9_frist_ohne_slot() {
    let mut sk = skript("k1", 1);
    sk.chat.verzoegerung = Duration::from_millis(1500);
    let srv = Skriptserver::starten(sk).await;
    let p = profile(srv.port, "k1", 1, false);
    let a = aufbau(FakeFs::default());
    let z = Modellzugang::neu(p.clone(), umgebung(None))
        .mit_fristen(Duration::from_millis(200), Duration::from_secs(30));
    let prov = z
        .provider(&wahl(&p), "t1", a.bridge.protokoll("t1"))
        .expect("provider");
    let erster = {
        let prov = Arc::clone(&prov);
        tokio::spawn(async move { fragen(prov.as_ref(), "k1").await })
    };
    while srv.empfangen().is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Zeitgrenze des Tests: endet die Frist nie, scheitert der Test, statt zu hängen
    let e = tokio::time::timeout(Duration::from_secs(30), fragen(prov.as_ref(), "k1"))
        .await
        .expect("Frist endet")
        .expect_err("kein Slot");
    assert!(e.contains("no free slot of model server \"k1\""), "{e}");
    assert_eq!(erster.await.expect("join").expect("erster"), "fertig");
    let e = ereignisse(&a, EREIGNIS_AUFRUF);
    let ergebnisse: Vec<_> = e.iter().map(|e| e["ergebnis"].as_str()).collect();
    assert_eq!(ergebnisse, vec![Some("kein_slot"), Some("ok")]);
    assert!(e[0]["wartezeit_ms"].as_u64().unwrap_or(0) >= 200);
    assert_eq!(
        srv.empfangen().len(),
        1,
        "der zweite Aufruf erreicht den Server nie"
    );
    assert_eq!(z.zuteilung("tief").expect("zuteilung").belegt("k1"), 0);
}

/// Ein abgebrochener Aufruf (Strom nie gelesen) gibt den Slot zurück und steht als `abgebrochen`
/// im Event Store.
#[tokio::test]
async fn abbruch_gibt_den_slot_zurueck() {
    let srv = Skriptserver::starten(skript("k1", 1)).await;
    let p = profile(srv.port, "k1", 1, false);
    let a = aufbau(FakeFs::default());
    let z = zugang(&p, umgebung(None));
    let prov = z
        .provider(&wahl(&p), "t1", a.bridge.protokoll("t1"))
        .expect("provider");
    let mc = z.model_config(&wahl(&p)).expect("mc");
    let strom = prov
        .stream(&mc, "system", &[Message::user().with_text("x")], &[])
        .await
        .expect("strom");
    assert_eq!(z.zuteilung("tief").expect("zuteilung").belegt("k1"), 1);
    drop(strom);
    assert_eq!(z.zuteilung("tief").expect("zuteilung").belegt("k1"), 0);
    let e = ereignisse(&a, EREIGNIS_AUFRUF);
    assert_eq!(e.len(), 1);
    assert_eq!(e[0]["ergebnis"], "abgebrochen");
    // danach geht der nächste Aufruf sofort durch
    assert_eq!(
        fragen(prov.as_ref(), "k1").await.expect("antwort"),
        "fertig"
    );
}

/// Lokaler Entscheider (S1) und Routing; RM-5: nur eine gültige Antwort zählt.
#[tokio::test]
async fn rm5_entscheider_und_routing() {
    let srv = Skriptserver::starten(skript("k1", 1)).await;
    let p = profile(srv.port, "k1", 1, false);
    let a = aufbau(FakeFs::default());
    let z = zugang(&p, umgebung(None));
    let prot = a.bridge.protokoll("t1");
    let ent = z
        .entscheider("t1", Arc::clone(&prot))
        .expect("S1 geroutet")
        .expect("entscheider");
    let optionen = p.optionen();

    srv.aendern(|s| s.chat.text = " S3\nweil schwer".into());
    let antwort = stufe_erfragen(&ent, "k1", &optionen, "Plane den Umbau")
        .await
        .expect("antwort");
    assert_eq!(antwort, "S3");
    let w = p
        .waehlen("reviewer", Antwort::Wahl(&antwort))
        .expect("wahl");
    assert_eq!((w.stufe, &w.herkunft), (Stufe::S3, &Herkunft::Entscheider));
    routing_festhalten(&prot, "reviewer", &w).expect("routing");

    // Anfrage an den Server: Optionen im System-Text, Auftrag als Daten, Ausgabe begrenzt
    let r = srv.empfangen();
    let j = r.last().expect("anfrage").json();
    let text = j.to_string();
    for teil in [
        "S1",
        "S2",
        "S3",
        "Answer with the option key only",
        "<data>",
        "Plane den Umbau",
    ] {
        assert!(text.contains(teil), "{teil} fehlt: {text}");
    }
    assert_eq!(
        j["max_tokens"]
            .as_i64()
            .or(j["max_completion_tokens"].as_i64()),
        Some(16)
    );

    // RM-5: Geschwätz zählt nicht, es gilt der Standard mit Grund
    srv.aendern(|s| s.chat.text = "I would pick S3 here".into());
    let antwort = stufe_erfragen(&ent, "k1", &optionen, "x")
        .await
        .expect("antwort");
    let w = p
        .waehlen("reviewer", Antwort::Wahl(&antwort))
        .expect("wahl");
    assert_eq!(w.stufe, Stufe::S2);
    assert!(
        matches!(&w.herkunft, Herkunft::Standard(g) if g.contains("decider answered \"I would pick S3 here\""))
    );
    routing_festhalten(&prot, "reviewer", &w).expect("routing");

    // Server-Fehler: Antwort::Fehler, ebenfalls Standard
    srv.aendern(|s| s.chat.status = 401);
    let fehler = stufe_erfragen(&ent, "k1", &optionen, "x")
        .await
        .expect_err("fehler");
    let w = p
        .waehlen("reviewer", Antwort::Fehler(&fehler))
        .expect("wahl");
    assert!(matches!(&w.herkunft, Herkunft::Standard(g) if g.starts_with("decider failed: ")));

    let r = ereignisse(&a, EREIGNIS_ROUTING);
    assert_eq!(r.len(), 2);
    assert_eq!(
        (
            r[0]["herkunft"].as_str(),
            r[0]["stufe"].as_str(),
            r[0]["rolle"].as_str()
        ),
        (Some("decider"), Some("S3"), Some("reviewer"))
    );
    assert!(r[0].get("grund").is_none());
    assert_eq!(r[1]["herkunft"], "default");
    assert!(r[1]["grund"]
        .as_str()
        .is_some_and(|g| g.contains("I would pick S3 here")));
    // jede Frage an den Entscheider ist ein Modellaufruf der Stufe S1
    let aufrufe = ereignisse(&a, EREIGNIS_AUFRUF);
    assert_eq!(aufrufe.len(), 3);
    assert!(aufrufe.iter().all(|e| e["stufe"] == "S1"));
}

/// Andere Fragen als `Choice` beantwortet der lokale Entscheider nicht.
#[tokio::test]
async fn entscheider_nur_fuer_auswahl() {
    use oi_kit_providers::decision::{DecisionProvider, DecisionQuestion, DecisionRequest};
    let srv = Skriptserver::starten(skript("k1", 1)).await;
    let p = profile(srv.port, "k1", 1, false);
    let a = aufbau(FakeFs::default());
    let z = zugang(&p, umgebung(None));
    let ent = z
        .entscheider("t1", a.bridge.protokoll("t1"))
        .expect("S1")
        .expect("entscheider");
    let mut questions = HashMap::new();
    questions.insert(
        "x".to_owned(),
        DecisionQuestion::Noul {
            instructions: "ja oder nein".into(),
            criteria: None,
        },
    );
    let r = ent
        .create_decision(&DecisionRequest {
            model: "k1".into(),
            state: Value::Null,
            questions,
        })
        .await;
    assert!(r.is_err_and(|e| e.to_string().contains("only choice questions")));
    assert!(srv.empfangen().is_empty());
}
