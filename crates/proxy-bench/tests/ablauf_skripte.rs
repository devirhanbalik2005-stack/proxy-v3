//! Gemeinsame Funktionen der Ablaufskripte (`bench/ablauf/k1_server.sh`): Prüfung der
//! llama-server-Argumente und Tokens aus dem Serverlog. Die Skripte laufen nur unter Linux.
#![cfg(target_os = "linux")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

fn ablauf() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/ablauf")
}

/// Ruft eine Funktion aus `k1_server.sh` in `bash` mit `set -euo pipefail` auf.
fn funktion(name: &str, args: &[&str]) -> Output {
    Command::new("bash")
        .arg("-c")
        .arg("set -euo pipefail; . \"$1\"; f=$2; shift 2; \"$f\" \"$@\"")
        .arg("bash")
        .arg(ablauf().join("k1_server.sh"))
        .arg(name)
        .args(args)
        .output()
        .expect("bash starten")
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn erlaubte_serverargumente() {
    let a = funktion(
        "k1_server_args_pruefen",
        &[
            "--fit",
            "off",
            "--n-gpu-layers",
            "99",
            "--split-mode",
            "layer",
            "--tensor-split",
            "1,1",
            "--temp",
            "0.7",
            "--no-webui-mcp-proxy",
            "--offline",
        ],
    );
    assert!(a.status.success(), "{}", text(&a.stdout));
    let leer = funktion("k1_server_args_pruefen", &[]);
    assert!(leer.status.success());
}

#[test]
fn festgeschriebene_konfiguration_k1_ist_erlaubt() {
    let toml = fs::read_to_string(ablauf().join("konfiguration/K1-qwen3-coder-30b.toml"))
        .expect("Konfiguration lesen");
    assert!(toml.contains("FESTGESCHRIEBEN"));
    let zeile = toml
        .lines()
        .find_map(|z| z.strip_prefix("server_args = \""))
        .and_then(|z| z.strip_suffix('"'))
        .expect("server_args");
    let args: Vec<&str> = zeile.split_whitespace().collect();
    assert!(args.contains(&"--tensor-split"));
    let a = funktion("k1_server_args_pruefen", &args);
    assert!(a.status.success(), "{}", text(&a.stdout));
    assert!(toml.contains("kontext = \"32768\""));
}

/// Claude Code wird nur dann fair mit Goose verglichen, wenn Modell, Server und Werkzeuge gleich sind.
#[test]
fn konfiguration_cc1_wie_k1() {
    let lesen = |datei: &str| {
        fs::read_to_string(ablauf().join("konfiguration").join(datei)).expect("Konfiguration lesen")
    };
    let (k1, cc1) = (
        lesen("K1-qwen3-coder-30b.toml"),
        lesen("CC1-qwen3-coder-30b.toml"),
    );
    let zeile = |toml: &str, name: &str| {
        toml.lines()
            .find(|z| z.starts_with(&format!("{name} = ")))
            .map(str::to_owned)
            .unwrap_or_else(|| panic!("{name} fehlt"))
    };
    for name in [
        "netz",
        "modell",
        "modell_sha256",
        "server_bin",
        "server_ld_path",
        "server_args",
        "kontext",
        "cargo_home",
        "pfad",
    ] {
        assert_eq!(zeile(&k1, name), zeile(&cc1, name));
    }
}

#[test]
fn gesperrte_serverargumente() {
    let selbst = [
        "-m",
        "--model=/x.gguf",
        "--host",
        "--port=9",
        "--alias",
        "-c",
        "--ctx-size=65536",
        "-np",
        "--parallel",
        "-s",
        "--seed=7",
        "--api-key",
        "--api-key-file",
    ];
    let werkzeuge = ["--tools", "--tools=all", "--webui", "--webui-mcp-proxy"];
    let download = [
        "-hf",
        "-hfr",
        "--hf-repo=user/modell:Q4_K_M",
        "-hfd",
        "-hfrd",
        "--hf-repo-draft",
        "-hff",
        "--hf-file",
        "-hfv",
        "-hfrv",
        "--hf-repo-v",
        "-hffv",
        "--hf-file-v",
        "-hft",
        "--hf-token=geheim",
        "-mu",
        "--model-url",
        "-dr",
        "--docker-repo",
        "-mmu",
        "--mmproj-url",
        "--models-dir",
        "--models-dir=/tmp",
        "--models-preset",
    ];
    for (liste, grund) in [
        (&selbst[..], "setzt das Skript selbst"),
        (&werkzeuge[..], "Werkzeuge oder Weboberfläche"),
        (&download[..], "Download oder Modellordner"),
    ] {
        for arg in liste {
            // auch hinter erlaubten Argumenten
            let a = funktion("k1_server_args_pruefen", &["--temp", "0.7", arg]);
            assert_eq!(a.status.code(), Some(1), "{arg} nicht abgelehnt");
            let meldung = text(&a.stdout);
            assert!(
                meldung.contains(arg) && meldung.contains(grund),
                "{arg}: {meldung}"
            );
        }
    }
}

/// Zeilen im Format von llama-server e21cdc1 (aus der Vorprüfung 4.D-6, gekürzt), mit Zeilen,
/// die ebenfalls „n_tokens“ oder „tokens“ enthalten und nicht zählen dürfen.
const SERVERLOG: &str = "\
slot launch_slot_: id  0 | task 0 | processing task, is_child = 0
slot update_slots: id  0 | task 0 | new prompt, n_ctx_slot = 32768, n_keep = 0, task.n_tokens = 4280
slot update_slots: id  0 | task 0 | n_tokens = 0, memory_seq_rm [0, end)
slot update_slots: id  0 | task 0 | prompt processing progress, n_tokens = 2048, batch.n_tokens = 2048, progress = 0.478505
srv  log_server_r: done request: POST /v1/chat/completions 127.0.0.1 200
slot print_timing: id  0 | task 0 |
prompt eval time =    7630.73 ms /  4280 tokens (    1.78 ms per token,   560.89 tokens per second)
       eval time =     881.26 ms /    98 tokens (    8.99 ms per token,   111.20 tokens per second)
      total time =    8511.99 ms /  4378 tokens
slot      release: id  0 | task 0 | stop processing: n_tokens = 4377, truncated = 0
slot update_slots: id  0 | task 101 | new prompt, n_ctx_slot = 32768, n_keep = 0, task.n_tokens = 4577
slot init_sampler: id  0 | task 101 | init sampler, took 0.75 ms, tokens: text = 4577, total = 4577
prompt eval time =     115.69 ms /   222 tokens (    0.52 ms per token,  1918.89 tokens per second)
       eval time =    1250.00 ms /   140 tokens (    8.93 ms per token,   112.00 tokens per second)
      total time =    1365.69 ms /   362 tokens
";

#[test]
fn tokens_aus_dem_serverlog() {
    let dir = tempfile::tempdir().expect("tempdir");
    let log = dir.path().join("server.log");
    let pfad = log.to_str().expect("utf-8");

    fs::write(&log, SERVERLOG).expect("write");
    let a = funktion("k1_server_tokens", &[pfad]);
    assert!(a.status.success());
    assert_eq!(text(&a.stdout), "8857 238\n");

    // Abgebrochene Anfrage (Agent beendet, keine Zeiten): Prompt zählt, Erzeugung nicht.
    let abgebrochen = format!(
        "{SERVERLOG}slot update_slots: id  0 | task 205 | new prompt, n_ctx_slot = 32768, n_keep = 0, task.n_tokens = 5000\n"
    );
    fs::write(&log, abgebrochen).expect("write");
    let b = funktion("k1_server_tokens", &[pfad]);
    assert_eq!(text(&b.stdout), "13857 238\n");

    // Vom Server abgelehnte Anfrage (Prompt länger als der Kontext, Vorprüfung 4.D-6 D01-3):
    // nicht verarbeitet, zählt nicht; die folgende, verarbeitete Anfrage zählt.
    let abgelehnt = format!(
        "{SERVERLOG}slot update_slots: id  0 | task 1119 | new prompt, n_ctx_slot = 32768, n_keep = 0, task.n_tokens = 42103
srv    send_error: task id = 1119, error: request (42103 tokens) exceeds the available context size (32768 tokens), try increasing it
srv          stop: cancel task, id_task = 1119
slot update_slots: id  0 | task 1128 | new prompt, n_ctx_slot = 32768, n_keep = 0, task.n_tokens = 31451
       eval time =     100.00 ms /    10 tokens (   10.00 ms per token,   100.00 tokens per second)
"
    );
    fs::write(&log, abgelehnt).expect("write");
    let d = funktion("k1_server_tokens", &[pfad]);
    assert_eq!(text(&d.stdout), "40308 248\n");

    // Ohne Anfrage (Server nicht bereit): keine Ausgabe, der Wert bleibt leer.
    fs::write(
        &log,
        "main: loading model\nsrv  load_model: failed to load model\n",
    )
    .expect("write");
    let c = funktion("k1_server_tokens", &[pfad]);
    assert!(c.status.success());
    assert_eq!(text(&c.stdout), "");
}
