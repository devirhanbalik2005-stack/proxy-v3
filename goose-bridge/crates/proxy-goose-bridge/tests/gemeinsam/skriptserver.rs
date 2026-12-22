//! Skript-Server für die Modelltests (AP 4.G): beantwortet `/props` und `/v1/chat/completions`
//! wie ein llama.cpp-Server, nach einem festen Skript. **Kein Modell**: die Antworten stehen im
//! Skript, Aussagen über Leistung folgen daraus keine. Nur Loopback (`127.0.0.1`, Port vom
//! Betriebssystem).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Wie `/props` antwortet.
#[derive(Clone, Debug)]
pub enum Props {
    /// Status und Text.
    Antwort(u16, String),
    /// Kopf mit Status 200, dann ohne Ende Daten (größer als jede Grenze).
    Endlos,
    /// Kopf mit Status 200, dann keine Daten mehr (Server hängt).
    Stumm,
    /// Kopf mit Status 200, dann alle 50 ms ein Byte, ohne Ende (jede Lesepause kurz).
    Tropfen,
    /// Erst nach dieser Zeit eine Antwort (Server hängt vor dem Kopf).
    Spaet(Duration),
}

/// Wie `/v1/chat/completions` antwortet.
#[derive(Clone, Debug)]
pub struct Chat {
    /// Status; bei 200 ein SSE-Strom mit `text` (oder dem Werkzeugaufruf) und Verbrauch.
    pub status: u16,
    pub text: String,
    /// Statt Text ein Werkzeugaufruf (Name, Argumente), wie ein Modell mit `tool_calls`.
    pub werkzeug: Option<(String, Value)>,
    /// AP 4.K-a: Text vor dem Werkzeugaufruf, in derselben Antwort.
    pub vorspann: Option<String>,
    pub eingabe_tokens: i64,
    pub ausgabe_tokens: i64,
    /// Wartezeit vor der Antwort (hält den Slot belegt).
    pub verzoegerung: Duration,
}

impl Default for Chat {
    fn default() -> Self {
        Chat {
            status: 200,
            text: "fertig".into(),
            werkzeug: None,
            vorspann: None,
            eingabe_tokens: 42,
            ausgabe_tokens: 7,
            verzoegerung: Duration::ZERO,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Skript {
    pub props: Props,
    /// Antwort auf Chat-Anfragen, wenn `folge` leer ist.
    pub chat: Chat,
    /// Antworten der nächsten Chat-Anfragen, der Reihe nach (danach wieder `chat`).
    pub folge: VecDeque<Chat>,
    /// AP 4.I-b, I-V12: Antworten je Strang: enthält die Anfrage die Marke (etwa
    /// `(step task wf.schritt-s1)`), kommt die Antwort aus dieser Folge (leer: `chat`), nie aus
    /// `folge`. So bekommen gleichzeitige Züge ihre Antworten in fester Reihenfolge.
    pub je: Vec<(String, VecDeque<Chat>)>,
    /// Nur Anfragen mit `Authorization: Bearer <schluessel>`, sonst 401 (wie `--api-key`).
    pub schluessel: Option<String>,
}

/// Eine empfangene Anfrage.
#[derive(Clone, Debug)]
pub struct Empfangen {
    pub methode: String,
    pub pfad: String,
    /// Kopfzeilen, Namen klein geschrieben.
    pub kopf: Vec<(String, String)>,
    pub koerper: String,
}

impl Empfangen {
    pub fn kopfwert(&self, name: &str) -> Option<&str> {
        self.kopf
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, w)| w.as_str())
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.koerper).unwrap_or(Value::Null)
    }
}

pub struct Skriptserver {
    pub port: u16,
    pub skript: Arc<Mutex<Skript>>,
    pub empfangen: Arc<Mutex<Vec<Empfangen>>>,
    laufend: Arc<AtomicUsize>,
    hoechstens: Arc<AtomicUsize>,
}

/// `/props` wie llama.cpp (`e21cdc1`): nur die Felder, die der Proxy liest, und ein paar andere.
pub fn props_json(alias: &str, pfad: &str, n_ctx: u64, slots: u64) -> String {
    json!({
        "default_generation_settings": { "n_ctx": n_ctx, "params": { "seed": 1, "temperature": 0.7 } },
        "total_slots": slots,
        "model_alias": alias,
        "model_path": pfad,
        "build_info": "skript-server, kein Modell",
    })
    .to_string()
}

