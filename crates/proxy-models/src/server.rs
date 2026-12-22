//! Ein Modellserver eines Profils: Adresse (nur Loopback), Modell, Kontext, Slots, VRAM-Bedarf
//! und Optionen für `llama-server` (Allowlist), dazu die Identitätsprüfung gegen die Angaben,
//! die der laufende Server meldet (AP 4.G, D-G4).

/// Engines, die ein Profil im Format 1 nennen darf. Weitere Engines (AP 5) brauchen ein neues
/// Format mit eigener Identitätsprüfung.
pub const ENGINES: &[&str] = &["llama.cpp"];

/// Optionen von `llama-server`, die der Proxy aus dem Profil selbst setzt und die deshalb nicht
/// in `server_args` stehen dürfen. Der API-Schlüssel steht nie auf der Befehlszeile.
const VOM_PROFIL: &[&str] = &[
    "-m",
    "--model",
    "--host",
    "--port",
    "-a",
    "--alias",
    "-c",
    "--ctx-size",
    "-np",
    "--parallel",
    "--api-key",
    "--api-key-file",
    "--no-webui",
    "--webui",
    "-kvu",
    "--kv-unified",
    "-no-kvu",
    "--no-kv-unified",
];

/// Allowlist für `server_args` (Namen und Kurzformen aus `common/arg.cpp`, llama.cpp `e21cdc1`)
/// und ob die Option einen Wert nimmt. Alles andere ist verboten, darunter jede Option, die
/// etwas herunterlädt (`-hf`, `--model-url`, `--docker-repo`), Werkzeuge oder eine Weboberfläche
/// einschaltet oder Pfade nennt.
const ERLAUBT: &[(&[&str], bool)] = &[
    (&["--fit", "-fit"], true),
    (&["--n-gpu-layers", "--gpu-layers", "-ngl"], true),
    (&["--split-mode", "-sm"], true),
    (&["--tensor-split", "-ts"], true),
    (&["--main-gpu", "-mg"], true),
    (&["--device", "-dev"], true),
    (&["--n-cpu-moe", "-ncmoe"], true),
    (&["--flash-attn", "-fa"], true),
    (&["--cache-type-k", "-ctk"], true),
    (&["--cache-type-v", "-ctv"], true),
    (&["--threads", "-t"], true),
    (&["--batch-size", "-b"], true),
    (&["--ubatch-size", "-ub"], true),
    (&["--temp", "--temperature"], true),
    (&["--top-k"], true),
    (&["--top-p"], true),
    (&["--min-p"], true),
    (&["--repeat-penalty"], true),
    (&["--seed", "-s"], true),
    (&["--jinja"], false),
    (&["--no-mmap"], false),
];

/// Größte Länge eines Optionswerts.
const MAX_WERT: usize = 32;

/// Adresse eines Modellservers: nur `127.0.0.1` oder `::1`, nur `http`, kein Name, kein Pfad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Adresse {
    pub v6: bool,
    pub port: u16,
}

impl Adresse {
    /// Liest `http://127.0.0.1:<port>` oder `http://[::1]:<port>` (ein `/` am Ende ist erlaubt).
    pub fn lesen(url: &str) -> Result<Self, String> {
        let fehler = || {
            format!(
                "url {url:?}: only http://127.0.0.1:<port> or http://[::1]:<port> \
                 (loopback address, no host name, no path)"
            )
        };
        let rest = url.strip_prefix("http://").ok_or_else(fehler)?;
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        let (v6, port) = if let Some(p) = rest.strip_prefix("[::1]:") {
            (true, p)
        } else if let Some(p) = rest.strip_prefix("127.0.0.1:") {
            (false, p)
        } else {
            return Err(fehler());
        };
        if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
            return Err(fehler());
        }
        match port.parse::<u16>() {
            Ok(p) if p > 0 => Ok(Adresse { v6, port: p }),
            _ => Err(fehler()),
        }
    }

    /// `127.0.0.1` oder `::1`.
    pub fn host(&self) -> &'static str {
        if self.v6 {
            "::1"
        } else {
            "127.0.0.1"
        }
    }

    /// `http://127.0.0.1:<port>` oder `http://[::1]:<port>`, ohne `/` am Ende.
    pub fn basis_url(&self) -> String {
        if self.v6 {
            format!("http://[::1]:{}", self.port)
        } else {
            format!("http://127.0.0.1:{}", self.port)
        }
    }
}

/// Ein Modellserver eines Profils (geprüft, siehe [`crate::Profile::aus_toml`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    /// Stufen, die dieser Server bedient (je Profil höchstens ein Server je Stufe).
    pub stufen: Vec<crate::Stufe>,
    pub engine: String,
    pub adresse: Adresse,
    pub modell_alias: String,
    /// Pfad der Modelldatei, wie der Server ihn meldet (`model_path` in `/props`).
    pub modell_datei: String,
    pub modell_sha256: String,
    /// Kontext je Slot in Tokens.
    pub kontext: u32,
    pub slots: u32,
    /// Eingetragener VRAM-Bedarf je GPU in MiB (Index = Nummer der GPU).
    pub vram_mib: Vec<u32>,
    pub server_programm: Option<String>,
    pub server_args: Vec<String>,
    /// Name der Umgebungsvariablen mit dem API-Schlüssel des Servers (Wert nie im Profil).
    pub api_key_env: Option<String>,
}

