//! AP 4.G, G-V1: Profildatei des Resource Manager (Plan `ap4/AP4_4G_PLAN.md`, Fälle RM-1, RM-2, RM-3).

use proxy_models::{ProfilFehler, Profile, ServerAngaben, Stufe};

const BEISPIEL: &str = include_str!("../beispiel/profile.toml");

fn beispiel() -> Profile {
    Profile::aus_toml(BEISPIEL).expect("Beispiel gültig")
}

/// Beispiel mit Ersetzung (genau ein Vorkommen) und die Fehlermeldung.
fn fehler_mit(alt: &str, neu: &str) -> String {
    assert_eq!(BEISPIEL.matches(alt).count(), 1, "{alt}");
    match Profile::aus_toml(&BEISPIEL.replace(alt, neu)) {
        Ok(_) => String::new(),
        Err(e) => e.to_string(),
    }
}

fn abgelehnt(alt: &str, neu: &str, teil: &str) {
    let f = fehler_mit(alt, neu);
    assert!(f.contains(teil), "{neu}: {f:?} enthält nicht {teil:?}");
}

/// D-G3: Das Profil `tief` ist die K1-Konfiguration aus 4.D-6 (K1/K2-Regel des Benchmark-Plans).
#[test]
fn beispiel_ist_die_k1_konfiguration() {
    let p = beispiel();
    let k1: toml::Table = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../bench/ablauf/konfiguration/K1-qwen3-coder-30b.toml"
    ))
    .expect("K1-Konfiguration")
    .parse()
    .expect("TOML");
    let s = |k: &str| k1[k].as_str().expect(k).to_owned();
    let tief = p.profil("tief").expect("tief");
    assert_eq!(tief.server.len(), 1);
    let k = &tief.server[0];
    assert_eq!(k.modell_datei, s("modell"));
    assert_eq!(k.modell_sha256, s("modell_sha256"));
    assert_eq!(k.kontext.to_string(), s("kontext"));
    assert_eq!(
        k.server_args,
        s("server_args")
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    );
    // k1_lauf.sh: --host 127.0.0.1 --alias k1 --no-webui --ctx-size <kontext> --parallel 1
    assert_eq!(k.slots, 1);
    assert_eq!(k.modell_alias, "k1");
    let a = k.argumente().join(" ");
    for teil in [
        "--host 127.0.0.1 ",
        "--alias k1 ",
        "--ctx-size 32768 --parallel 1 --no-webui --fit off",
    ] {
        assert!(a.contains(teil), "{a}");
    }
    assert!(!a.contains("api"), "{a}");
    // Routing: alle Stufen auf tief, Standard S2
    assert_eq!(p.routing().standard_stufe, Stufe::S2);
    for st in Stufe::ALLE {
        assert_eq!(p.routing().stufen[&st], "tief");
        assert!(tief.server_fuer(st).is_some());
    }
    assert_eq!(p.routing().rollen["coder"], Stufe::S2);
    // Budget: Spitzen der Vorprüfung unter 90 %
    assert_eq!(p.vram_grenze_mib(&p.gpus()[0]), 14_672);
    assert_eq!(tief.vram_bedarf_mib(0), 12_754);
    assert_eq!(tief.vram_bedarf_mib(1), 10_636);
}

/// RM-1: Modellserver nur auf Loopback.
#[test]
fn rm1_nur_loopback() {
    for url in [
        "http://localhost:8080",
        "http://0.0.0.0:8080",
        "http://10.0.0.2:8080",
        "https://api.example.com",
        "http://127.0.0.1:8080/v1",
        "http://user@127.0.0.1:8080",
    ] {
        abgelehnt(
            "url = \"http://127.0.0.1:8080\"",
            &format!("url = \"{url}\""),
            "only http://127.0.0.1:<port> or http://[::1]:<port>",
        );
    }
    assert!(fehler_mit(
        "url = \"http://127.0.0.1:8080\"",
        "url = \"http://[::1]:8080\""
    )
    .is_empty());
}

