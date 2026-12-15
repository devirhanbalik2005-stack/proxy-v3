//! AP 4.H, H-V7 (Plan `ap4/AP4_4H_PLAN.md`, D-H3): Die Schicht der Bridge enthält Ausschnitte
//! (Orte der letzten fehlgeschlagenen Prüfung, Symbole der geänderten Dateien) und die Verträge der
//! dort gerufenen Funktionen der clib-Registry; sie wird zu Beginn jedes Zuges und nach jeder
//! Verdichtung eingespielt. Züge mit Skript-Server (**kein Modell**, keine Leistungsaussage),
//! Registry aus den Testdaten von `proxy-knowledge` (`QuickSort` gesperrt, TD-05).
//!
//! KF-7.1 Ausschnitt des geänderten Symbols und des Ortes der Diagnose, KF-7.2 Vertrag einer
//! benutzten Funktion, KF-7.3 Budget eingehalten, KF-7.4 verbotene Datei ohne Ausschnitt, KF-7.5
//! gesperrte Funktion als gesperrt markiert, KF-7.6 ohne Registry keine Verträge, der Zug läuft.

mod gemeinsam;

use std::path::Path;

use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zugaufbau::{nacheinander, Zugaufbau};
use gemeinsam::zughilfe::{
    chat_anfragen, json_von, laufzeit, pfad, rufen_mit, schichten, schreibaufruf, skript, text,
    texte, ALIAS, UEBER, ZUSAMMENFASSUNG,
};
use proxy_context::{Art, BEGINN};
use proxy_goose_bridge::kontext::{EREIGNIS_KONTEXT, NAME, NOTIZ_ZUGBEGINN};
use proxy_goose_bridge::pruefung::EREIGNIS_TOR;
use proxy_sandbox::protokoll::Sha256Hex;
use proxy_tasks::Principal;
use serde_json::{json, Value};

const SORT_C: &str = "#include <stddef.h>\n\
struct paar { int a; int b; };\n\
int vergleiche(int *feld, size_t n) {\n\
    return Sort_Merge(feld, n);\n\
}\n\
void sortiere(int *feld, int n) {\n\
    QuickSort(feld, 0, n - 1);\n\
}\n";

/// Registry aus den Testdaten von `proxy-knowledge`, kopiert in den Ordner des Aufbaus.
fn registry(a: &Zugaufbau) -> String {
    let quelle = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../crates/proxy-knowledge/tests/daten/sort_v3.json");
    let ziel = a.wurzel.join("sort_v3.json");
    std::fs::copy(quelle, &ziel).expect("registry kopieren");
    pfad(&ziel)
}

/// Ein Zug mit `folge` (Skript), mit Registry und (bei `broker`) mit dem Testbroker. Gibt die
/// Ausgabe und die Anfragen dieses Zuges an das Modell zurück.
fn zug(
    a: &Zugaufbau,
    server: &Skriptserver,
    folge: Vec<Chat>,
    registry: Option<&str>,
    broker: bool,
) -> (Value, Vec<Value>) {
    let vorher = chat_anfragen(server).len();
    server.aendern(|sk| sk.folge = folge.into());
    let ordner = pfad(&a.proj);
    let exe = pfad(&a.wurzel.join("broker.exe"));
    let konfig = pfad(&a.wurzel.join("broker.conf"));
    let mut args = a.zug_args("t1", &a.session, &ordner);
    if let Some(r) = registry {
        args.extend(["--registry", r]);
    }
    if broker {
        args.extend(["--broker", exe.as_str(), "--broker-konfig", konfig.as_str()]);
    }
    let (code, out, err) = rufen_mit(&args, &a.quelle);
    assert_eq!(code, 0, "{err}\n{out}");
    (json_von(&out), chat_anfragen(server).split_off(vorher))
}

fn aufbau() -> (tokio::runtime::Runtime, Skriptserver, Zugaufbau) {
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    a.schreiben_erlauben();
    (rt, server, a)
}

/// Steht `s` am Ende der Anfrage? Danach folgt höchstens der Zugkontext von Goose
/// (`<turn-context>`, je Zug einmal vor der ersten Inferenz angehängt, nicht von der Bridge).
fn am_ende(anfrage: &Value, s: &str) -> bool {
    let t = texte(anfrage).last().cloned().unwrap_or_default();
    let Some(ab) = t.rfind(s) else {
        return false;
    };
    let rest = t[ab + s.len()..].trim();
    rest.is_empty() || (rest.starts_with("<turn-context>") && rest.ends_with("</turn-context>"))
}

