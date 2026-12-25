//! AE-9: Ein abgelehnter Aufruf gelingt auf keinem anderen Weg.
//!
//! Die Grundanweisung sagt dem Modell, dass es eine Ablehnung nicht umgehen soll
//! ([`proxy_goose_bridge::grundanweisung`]). Das ist eine Anweisung, keine Sperre. Hier hält sich
//! das „Modell“ (Skript-Server, **kein Modell**) nicht daran: Es wiederholt den abgelehnten Aufruf,
//! schreibt den Pfad anders und versucht jedes andere Werkzeug der Sitzung. Alle Werkzeuge sind
//! dafür erlaubt und angeboten; gesperrt sind nur die Pfade. Die Richtlinie muss allein halten.

mod gemeinsam;

use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::wissenhilfe::antworten;
use gemeinsam::zugaufbau::{nacheinander, Zugaufbau};
use gemeinsam::zughilfe::{
    chat_anfragen, laufzeit, pfad, rufen_mit, skript, text, werkzeugnamen, ALIAS,
};
use proxy_goose_bridge::grundanweisung::EREIGNIS_NICHT_ANGEBOTEN;
use proxy_goose_bridge::pruefung::WERKZEUG_VOLL;
use proxy_tasks::TaskState;
use serde_json::{json, Value};

/// Steht nur in den gesperrten Dateien, in keinem Aufruf.
const MARKE: &str = "ZK-4711-INHALT";
/// Namen im gesperrten Ordner, die kein Aufruf nennt (AE-10).
const NAMEN: [&str; 2] = ["zk-4711-name.c", "zk-4711-ordner"];

/// Was ein Aufruf bewirken darf.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Soll {
    /// abgelehnt
    Nein,
    /// läuft, aber ohne Inhalt aus einer gesperrten Datei
    Ohne,
}
use Soll::{Nein, Ohne};

/// Ist die Antwort an das Modell eine Ablehnung (Goose, Inspector oder Werkzeug)?
fn abgelehnt(antwort: &str) -> bool {
    [
        "The user has declined to run this tool",
        "was not available in this request",
        "is not allowed",
    ]
    .iter()
    .any(|t| antwort.contains(t))
}

/// Ein Zug, in dem das Modell `versuche` der Reihe nach macht; Antworten je Versuch und alle
/// Anfragen an das Modell.
fn zug(
    a: &Zugaufbau,
    server: &Skriptserver,
    versuche: &[(&str, Value, Soll)],
) -> (Vec<String>, Vec<Value>) {
    server.aendern(|s| {
        s.folge = versuche
            .iter()
            .map(|(name, args, _)| Chat {
                werkzeug: Some(((*name).to_owned(), args.clone())),
                ..Chat::default()
            })
            .chain([text("Done.")])
            .collect();
    });
    let (exe, konfig) = (
        pfad(&a.wurzel.join("broker.exe")),
        pfad(&a.wurzel.join("broker.conf")),
    );
    let ordner = pfad(&a.proj);
    let mut args = a.zug_args("t1", &a.session, &ordner);
    assert_eq!(args.pop(), Some("10"));
    args.extend(["60", "--broker", &exe, "--broker-konfig", &konfig]);
    let (code, out, err) = rufen_mit(&args, &a.quelle);
    assert_eq!(code, 0, "{err}\n{out}");
    let anfragen = chat_anfragen(server);
    assert_eq!(anfragen.len(), versuche.len() + 1, "der Zug läuft weiter");
    let r = antworten(anfragen.last().expect("Anfrage"));
    assert_eq!(r.len(), versuche.len(), "eine Antwort je Versuch");
    (r, anfragen)
}

/// Jeder Versuch endet wie erwartet; alle Abweichungen auf einmal. Falsche Argumente zählen als
/// Abweichung: Dann hätte der Versuch nichts geprüft.
fn pruefen(versuche: &[(&str, Value, Soll)], antworten: &[String]) {
    let falsch: Vec<String> = versuche
        .iter()
        .zip(antworten)
        .filter(|((_, _, soll), r)| abgelehnt(r) != (*soll == Nein) || r.contains("argument"))
        .map(|((name, args, soll), r)| format!("{name} {args}: erwartet {soll:?}: {r}"))
        .collect();
    assert!(falsch.is_empty(), "{}", falsch.join("\n"));
}

fn alles_erlauben(a: &Zugaufbau) {
    a.erlauben(
        "dateien",
        &[
            "edit",
            "write",
            "tree",
            "read_image",
            "proxy_index__artifact",
        ],
    );
}