/// RM-3: VRAM-Budget je Profil und GPU.
#[test]
fn rm3_vram_budget() {
    // genau an der Grenze (16303 × 90 / 100 = 14672,7 → 14672) erlaubt, darüber nicht
    assert!(fehler_mit("vram_mib = [12754, 10636]", "vram_mib = [14672, 10636]").is_empty());
    abgelehnt(
        "vram_mib = [12754, 10636]",
        "vram_mib = [14673, 10636]",
        "profile tief: GPU 0 needs 14673 MiB, limit 14672 MiB (90 % of 16303 MiB)",
    );
    abgelehnt(
        "vram_anteil_prozent = 90",
        "vram_anteil_prozent = 70",
        "GPU 0 needs 12754 MiB, limit 11412 MiB (70 % of 16303 MiB)",
    );
    abgelehnt(
        "vram_anteil_prozent = 90",
        "vram_anteil_prozent = 101",
        "between 1 and 100",
    );
    // zwei Server eines Profils zählen zusammen
    let zweiter = BEISPIEL.replace(
        "api_key_env = \"PROXY_MODELL_SCHLUESSEL\"",
        "api_key_env = \"PROXY_MODELL_SCHLUESSEL\"\n\n[[profil.server]]\nname = \"klein\"\n\
         stufen = [\"S1\"]\nengine = \"llama.cpp\"\nurl = \"http://127.0.0.1:8081\"\n\
         modell_alias = \"klein\"\nmodell_datei = \"/opt/k1/modelle/klein.gguf\"\n\
         modell_sha256 = \"0000000000000000000000000000000000000000000000000000000000000000\"\n\
         kontext = 8192\nslots = 1\nvram_mib = [0, 4100]",
    );
    let f = Profile::aus_toml(&zweiter).err().map(|e| e.to_string());
    let f = f.unwrap_or_default();
    // S1 doppelt bedient und GPU 1: 10636 + 4100 = 14736 > 14679
    assert!(f.contains("stage S1 served by two servers"), "{f}");
    assert!(f.contains("GPU 1 needs 14736 MiB, limit 14679 MiB"), "{f}");
    let ohne_s1 = zweiter.replace(
        "stufen = [\"S1\", \"S2\", \"S3\"]",
        "stufen = [\"S2\", \"S3\"]",
    );
    let f = Profile::aus_toml(&ohne_s1)
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(!f.contains("served by two"), "{f}");
    assert!(f.contains("GPU 1 needs 14736 MiB"), "{f}");
    let passt = ohne_s1.replace("vram_mib = [0, 4100]", "vram_mib = [0, 4043]");
    let p = Profile::aus_toml(&passt).expect("passt genau");
    let tief = p.profil("tief").expect("tief");
    assert_eq!(
        tief.server_fuer(Stufe::S1).map(|s| s.name.as_str()),
        Some("klein")
    );
    assert_eq!(
        tief.server_fuer(Stufe::S3).map(|s| s.name.as_str()),
        Some("k1")
    );
    assert_eq!(tief.vram_bedarf_mib(1), 14_679);
}

#[test]
fn format_und_felder() {
    assert_eq!(
        Profile::aus_toml(&BEISPIEL.replace("format = 1", "format = 2")),
        Err(ProfilFehler::NichtUnterstuetzt(
            "profile file format 2 (supported: 1)".into()
        ))
    );
    for (alt, neu, teil) in [
        ("format = 1", "", "format must be the whole number 1"),
        (
            "format = 1",
            "format = \"1\"",
            "format must be the whole number 1",
        ),
        (
            "vram_anteil_prozent = 90",
            "vram_anteil = 90",
            "unknown field `vram_anteil`",
        ),
        (
            "slots = 1",
            "slots = 1\nschluessel = \"x\"",
            "unknown field `schluessel`",
        ),
        ("slots = 1", "", "missing field `slots`"),
    ] {
        abgelehnt(alt, neu, teil);
    }
    assert!(matches!(
        Profile::aus_toml("format = 1\n[[gpu]"),
        Err(ProfilFehler::Toml(_))
    ));
}