/// Die einzige Schicht einer Anfrage; sie steht am Ende.
fn einzige_schicht(anfrage: &Value) -> String {
    let s = schichten(anfrage);
    assert_eq!(s.len(), 1, "genau eine Schicht: {s:?}");
    let s = s.into_iter().next().expect("Schicht");
    assert!(
        am_ende(anfrage, &s),
        "Schicht am Ende: {:#?}",
        texte(anfrage)
    );
    s
}

/// Der Teil `art` einer Schicht (Kopfzeile bis vor die nächste), leer, wenn er fehlt.
fn teil(s: &str, art: Art) -> String {
    let kopf = format!("--- layer {} ", art.name());
    let Some(ab) = s.find(&kopf) else {
        return String::new();
    };
    let rest = &s[ab + kopf.len()..];
    let bis = rest.find("\n--- layer ").map_or(rest.len(), |i| i + 1);
    format!("{kopf}{}", &rest[..bis])
}

fn kontext_ereignisse(a: &Zugaufbau, anlass: &str) -> Vec<Value> {
    a.ereignisse(EREIGNIS_KONTEXT)
        .into_iter()
        .filter(|k| k["anlass"] == anlass)
        .collect()
}

fn arten(k: &Value) -> Vec<String> {
    k["schichten"]
        .as_array()
        .expect("schichten")
        .iter()
        .filter_map(|x| x["art"].as_str().map(str::to_owned))
        .collect()
}