/// Was ein laufender Server über sich meldet (`llama-server` `/props`: `model_alias`,
/// `model_path`, `default_generation_settings.n_ctx`, `total_slots`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerAngaben {
    pub modell_alias: String,
    pub modell_pfad: String,
    pub kontext_je_slot: u64,
    pub slots: u64,
    /// Startwert der Zufallsauswahl (`default_generation_settings.params.seed`). Nur gemeldet, das
    /// Profil kennt keinen: Den Seed der Messung prüft ihr Ablauf (`bench/k2/k2_block.ps1`).
    pub seed: Option<u64>,
}

impl Server {
    /// Argumente für `llama-server` ohne Programmname: zuerst die aus dem Profil gesetzten
    /// (`-m`, `--host`, `--port`, `--alias`, `--ctx-size` = Kontext × Slots, `--parallel`,
    /// `--no-webui`), danach `server_args`. Den API-Schlüssel liest der Server aus
    /// `LLAMA_API_KEY`; er steht nie auf der Befehlszeile.
    pub fn argumente(&self) -> Vec<String> {
        let mut a: Vec<String> = [
            "-m",
            &self.modell_datei,
            "--host",
            self.adresse.host(),
            "--port",
            &self.adresse.port.to_string(),
            "--alias",
            &self.modell_alias,
            "--ctx-size",
            &(u64::from(self.kontext) * u64::from(self.slots)).to_string(),
            "--parallel",
            &self.slots.to_string(),
            "--no-webui",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        a.extend(self.server_args.iter().cloned());
        a
    }

    /// Vergleicht die Angaben des laufenden Servers mit dem Profil. Jede Abweichung wird
    /// genannt; ohne Übereinstimmung in allen vier Punkten kein Zug (RM-2 des Plans 4.G).
    pub fn identitaet_pruefen(&self, a: &ServerAngaben) -> Result<(), String> {
        let mut abw = Vec::new();
        if a.modell_alias != self.modell_alias {
            abw.push(format!(
                "model alias {:?} instead of {:?}",
                a.modell_alias, self.modell_alias
            ));
        }
        if a.modell_pfad != self.modell_datei {
            abw.push(format!(
                "model path {:?} instead of {:?}",
                a.modell_pfad, self.modell_datei
            ));
        }
        if a.kontext_je_slot != u64::from(self.kontext) {
            abw.push(format!(
                "context per slot {} instead of {}",
                a.kontext_je_slot, self.kontext
            ));
        }
        if a.slots != u64::from(self.slots) {
            abw.push(format!("{} slots instead of {}", a.slots, self.slots));
        }
        if abw.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "model server {} ({}) does not match profile server {:?}: {}",
                self.adresse.basis_url(),
                self.engine,
                self.name,
                abw.join(", ")
            ))
        }
    }
}

/// Prüft `server_args` gegen die Allowlist: jede Option höchstens einmal, Werte nur aus
/// `[A-Za-z0-9.,:_+-]`, höchstens 32 Zeichen, kein Wert, der wie eine Option aussieht.
pub(crate) fn args_pruefen(args: &[String]) -> Result<(), String> {
    let mut gesehen: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let name = args[i].as_str();
        if VOM_PROFIL.contains(&name) {
            return Err(format!(
                "server_args: {name} is set from the profile and must not be given"
            ));
        }
        let Some((namen, mit_wert)) = ERLAUBT.iter().find(|(n, _)| n.contains(&name)) else {
            return Err(format!("server_args: option {name:?} is not allowed"));
        };
        let haupt = namen[0];
        if gesehen.contains(&haupt) {
            return Err(format!("server_args: {haupt} given twice"));
        }
        gesehen.push(haupt);
        if *mit_wert {
            let Some(w) = args.get(i + 1) else {
                return Err(format!("server_args: {name} needs a value"));
            };
            wert_pruefen(name, w)?;
            i += 2;
        } else {
            i += 1;
        }
    }
    Ok(())
}

fn wert_pruefen(name: &str, w: &str) -> Result<(), String> {
    let zeichen_ok = w
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b".,:_+-".contains(&b));
    let wie_option = w.starts_with('-') && !w.as_bytes().get(1).is_some_and(u8::is_ascii_digit);
    if w.is_empty() || w.len() > MAX_WERT || !zeichen_ok || wie_option {
        return Err(format!(
            "server_args: value {w:?} of {name} is not allowed \
             (letters, digits and . , : _ + - only, at most {MAX_WERT} characters, no path)"
        ));
    }
    Ok(())
}