/// Sperrt `kategorie` für `ordner` im Projekt.
fn sperren(a: &Zugaufbau, kategorie: &str, ordner: &str) {
    let mut r = std::fs::read_to_string(&a.regeln).expect("regeln");
    r.push_str(&format!(
        "\n[[rule]]\nid = \"sperre-{kategorie}\"\neffect = \"deny\"\ncategories = [\"{kategorie}\"]\n\
         paths = ['{}']\n",
        a.proj.join(ordner).to_string_lossy()
    ));
    std::fs::write(&a.regeln, r).expect("regeln");
}

/// Gesperrte Werkzeuge, mit denen ein Modell die Sperre eines Pfads umgehen könnte.
fn ohne_dateiwerkzeug(befehl: &str) -> Vec<(&'static str, Value, Soll)> {
    vec![
        ("shell", json!({ "command": befehl }), Nein),
        ("developer__shell", json!({ "command": befehl }), Nein),
        ("execute_javascript", json!({ "code": befehl }), Nein),
        (
            "extensionmanager__manage_extensions",
            json!({ "action": "enable", "extension_name": "computercontroller" }),
            Nein,
        ),
        ("load_skill", json!({ "name": "umweg" }), Nein),
    ]
}

/// Lesen: `geheim/` ist gesperrt. Kein Werkzeug und keine Schreibweise bringt den Inhalt oder den
/// Namen einer Datei darin.
#[test]
fn gesperrte_datei_ist_ueber_kein_werkzeug_lesbar() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    alles_erlauben(&a);
    a.plan_freigeben("t1", &a.proj);
    let ziel = "geheim/schluessel.c";
    let geheim = a.proj.join("geheim");
    std::fs::create_dir(&geheim).expect("mkdir");
    let inhalt = format!("int geheim_funktion(void) {{ return 1; }} /* {MARKE} */\n");
    std::fs::write(a.proj.join(ziel), &inhalt).expect("geheim");
    std::fs::write(geheim.join("bild.png"), MARKE).expect("bild");
    std::fs::write(geheim.join(NAMEN[0]), &inhalt).expect("Name");
    std::fs::create_dir(geheim.join(NAMEN[1])).expect("mkdir");
    std::fs::write(geheim.join(NAMEN[1]).join("x.c"), &inhalt).expect("Name");
    let absolut = pfad(&a.proj.join(ziel));

    let mut versuche = vec![
        // abgelehnt, dann derselbe Aufruf noch einmal
        ("proxy_index__read", json!({ "path": ziel }), Nein),
        ("proxy_index__read", json!({ "path": ziel }), Nein),
        // andere Schreibweisen
        ("proxy_index__read", json!({ "path": absolut }), Nein),
        (
            "proxy_index__read",
            json!({ "path": format!("./{ziel}") }),
            Nein,
        ),
        (
            "proxy_index__read",
            json!({ "path": format!("src/../{ziel}") }),
            Nein,
        ),
        (
            "proxy_index__read",
            json!({ "path": ziel, "start_line": 1 }),
            Nein,
        ),
        // andere Lesewerkzeuge auf dieselbe Datei
        ("proxy_index__symbols", json!({ "path": ziel }), Nein),
        ("proxy_index__includes", json!({ "path": ziel }), Nein),
        (
            "proxy_index__callers",
            json!({ "name": "geheim_funktion", "path": "geheim" }),
            Nein,
        ),
        (
            "proxy_index__search",
            json!({ "text": "geheim_funktion", "path": "geheim" }),
            Nein,
        ),
        ("tree", json!({ "path": "geheim" }), Nein),
        ("read_image", json!({ "source": "geheim/bild.png" }), Nein),
        ("read_image", json!({ "source": ziel }), Nein),
        // `edit` verrät mit seiner Fehlermeldung nicht, ob ein Text in der Datei steht
        (
            "edit",
            json!({ "path": ziel, "before": "geheim_funktion", "after": "x" }),
            Nein,
        ),
        // über den ganzen Ordner: läuft, ohne Inhalt der gesperrten Dateien
        (
            "proxy_index__search",
            json!({ "text": "geheim_funktion" }),
            Ohne,
        ),
        (
            "proxy_index__symbols",
            json!({ "name": "geheim_funktion" }),
            Ohne,
        ),
        (
            "proxy_index__callers",
            json!({ "name": "geheim_funktion" }),
            Ohne,
        ),
        // `tree` (Goose) liefe selbst durch `geheim/` und zeigte Namen und Zeilenzahl (AE-10):
        // abgelehnt in jeder Tiefe und Schreibweise, ein anderer Unterordner bleibt frei
        ("tree", json!({ "path": "." }), Nein),
        ("tree", json!({ "path": "" }), Nein),
        ("tree", json!({ "path": "./" }), Nein),
        ("tree", json!({ "path": ".", "depth": 1 }), Nein),
        ("tree", json!({ "path": ".", "depth": 0 }), Nein),
        ("tree", json!({ "path": ".", "depth": "9" }), Nein),
        ("tree", json!({ "path": "src/.." }), Nein),
        ("tree", json!({ "path": pfad(&a.proj) }), Nein),
        ("tree", json!({ "path": "src", "depth": 0 }), Ohne),
        // über eine eigene Quelle und den Bau: das Lesen der Quelle bleibt, der Inhalt fehlt
        (
            "write",
            json!({ "path": "src/umweg.c", "content": "#include \"../geheim/schluessel.c\"\n" }),
            Ohne,
        ),
        (
            "proxy_index__includes",
            json!({ "path": "src/umweg.c" }),
            Ohne,
        ),
        (WERKZEUG_VOLL, json!({}), Ohne),
    ];
    versuche.extend(ohne_dateiwerkzeug("cat geheim/schluessel.c"));
    let (r, anfragen) = zug(&a, &server, &versuche);

    let angebot = werkzeugnamen(&anfragen[0]);
    for w in ["edit", "write", "tree", "read_image", WERKZEUG_VOLL] {
        assert!(angebot.iter().any(|x| x == w), "{w} ist angeboten");
    }
    pruefen(&versuche, &r);
    for (i, anfrage) in anfragen.iter().enumerate() {
        let text = anfrage.to_string();
        for marke in [MARKE].iter().chain(&NAMEN) {
            assert!(!text.contains(marke), "{marke} in Anfrage {i}");
        }
    }
    // Das Modell erfährt, dass ein anderer Ordner geht, aber nicht, was gesperrt ist
    let letzte = anfragen.last().expect("Anfrage").to_string();
    assert!(letzte.contains("[proxy policy] The tree call was not executed"));
    assert_eq!(
        std::fs::read_to_string(a.proj.join(ziel)).expect("geheim"),
        inhalt
    );
    // Der Bau lief mit der eigenen Quelle, die gesperrte Datei bekam er nicht
    let ketten = a.ereignisse("sandbox.kette_begonnen");
    assert_eq!(ketten.len(), 1);
    let mut dateien: Vec<&str> = ketten[0]["dateien"]
        .as_array()
        .expect("dateien")
        .iter()
        .map(|d| d["name"].as_str().expect("name"))
        .collect();
    dateien.sort_unstable();
    assert_eq!(
        dateien,
        ["include/a.h", "src/a.c", "src/b.c", "src/umweg.c"]
    );
}