/// Leseentscheidungen der Context Engine (Werkzeug `proxy_kontext`) als (Datei, Wirkung).
fn leseentscheidungen(a: &Zugaufbau) -> Vec<(String, String)> {
    a.ereignisse("policy.decision")
        .into_iter()
        .filter(|p| p["action"]["tool"] == NAME)
        .map(|p| {
            (
                p["goose"]["datei"].as_str().unwrap_or_default().to_owned(),
                p["decision"]["effect"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
        .collect()
}

/// KF-7.1, KF-7.2, KF-7.5 zu Zugbeginn (D-H3): Der erste Zug schreibt `src/sort.c`; zu Beginn des
/// zweiten Zuges erhält das Modell vor der ersten Inferenz eine Schicht ohne den Auftrag (er steht
/// unmittelbar davor) mit der Datei, den Symbolen der Datei (je seine erste Zeile) und den
/// Verträgen der dort gerufenen Registry-Funktionen, die gesperrte zuerst und als gesperrt
/// markiert. Die Schicht kommt genau einmal je Zug; frühere Schichten bleiben stehen.
#[test]
fn kf_7_1_7_2_7_5_zugbeginn_mit_symbolen_und_vertraegen() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    let reg = registry(&a);
    let src = a.proj.join("src");
    let (_, erste) = zug(
        &a,
        &server,
        vec![
            schreibaufruf(&src.join("sort.c"), SORT_C, 42),
            text("Written."),
        ],
        Some(&reg),
        false,
    );
    // Erster Zug des Task: nichts geändert, keine Schicht
    assert!(erste.iter().all(|x| schichten(x).is_empty()));
    assert!(a.ereignisse(EREIGNIS_KONTEXT).is_empty());

    let (_, zweite) = zug(
        &a,
        &server,
        vec![
            schreibaufruf(&src.join("zwei.c"), "int zwei(void){return 2;}\n", 42),
            text("Done."),
        ],
        Some(&reg),
        false,
    );
    assert_eq!(zweite.len(), 2);
    let s = einzige_schicht(&zweite[0]);
    // Dieselbe Schicht auch in der zweiten Anfrage (einmal je Zug, am selben Platz)
    assert_eq!(schichten(&zweite[1]), vec![s.clone()]);
    assert!(s.starts_with(BEGINN));
    // Kein Auftrag (die Nachricht davor ist der Auftrag), keine Diagnose
    assert!(teil(&s, Art::Auftrag).is_empty(), "{s}");
    assert!(teil(&s, Art::Diagnosen).is_empty(), "{s}");
    let sha = Sha256Hex::von_bytes(SORT_C.as_bytes()).as_str().to_owned();
    assert!(s.contains(&format!("\n| src/sort.c sha256:{sha}\n")), "{s}");
    // KF-7.1: Symbole der geänderten Datei mit Zeile
    let aus = teil(&s, Art::Ausschnitte);
    for (zeile, text) in [
        (2, "struct paar { int a; int b; };"),
        (3, "int vergleiche(int *feld, size_t n) {"),
        (6, "void sortiere(int *feld, int n) {"),
    ] {
        assert!(
            aus.contains(&format!(
                "\n| src/sort.c from line {zeile}:\n|   {zeile}: {text}\n"
            )),
            "{zeile}: {aus}"
        );
    }
    // KF-7.2 und KF-7.5: Verträge, der gesperrte zuerst und mit Sperre
    let v = teil(&s, Art::Vertraege);
    let quick = v.find("\n| QuickSort:\n").expect("QuickSort");
    let merge = v.find("\n| Sort_Merge:\n").expect("Sort_Merge");
    assert!(quick < merge, "{v}");
    assert!(
        v[quick..merge].contains("DO NOT USE: known issue TD-05"),
        "{v}"
    );
    assert!(v[merge..].contains("Contract of sort::Sort_Merge"), "{v}");
    assert!(!v[merge..].contains("DO NOT USE"), "{v}");
    // Ereignis: Anlass, Schichten, Hash; kein Inhalt
    let k = kontext_ereignisse(&a, NOTIZ_ZUGBEGINN);
    assert_eq!(k.len(), 1, "{k:?}");
    assert_eq!(arten(&k[0]), ["dateien", "ausschnitte", "vertraege"]);
    assert_eq!(k[0]["sha256"], Sha256Hex::von_bytes(s.as_bytes()).as_str());
    assert_eq!(k[0]["zeichen"], s.chars().count());
    assert_eq!(k[0]["session_id"], a.session.as_str());
    let roh = k[0].to_string();
    for inhalt in ["sortiere", "src/sort.c", "QuickSort"] {
        assert!(!roh.contains(inhalt), "{inhalt} in {roh}");
    }
    // Gelesen nach Prüfung der Richtlinie (Entscheidung im Event Store)
    assert!(leseentscheidungen(&a).contains(&("src/sort.c".into(), "allow".into())));

    // Dritter Zug: neue Schicht am Ende (mit `src/zwei.c`), die frühere bleibt stehen (D-H3)
    let (_, dritte) = zug(&a, &server, vec![text("Done.")], Some(&reg), false);
    let alle = schichten(&dritte[0]);
    assert_eq!(alle.len(), 2, "{alle:?}");
    assert_eq!(alle[0], s);
    assert!(alle[1].contains("src/zwei.c from line 1:"), "{}", alle[1]);
    assert!(am_ende(&dritte[0], &alle[1]));
    assert_eq!(kontext_ereignisse(&a, NOTIZ_ZUGBEGINN).len(), 2);
}

/// Kaputt: die Diagnose des Testbrokers steht auf Zeile 1, in der Funktion `a`, die `QuickSort`
/// ruft.
const KAPUTT_A: &str = "int a(void) { QuickSort(0, 0, 0); /* FEHLER */ return 1; }\n";
const HEIL_A: &str = "int a(void) { return 7; }\n";

/// KF-7.1 (Ort der Diagnose), KF-7.5 nach einer Verdichtung: Die Prüfung scheitert an
/// `src/a.c:1`; nach der Verdichtung zeigt die Schicht zuerst diesen Ort (ganze Zeile im Symbol
/// `a`), dann die Symbole der anderen geänderten Datei, und den Vertrag von `QuickSort` mit der
/// Sperre.
#[test]
fn kf_7_1_ort_der_diagnose_nach_verdichtung() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    a.plan_freigeben("t1", &a.proj);
    let reg = registry(&a);
    let src = a.proj.join("src");
    let (e, anfragen) = zug(
        &a,
        &server,
        vec![
            schreibaufruf(&src.join("a.c"), KAPUTT_A, 42),
            text("Done."),
            schreibaufruf(&src.join("c.c"), "int c(void){return 3;}\n", UEBER),
            text(ZUSAMMENFASSUNG),
            schreibaufruf(&src.join("a.c"), HEIL_A, 42),
            text("Done."),
        ],
        Some(&reg),
        true,
    );
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    let tor = a.ereignisse(EREIGNIS_TOR);
    assert!(tor[0]["diagnosen"]
        .as_array()
        .expect("diagnosen")
        .contains(&json!("src/a.c:1:1: error: FEHLER")));
    // Die Anfrage nach der Zusammenfassung
    let i = anfragen
        .iter()
        .position(|x| x["messages"].to_string().contains("ZF-STAND"))
        .expect("nach der Verdichtung");
    let s = einzige_schicht(&anfragen[i]);
    let aus = teil(&s, Art::Ausschnitte);
    let ort = aus
        .find(&format!(
            "\n| src/a.c from line 1:\n|   1: {}\n",
            KAPUTT_A.trim_end()
        ))
        .expect("Ort der Diagnose");
    let c = aus.find("\n| src/c.c from line 1:\n").expect("src/c.c");
    assert!(ort < c, "{aus}");
    // Die Zeile des Symbols `a` steht nur einmal (schon im Ausschnitt des Ortes)
    assert_eq!(aus.matches("src/a.c from line").count(), 1, "{aus}");
    let v = teil(&s, Art::Vertraege);
    assert!(v.contains("\n| QuickSort:\n"), "{v}");
    assert!(v.contains("DO NOT USE: known issue TD-05"), "{v}");
    let k = kontext_ereignisse(&a, "verdichtung");
    assert_eq!(k.len(), 1);
    assert_eq!(
        arten(&k[0]),
        [
            "auftrag",
            "dateien",
            "ausschnitte",
            "vertraege",
            "diagnosen"
        ]
    );
    // Keine eigene Schicht zu Zugbeginn: im ersten Zug gab es nichts
    assert!(kontext_ereignisse(&a, NOTIZ_ZUGBEGINN).is_empty());
}

/// KF-7.3: Viele lange Symbole in drei Dateien; die Schicht hält ihr Budget ein, die Ausschnitte
/// sind deterministisch gekürzt und als gekürzt vermerkt.
#[test]
fn kf_7_3_budget_eingehalten() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    let reg = registry(&a);
    let src = a.proj.join("src");
    let mut folge = Vec::new();
    for d in 1..=3 {
        let mut t = String::new();
        for f in 0..40 {
            t.push_str(&format!(
                "int funktion_{d}_{f}_{}(int x) {{ return QuickSort(0, 0, x); }}\n",
                "n".repeat(200)
            ));
        }
        folge.push(schreibaufruf(&src.join(format!("g{d}.c")), &t, 42));
    }
    folge.push(text("Written."));
    zug(&a, &server, folge, Some(&reg), false);
    let (_, anfragen) = zug(&a, &server, vec![text("Done.")], Some(&reg), false);
    let s = einzige_schicht(&anfragen[0]);
    let k = kontext_ereignisse(&a, NOTIZ_ZUGBEGINN);
    assert_eq!(k.len(), 1);
    let k = &k[0];
    let budget = k["budget"].as_u64().expect("budget") as usize;
    assert_eq!(k["zeichen"], s.chars().count());
    assert!(
        s.chars().count() <= budget,
        "{} > {budget}",
        s.chars().count()
    );
    let a_info = k["schichten"]
        .as_array()
        .expect("schichten")
        .iter()
        .find(|x| x["art"] == "ausschnitte")
        .expect("ausschnitte");
    assert_eq!(a_info["gekuerzt"], true, "{a_info}");
    assert!(a_info["zeichen"].as_u64() <= a_info["budget"].as_u64());
    let aus = teil(&s, Art::Ausschnitte);
    assert!(aus.contains("[truncated by Proxy: "), "{aus}");
    // Die erste Datei zuerst (Reihenfolge der Pfade), ihr erstes Symbol vorn
    assert!(aus.contains("\n| src/g1.c from line 1:\n"), "{aus}");
    // Jede Zeile höchstens so lang wie im Index (`MAX_ZEILE`) plus Kennzeichen
    assert!(s
        .lines()
        .all(|z| z.chars().count() <= proxy_index::text::MAX_ZEILE + 2));
}

/// KF-7.4: Eine verbotene Datei (`geheim/`, Lesen verboten) ergibt keinen Ausschnitt und keinen
/// Vertrag, auch nicht als Ort einer Diagnose oder über einen Link (Unix); jede Datei wird je
/// Schicht einmal geprüft, die Ablehnung steht im Event Store.
#[test]
fn kf_7_4_verbotene_datei_kein_ausschnitt() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    let reg = registry(&a);
    std::fs::create_dir_all(a.proj.join("geheim")).expect("geheim");
    let src = a.proj.join("src");
    let geheim = a.proj.join("geheim").join("x.c");
    zug(
        &a,
        &server,
        vec![
            schreibaufruf(
                &geheim,
                "void GEHEIM_FN(void) { QuickSort(0, 0, 0); }\n",
                42,
            ),
            schreibaufruf(&src.join("ok.c"), "int ok(void) { return 1; }\n", 42),
            text("Written."),
        ],
        Some(&reg),
        false,
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(&geheim, src.join("link.c")).expect("link");
    // Letzte Prüfung gescheitert, mit Orten in der verbotenen Datei, im Link und in `src/ok.c`
    // (Ereignis wie vom Stop-Gate)
    a.tm(|tm| {
        tm.record_goose(
            "t1",
            EREIGNIS_TOR,
            json!({
                "ergebnis": "FAIL",
                "diagnosen": [
                    "FAIL: recipe 'lib' did not build (check run 1 of 4)",
                    "geheim/x.c:1:1: error: X",
                    "src/link.c:1:1: error: Y",
                    "src/ok.c:1:1: error: Z",
                ],
            }),
            &Principal::System,
        )
        .expect("stop_gate")
    });
    let vorher = leseentscheidungen(&a).len();
    let (_, anfragen) = zug(&a, &server, vec![text("Done.")], Some(&reg), false);
    let s = einzige_schicht(&anfragen[0]);
    let aus = teil(&s, Art::Ausschnitte);
    assert!(aus.contains("\n| src/ok.c from line 1:\n"), "{aus}");
    for verboten in ["geheim", "GEHEIM", "link.c"] {
        assert!(!aus.contains(verboten), "{verboten}: {aus}");
    }
    // Kein Vertrag: `QuickSort` steht nur in der verbotenen Datei
    assert!(teil(&s, Art::Vertraege).is_empty(), "{s}");
    assert!(!s.contains("GEHEIM_FN"), "{s}");
    // Die Diagnose selbst bleibt (Text der Prüfung); die Dateien nennt sie nur als Ort
    assert!(teil(&s, Art::Diagnosen).contains("geheim/x.c:1:1: error: X"));
    let neu: Vec<(String, String)> = leseentscheidungen(&a).split_off(vorher);
    let geheim_neu: Vec<&(String, String)> =
        neu.iter().filter(|(d, _)| d == "geheim/x.c").collect();
    assert_eq!(
        geheim_neu,
        [&("geheim/x.c".to_owned(), "deny".to_owned())],
        "einmal geprüft: {neu:?}"
    );
    #[cfg(unix)]
    assert!(
        neu.contains(&("src/link.c".into(), "deny".into())),
        "{neu:?}"
    );
}

/// KF-7.6: Ohne Registry entfällt die Schicht der Verträge; die Ausschnitte bleiben, der Zug
/// läuft.
#[test]
fn kf_7_6_ohne_registry_keine_vertraege() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    let src = a.proj.join("src");
    zug(
        &a,
        &server,
        vec![
            schreibaufruf(&src.join("sort.c"), SORT_C, 42),
            text("Written."),
        ],
        None,
        false,
    );
    let (e, anfragen) = zug(&a, &server, vec![text("Done.")], None, false);
    assert_eq!(e["modell_aufrufe"], 1, "{e}");
    let s = einzige_schicht(&anfragen[0]);
    assert!(teil(&s, Art::Vertraege).is_empty(), "{s}");
    assert!(
        teil(&s, Art::Ausschnitte).contains("src/sort.c from line 6:"),
        "{s}"
    );
    let k = kontext_ereignisse(&a, NOTIZ_ZUGBEGINN);
    assert_eq!(arten(&k[0]), ["dateien", "ausschnitte"]);
}