impl Skriptserver {
    pub async fn starten(skript: Skript) -> Skriptserver {
        Self::starten_auf(0, skript).await
    }

    /// Auf einem festen Port von `127.0.0.1` (0: ein freier).
    pub async fn starten_auf(port: u16, skript: Skript) -> Skriptserver {
        let hoerer = TcpListener::bind(("127.0.0.1", port)).await.expect("bind");
        let port = hoerer.local_addr().expect("adresse").port();
        let skript = Arc::new(Mutex::new(skript));
        let empfangen = Arc::new(Mutex::new(Vec::new()));
        let laufend = Arc::new(AtomicUsize::new(0));
        let hoechstens = Arc::new(AtomicUsize::new(0));
        let (s, e, l, h) = (
            Arc::clone(&skript),
            Arc::clone(&empfangen),
            Arc::clone(&laufend),
            Arc::clone(&hoechstens),
        );
        tokio::spawn(async move {
            while let Ok((verbindung, _)) = hoerer.accept().await {
                let (s, e, l, h) = (
                    Arc::clone(&s),
                    Arc::clone(&e),
                    Arc::clone(&l),
                    Arc::clone(&h),
                );
                tokio::spawn(async move {
                    let _ = bedienen(verbindung, s, e, l, h).await;
                });
            }
        });
        Skriptserver {
            port,
            skript,
            empfangen,
            laufend,
            hoechstens,
        }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn empfangen(&self) -> Vec<Empfangen> {
        self.empfangen.lock().expect("liste").clone()
    }

    /// Höchste Zahl gleichzeitig laufender Chat-Anfragen.
    pub fn hoechstens_gleichzeitig(&self) -> usize {
        self.hoechstens.load(Ordering::SeqCst)
    }

    pub fn aendern(&self, f: impl FnOnce(&mut Skript)) {
        f(&mut self.skript.lock().expect("skript"));
    }
}

async fn lesen(v: &mut TcpStream) -> std::io::Result<Option<Empfangen>> {
    let mut puffer = Vec::new();
    let mut teil = [0u8; 4096];
    let ende = loop {
        if let Some(i) = puffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        let n = v.read(&mut teil).await?;
        if n == 0 {
            return Ok(None);
        }
        puffer.extend_from_slice(&teil[..n]);
    };
    let kopf = String::from_utf8_lossy(&puffer[..ende]).into_owned();
    let mut zeilen = kopf.split("\r\n");
    let erste = zeilen.next().unwrap_or_default();
    let mut teile = erste.split(' ');
    let methode = teile.next().unwrap_or_default().to_owned();
    let pfad = teile.next().unwrap_or_default().to_owned();
    let kopf: Vec<(String, String)> = zeilen
        .filter_map(|z| z.split_once(':'))
        .map(|(n, w)| (n.trim().to_ascii_lowercase(), w.trim().to_owned()))
        .collect();
    let laenge: usize = kopf
        .iter()
        .find(|(n, _)| n == "content-length")
        .and_then(|(_, w)| w.parse().ok())
        .unwrap_or(0);
    let mut koerper = puffer[ende + 4..].to_vec();
    while koerper.len() < laenge {
        let n = v.read(&mut teil).await?;
        if n == 0 {
            break;
        }
        koerper.extend_from_slice(&teil[..n]);
    }
    Ok(Some(Empfangen {
        methode,
        pfad,
        kopf,
        koerper: String::from_utf8_lossy(&koerper).into_owned(),
    }))
}

fn grund(status: u16) -> &'static str {
    match status {
        200 => "OK",
        401 => "Unauthorized",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Status",
    }
}

async fn antworten(v: &mut TcpStream, status: u16, art: &str, text: &str) -> std::io::Result<()> {
    let kopf = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {art}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        grund(status),
        text.len()
    );
    v.write_all(kopf.as_bytes()).await?;
    v.write_all(text.as_bytes()).await?;
    v.flush().await
}