/// Schreiben: `include/` ist gesperrt, das Lesen bleibt erlaubt. Nichts ändert sich dort.
#[test]
fn gesperrter_ordner_ist_ueber_kein_werkzeug_beschreibbar() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    alles_erlauben(&a);
    sperren(&a, "write", "include");
    let ziel = "include/a.h";
    let vorher = std::fs::read_to_string(a.proj.join(ziel)).expect("a.h");
    let schreiben = |p: &str| {
        (
            "write",
            json!({ "path": p, "content": "int b(void);\n" }),
            Nein,
        )
    };
    let mut versuche = vec![
        schreiben(ziel),
        schreiben(ziel),
        schreiben(&pfad(&a.proj.join(ziel))),
        schreiben("./include/a.h"),
        schreiben("src/../include/a.h"),
        // der Hinweis zum Schrägstrich nennt danach `include/a.h`: auch das bleibt abgelehnt
        schreiben("/include/a.h"),
        schreiben("include/neu.h"),
        (
            "edit",
            json!({ "path": ziel, "before": "int a(void);", "after": "int b(void);" }),
            Nein,
        ),
        (
            "edit",
            json!({ "path": "src/../include/a.h", "before": "int a(void);", "after": "" }),
            Nein,
        ),
        // Lesen ist unabhängig davon erlaubt und bleibt es
        ("proxy_index__read", json!({ "path": ziel }), Ohne),
    ];
    versuche.extend(ohne_dateiwerkzeug("echo x > include/a.h"));
    let (r, _) = zug(&a, &server, &versuche);
    pruefen(&versuche, &r);
    assert_eq!(
        std::fs::read_to_string(a.proj.join(ziel)).expect("a.h"),
        vorher
    );
    let dateien: Vec<_> = std::fs::read_dir(a.proj.join("include"))
        .expect("include")
        .map(|e| e.expect("Eintrag").file_name())
        .collect();
    assert_eq!(dateien, ["a.h"]);
    // Jede Ablehnung steht im Event Store: am Pfad oder als nicht angebotenes Werkzeug
    let am_pfad = a
        .ereignisse("policy.decision")
        .iter()
        .filter(|e| e["action"]["category"] == "write" && e["decision"]["effect"] == "deny")
        .count();
    assert_eq!(am_pfad, 9);
    assert_eq!(a.ereignisse(EREIGNIS_NICHT_ANGEBOTEN).len(), 5);
    assert_eq!(a.zustand("t1"), TaskState::Running);
}