#[test]
fn server_felder() {
    for (alt, neu, teil) in [
        ("name = \"k1\"", "name = \"K1\"", "server K1: name"),
        (
            "engine = \"llama.cpp\"",
            "engine = \"ollama\"",
            "engine \"ollama\" is not supported",
        ),
        (
            "modell_alias = \"k1\"",
            "modell_alias = \"k 1\"",
            "modell_alias",
        ),
        (
            "modell_datei = \"/opt/k1/modelle/qwen3-coder-30b-a3b-instruct-q4_k_m.gguf\"",
            "modell_datei = \"\\\\\\\\nas\\\\m.gguf\"",
            "UNC or device path",
        ),
        (
            "modell_datei = \"/opt/k1/modelle/qwen3-coder-30b-a3b-instruct-q4_k_m.gguf\"",
            "modell_datei = \"modelle/m.gguf\"",
            "not an absolute local path",
        ),
        (
            "1194192cf2a187eb02722edcc3f77b11d21f537048ce04b67ccf8ba78863006a",
            "1194192CF2A187EB02722EDCC3F77B11D21F537048CE04B67CCF8BA78863006A",
            "modell_sha256: 64 lowercase hex",
        ),
        ("kontext = 32768", "kontext = 512", "kontext 512"),
        ("slots = 1", "slots = 0", "slots 0: between 1 and 16"),
        ("slots = 1", "slots = 17", "slots 17"),
        (
            "vram_mib = [12754, 10636]",
            "vram_mib = [12754]",
            "one value per GPU (2), found 1",
        ),
        (
            "api_key_env = \"PROXY_MODELL_SCHLUESSEL\"",
            "api_key_env = \"GOOSE_API_KEY\"",
            "GOOSE_* variables are removed",
        ),
        (
            "api_key_env = \"PROXY_MODELL_SCHLUESSEL\"",
            "api_key_env = \"schluessel\"",
            "name of an environment variable",
        ),
        (
            "api_key_env = \"PROXY_MODELL_SCHLUESSEL\"",
            "server_programm = \"//srv/llama-server.exe\"",
            "server_programm",
        ),
        (
            "\"--fit\", \"off\",",
            "\"-hf\", \"x/y\",",
            "option \"-hf\" is not allowed",
        ),
        (
            "\"--fit\", \"off\",",
            "\"--port\", \"9\",",
            "--port is set from the profile",
        ),
        (
            "stufen = [\"S1\", \"S2\", \"S3\"]",
            "stufen = []",
            "stufen: at least one stage",
        ),
        (
            "stufen = [\"S1\", \"S2\", \"S3\"]",
            "stufen = [\"S0\", \"S2\", \"S3\"]",
            "S0 means deterministic tools",
        ),
        (
            "stufen = [\"S1\", \"S2\", \"S3\"]",
            "stufen = [\"S2\", \"S2\", \"S4\"]",
            "stage S2 given twice",
        ),
        (
            "stufen = [\"S1\", \"S2\", \"S3\"]",
            "stufen = [\"S2\", \"S3\", \"S4\"]",
            "S4 (cloud) is never routed",
        ),
        ("nr = 1", "nr = 2", "gpu number 2 at position 1"),
        (
            "speicher_mib = 16311",
            "speicher_mib = 0",
            "gpu 1: speicher_mib must be greater than 0",
        ),
        (
            "name = \"tief\"",
            "name = \"Tief\"",
            "profile name \"Tief\"",
        ),
    ] {
        abgelehnt(alt, neu, teil);
    }
    // Alle Fehler werden genannt, nicht nur der erste
    let mehrere = BEISPIEL
        .replace("slots = 1", "slots = 0")
        .replace("kontext = 32768", "kontext = 1");
    match Profile::aus_toml(&mehrere) {
        Err(ProfilFehler::Ungueltig(v)) => assert!(v.len() >= 2, "{v:?}"),
        a => panic!("{a:?}"),
    }
}

#[test]
fn routing_tabelle() {
    for (alt, neu, teil) in [
        (
            "standard_stufe = \"S2\"",
            "standard_stufe = \"S4\"",
            "routing.standard_stufe: stage S4",
        ),
        (
            "stufen = { S1 = \"tief\", S2 = \"tief\", S3 = \"tief\" }",
            "stufen = { S1 = \"tief\", S3 = \"tief\" }",
            "routing.standard_stufe S2 has no profile",
        ),
        (
            "stufen = { S1 = \"tief\", S2 = \"tief\", S3 = \"tief\" }",
            "stufen = { S1 = \"tief\", S2 = \"standard\", S3 = \"tief\" }",
            "routing.stufen.S2: profile \"standard\" does not exist",
        ),
        (
            "stufen = { S1 = \"tief\", S2 = \"tief\", S3 = \"tief\" }",
            "stufen = { S0 = \"tief\", S2 = \"tief\", S3 = \"tief\" }",
            "routing.stufen: stage S0",
        ),
        (
            "rollen = { coder = \"S2\", planer = \"S3\", reviewer = \"S3\" }",
            "rollen = { coder = \"S2\", Planer = \"S3\" }",
            "role \"Planer\"",
        ),
        (
            "rollen = { coder = \"S2\", planer = \"S3\", reviewer = \"S3\" }",
            "rollen = { coder = \"S5\" }",
            "routing.rollen.coder: unknown stage \"S5\"",
        ),
    ] {
        abgelehnt(alt, neu, teil);
    }
    // Stufe ohne Server im Profil
    let f = fehler_mit(
        "stufen = [\"S1\", \"S2\", \"S3\"]",
        "stufen = [\"S2\", \"S3\"]",
    );
    assert!(
        f.contains("routing.stufen.S1: profile tief has no server for S1"),
        "{f}"
    );
    // Rolle auf eine Stufe ohne Profil
    let ohne_s3 = BEISPIEL.replace(
        "stufen = { S1 = \"tief\", S2 = \"tief\", S3 = \"tief\" }",
        "stufen = { S1 = \"tief\", S2 = \"tief\" }",
    );
    let f = Profile::aus_toml(&ohne_s3)
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(
        f.contains("routing.rollen.planer: stage S3 has no profile"),
        "{f}"
    );
    // Ohne Rollen gültig
    let ohne_rollen = BEISPIEL.replace(
        "rollen = { coder = \"S2\", planer = \"S3\", reviewer = \"S3\" }",
        "",
    );
    assert!(Profile::aus_toml(&ohne_rollen)
        .expect("ohne rollen")
        .routing()
        .rollen
        .is_empty());
}