async fn bedienen(
    mut v: TcpStream,
    skript: Arc<Mutex<Skript>>,
    empfangen: Arc<Mutex<Vec<Empfangen>>>,
    laufend: Arc<AtomicUsize>,
    hoechstens: Arc<AtomicUsize>,
) -> std::io::Result<()> {
    let Some(a) = lesen(&mut v).await? else {
        return Ok(());
    };
    let (s, chat) = {
        let mut s = skript.lock().expect("skript");
        let chat = if a.pfad == "/v1/chat/completions" {
            let standard = s.chat.clone();
            match s
                .je
                .iter_mut()
                .find(|(marke, _)| a.koerper.contains(marke.as_str()))
            {
                Some((_, f)) => f.pop_front().unwrap_or(standard),
                None => s.folge.pop_front().unwrap_or(standard),
            }
        } else {
            s.chat.clone()
        };
        (s.clone(), chat)
    };
    empfangen.lock().expect("liste").push(a.clone());
    if let Some(k) = &s.schluessel {
        if a.kopfwert("authorization") != Some(&format!("Bearer {k}")) {
            return antworten(
                &mut v,
                401,
                "application/json",
                r#"{"error":{"code":401,"message":"Invalid API Key","type":"authentication_error"}}"#,
            )
            .await;
        }
    }
    match (a.methode.as_str(), a.pfad.as_str()) {
        ("GET", "/props") => match s.props {
            Props::Antwort(status, text) => {
                antworten(&mut v, status, "application/json", &text).await
            }
            Props::Spaet(d) => {
                tokio::time::sleep(d).await;
                antworten(&mut v, 200, "application/json", "{}").await
            }
            Props::Endlos => {
                v.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n[",
                )
                .await?;
                let block = vec![b' '; 64 * 1024];
                loop {
                    v.write_all(&block).await?;
                }
            }
            Props::Tropfen => {
                v.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n",
                )
                .await?;
                loop {
                    v.write_all(b" ").await?;
                    v.flush().await?;
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
            Props::Stumm => {
                v.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 10\r\nConnection: close\r\n\r\n{",
                )
                .await?;
                v.flush().await?;
                tokio::time::sleep(Duration::from_secs(3600)).await;
                Ok(())
            }
        },
        ("POST", "/v1/chat/completions") => {
            let jetzt = laufend.fetch_add(1, Ordering::SeqCst) + 1;
            hoechstens.fetch_max(jetzt, Ordering::SeqCst);
            tokio::time::sleep(chat.verzoegerung).await;
            let r = if chat.status == 200 {
                let modell = a.json()["model"].as_str().unwrap_or("?").to_owned();
                let stueck = |delta: Value, ende: Value| {
                    json!({
                        "id": "skript-1",
                        "object": "chat.completion.chunk",
                        "created": 1,
                        "model": modell,
                        "choices": [{ "index": 0, "delta": delta, "finish_reason": ende }],
                    })
                };
                let verbrauch = json!({
                    "id": "skript-1",
                    "object": "chat.completion.chunk",
                    "created": 1,
                    "model": modell,
                    "choices": [],
                    "usage": {
                        "prompt_tokens": chat.eingabe_tokens,
                        "completion_tokens": chat.ausgabe_tokens,
                        "total_tokens": chat.eingabe_tokens + chat.ausgabe_tokens,
                    },
                });
                let (inhalt, ende) = match &chat.werkzeug {
                    None => (json!({"role": "assistant", "content": chat.text}), "stop"),
                    Some((name, argumente)) => (
                        json!({"role": "assistant", "content": null, "tool_calls": [{
                            "index": 0,
                            "id": format!("skript-aufruf-{}", empfangen.lock().expect("liste").len()),
                            "type": "function",
                            "function": { "name": name, "arguments": argumente.to_string() },
                        }]}),
                        "tool_calls",
                    ),
                };
                let vor = chat.vorspann.as_ref().map_or_else(String::new, |t| {
                    let delta = json!({"role": "assistant", "content": t});
                    format!("data: {}\n\n", stueck(delta, Value::Null))
                });
                let text = format!(
                    "{vor}data: {}\n\ndata: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                    stueck(inhalt, Value::Null),
                    stueck(json!({}), json!(ende)),
                    verbrauch
                );
                antworten(&mut v, 200, "text/event-stream", &text).await
            } else {
                antworten(
                    &mut v,
                    chat.status,
                    "application/json",
                    r#"{"error":{"message":"skript: Fehler"}}"#,
                )
                .await
            };
            laufend.fetch_sub(1, Ordering::SeqCst);
            r
        }
        _ => antworten(&mut v, 404, "text/plain", "not found").await,
    }
}