/// Absoluter lokaler Pfad (`C:\…`, `C:/…` oder `/…`): kein UNC- oder Gerätepfad, kein `.` oder
/// `..`, keine Steuerzeichen.
pub(crate) fn lokaler_pfad(feld: &str, p: &str) -> Result<(), String> {
    let b = p.as_bytes();
    if p.is_empty() || p.len() > 1024 || p.chars().any(char::is_control) {
        return Err(format!(
            "{feld}: path {p:?} is empty, too long or has control characters"
        ));
    }
    if p.starts_with("\\\\") || p.starts_with("//") {
        return Err(format!(
            "{feld}: {p:?} is a UNC or device path; only local paths are allowed"
        ));
    }
    let windows = b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/');
    if !windows && !p.starts_with('/') {
        return Err(format!("{feld}: {p:?} is not an absolute local path"));
    }
    if p.split(['/', '\\']).any(|t| t == "." || t == "..") {
        return Err(format!("{feld}: {p:?} must not contain . or .. components"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn adresse_nur_loopback() {
        assert_eq!(
            Adresse::lesen("http://127.0.0.1:8080"),
            Ok(Adresse {
                v6: false,
                port: 8080
            })
        );
        assert_eq!(
            Adresse::lesen("http://[::1]:9/"),
            Ok(Adresse { v6: true, port: 9 })
        );
        for u in [
            "http://localhost:8080",
            "http://127.0.0.2:8080",
            "http://0.0.0.0:8080",
            "http://192.168.1.5:8080",
            "http://[::]:8080",
            "http://[::2]:8080",
            "https://127.0.0.1:8080",
            "http://127.0.0.1",
            "http://127.0.0.1:",
            "http://127.0.0.1:0",
            "http://127.0.0.1:65536",
            "http://127.0.0.1:080a",
            "http://127.0.0.1:8080/v1",
            "http://127.0.0.1:8080?x=1",
            "http://user@127.0.0.1:8080",
            "http://127.0.0.1@evil.example:8080",
            "http://127.0.0.1:8080@evil.example",
            "HTTP://127.0.0.1:8080",
            " http://127.0.0.1:8080",
            "http://127.0.0.1:+8080",
        ] {
            assert!(Adresse::lesen(u).is_err(), "{u}");
        }
        assert_eq!(Adresse { v6: true, port: 1 }.basis_url(), "http://[::1]:1");
        assert_eq!(Adresse { v6: false, port: 8 }.host(), "127.0.0.1");
    }

    #[test]
    fn args_allowlist() {
        // K1-Konfiguration (bench/ablauf/konfiguration/K1-qwen3-coder-30b.toml)
        args_pruefen(&args(
            "--fit off --n-gpu-layers 99 --split-mode layer --tensor-split 1,1 --temp 0.7 \
             --top-p 0.8 --top-k 20 --min-p 0 --repeat-penalty 1.05",
        ))
        .expect("K1");
        args_pruefen(&args("--jinja -fa on --seed -1 --device CUDA0,CUDA1")).expect("ok");
        for (a, teil) in [
            ("-hf unsloth/x", "not allowed"),
            ("--model-url http://x", "not allowed"),
            ("--docker-repo x", "not allowed"),
            ("--models-dir C:\\m", "not allowed"),
            ("--tools all", "not allowed"),
            ("--webui-mcp-proxy", "not allowed"),
            ("--webui", "set from the profile"),
            ("--host 0.0.0.0", "set from the profile"),
            ("--port 1", "set from the profile"),
            ("-c 65536", "set from the profile"),
            ("--parallel 4", "set from the profile"),
            ("--api-key geheim", "set from the profile"),
            ("--kv-unified", "set from the profile"),
            ("--temp", "needs a value"),
            ("--temp 0.7 --temperature 0.8", "given twice"),
            ("--device C:\\x", "not allowed"),
            ("--device ../x", "not allowed"),
            ("--threads --jinja", "not allowed"),
            ("--temp=0.7", "not allowed"),
            (
                "--tensor-split 1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1",
                "not allowed",
            ),
            ("--device a b", "not allowed"),
        ] {
            let f = args_pruefen(&args(a)).err().unwrap_or_default();
            assert!(f.contains(teil), "{a}: {f}");
        }
    }

    #[test]
    fn pfade() {
        for p in ["C:\\m\\a.gguf", "e:/K1/a.gguf", "/opt/k1/modelle/a.gguf"] {
            lokaler_pfad("modell_datei", p).expect(p);
        }
        for p in [
            "",
            "a.gguf",
            "modelle/a.gguf",
            "C:a.gguf",
            "\\\\server\\share\\a.gguf",
            "\\\\?\\C:\\a.gguf",
            "//server/share/a.gguf",
            "/opt/../etc/a",
            "C:\\m\\.\\a.gguf",
            "/opt/a\nb",
        ] {
            assert!(lokaler_pfad("modell_datei", p).is_err(), "{p:?}");
        }
    }
}