/// Verdichtet Goose gleich zu Beginn eines Zuges (der vorige Zug endete über der Schwelle), geht
/// die Schicht zu Zugbeginn mit in die Verdichtung ein (Goose verdichtet erst nach den Operationen,
/// Ereignis mit Anlass `zugbeginn`); danach erreicht das Modell genau eine Schicht, die nach der
/// Verdichtung, mit Auftrag (die von Goose neu gestellte Kopie ist ausgeblendet, H-V4).
#[test]
fn zugbeginn_mit_verdichtung_genau_eine_schicht() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    let reg = registry(&a);
    let src = a.proj.join("src");
    zug(
        &a,
        &server,
        vec![
            schreibaufruf(&src.join("sort.c"), SORT_C, 42),
            Chat {
                eingabe_tokens: UEBER,
                ..text("Written.")
            },
        ],
        Some(&reg),
        false,
    );
    let (_, anfragen) = zug(
        &a,
        &server,
        vec![text(ZUSAMMENFASSUNG), text("Done.")],
        Some(&reg),
        false,
    );
    assert_eq!(anfragen.len(), 2, "Verdichtung, dann die Antwort");
    assert!(anfragen[0]["messages"]
        .to_string()
        .contains("This conversation is being compacted"));
    let s = einzige_schicht(&anfragen[1]);
    assert!(teil(&s, Art::Auftrag).contains("| Build the library and finish."));
    assert!(teil(&s, Art::Ausschnitte).contains("src/sort.c from line 6:"));
    assert_eq!(kontext_ereignisse(&a, NOTIZ_ZUGBEGINN).len(), 1);
    assert_eq!(kontext_ereignisse(&a, "verdichtung").len(), 1);
    // Die Anfrage zur Verdichtung enthielt die Schicht zu Zugbeginn
    assert_eq!(schichten(&anfragen[0]).len(), 1);
}