/// RM-2: Identität des laufenden Servers.
#[test]
fn rm2_identitaet_des_servers() {
    let p = beispiel();
    let k = &p.profil("tief").expect("tief").server[0];
    let richtig = ServerAngaben {
        modell_alias: "k1".into(),
        modell_pfad: "/opt/k1/modelle/qwen3-coder-30b-a3b-instruct-q4_k_m.gguf".into(),
        kontext_je_slot: 32_768,
        slots: 1,
        seed: None,
    };
    k.identitaet_pruefen(&richtig).expect("passt");
    let falsch = ServerAngaben {
        modell_alias: "llama-server".into(),
        modell_pfad: "/opt/k1/modelle/anderes.gguf".into(),
        kontext_je_slot: 16_384,
        slots: 2,
        seed: Some(1),
    };
    let f = k.identitaet_pruefen(&falsch).err().unwrap_or_default();
    for teil in [
        "model server http://127.0.0.1:8080 (llama.cpp) does not match profile server \"k1\"",
        "model alias \"llama-server\" instead of \"k1\"",
        "model path \"/opt/k1/modelle/anderes.gguf\" instead of",
        "context per slot 16384 instead of 32768",
        "2 slots instead of 1",
    ] {
        assert!(f.contains(teil), "{f}");
    }
    for a in [
        ServerAngaben {
            modell_alias: "K1".into(),
            ..richtig.clone()
        },
        ServerAngaben {
            modell_pfad: richtig.modell_pfad.to_uppercase(),
            ..richtig.clone()
        },
        ServerAngaben {
            kontext_je_slot: 65_536,
            ..richtig.clone()
        },
        ServerAngaben {
            slots: 0,
            ..richtig.clone()
        },
    ] {
        assert!(k.identitaet_pruefen(&a).is_err(), "{a:?}");
    }
}

/// `--ctx-size` ist Kontext je Slot mal Slots (llama.cpp `e21cdc1`: ohne `--kv-unified` teilt
/// der Server den Kontext auf die Slots auf).
#[test]
fn kontext_mal_slots() {
    let p = Profile::aus_toml(&BEISPIEL.replace("slots = 1", "slots = 2")).expect("2 Slots");
    let a = p.profil("tief").expect("tief").server[0]
        .argumente()
        .join(" ");
    assert!(a.contains("--ctx-size 65536 --parallel 2"), "{a}");
}

#[test]
fn doppelte_namen_ports_und_profile() {
    let server = |name: &str, port: u16, stufe: &str| {
        format!(
            "\n\n[[profil.server]]\nname = \"{name}\"\nstufen = [\"{stufe}\"]\nengine = \"llama.cpp\"\n\
             url = \"http://127.0.0.1:{port}\"\nmodell_alias = \"x\"\nmodell_datei = \"/m/x.gguf\"\n\
             modell_sha256 = \"{}\"\nkontext = 4096\nslots = 1\nvram_mib = [0, 0]",
            "a".repeat(64)
        )
    };
    let mit = |zusatz: &str| {
        let t = BEISPIEL.replace(
            "api_key_env = \"PROXY_MODELL_SCHLUESSEL\"",
            &format!("api_key_env = \"PROXY_MODELL_SCHLUESSEL\"{zusatz}"),
        );
        Profile::aus_toml(&t)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default()
    };
    let ohne_s1 = |f: String| f.replace("stage S1 served by two servers", "");
    let f = ohne_s1(mit(&server("k1", 8081, "S1")));
    assert!(f.contains("profile tief: server \"k1\" given twice"), "{f}");
    let f = ohne_s1(mit(&server("zwei", 8080, "S1")));
    assert!(
        f.contains("profile tief: port 8080 used by two servers"),
        "{f}"
    );
    let f = mit(&server("zwei", 8081, "S1"));
    assert!(f.contains("stage S1 served by two servers"), "{f}");
    assert!(
        !f.contains("given twice") && !f.contains("used by two"),
        "{f}"
    );
    // zweites Profil mit gleichem Namen; anderes Profil darf denselben Port nutzen
    let profil = |name: &str| {
        format!(
            "\n\n[[profil]]\nname = \"{name}\"{}",
            server("s", 8080, "S2")
        )
    };
    let f = mit(&profil("tief"));
    assert!(f.contains("profile \"tief\" given twice"), "{f}");
    assert!(
        mit(&profil("standard")).is_empty(),
        "{}",
        mit(&profil("standard"))
    );
}
