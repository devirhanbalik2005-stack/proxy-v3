//! Hilfen für den Ablauf K1 (AP 4.D-5/4.D-6): Auftrag lesen, Ausgabe eines Agentenlaufs
//! (Goose `--output-format json` oder `stream-json`, Claude Code `stream-json`) auswerten, Antwortschlüssel prüfen und
//! Protokollsätze bilden. Nur Dateien und Texte; gestartet wird hier nichts.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::paket::{Paket, PruefArt};
use crate::protokoll::{Ergebnis, Satz};

/// Der sichtbare Auftrag einer Aufgabe.
pub fn auftrag<'a>(paket: &'a Paket, id: &str) -> Option<&'a str> {
    paket.aufgaben.get(id).map(|a| a.auftrag.as_str())
}

/// Was aus der Ausgabe eines Agentenlaufs gelesen werden kann. Fehlende Werte bleiben `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaufAusgabe {
    /// `completed` oder `error`; `None`, wenn der Lauf vor der Zusammenfassung endete.
    pub status: Option<String>,
    pub tokens_ein: Option<u64>,
    pub tokens_aus: Option<u64>,
    /// Zahl der Antworten des Modells: Nachrichten mit Rolle `assistant` und mindestens einem
    /// Inhalt, den das Modell erzeugt (Text, Werkzeugaufruf, Denken, Bild, Dokument); Meldungen von
    /// Goose selbst (`systemNotification`, `error`) zählen nicht. Teilstücke derselben Nachricht
    /// (`stream-json`) zählen einmal.
    pub antworten: u64,
    /// Texte der Modellantworten in ihrer Reihenfolge.
    pub texte: Vec<String>,
    /// Fehlermeldungen des Laufs (Inhalte vom Typ `error`, Ereignis `error`).
    pub fehler: Vec<String>,
    /// Kennung der letzten Antwort, um Teilstücke (`stream-json`) zusammenzuführen.
    letzte_id: Option<String>,
}

impl LaufAusgabe {
    /// Letzte Modellantwort mit Text.
    pub fn letzte_antwort(&self) -> Option<&str> {
        self.texte
            .iter()
            .rev()
            .find(|t| !t.trim().is_empty())
            .map(String::as_str)
    }
}

/// Inhaltsarten, die das Modell erzeugt (Goose `MessageContentBlock`, Upstream 9cb35ed).
const MODELL_INHALTE: [&str; 6] = [
    "text",
    "toolRequest",
    "thinking",
    "redactedThinking",
    "image",
    "document",
];

fn nachricht(m: &Value, aus: &mut LaufAusgabe) {
    let rolle = m.get("role").and_then(Value::as_str).unwrap_or_default();
    if !rolle.eq_ignore_ascii_case("assistant") {
        aus.letzte_id = None;
        return;
    }
    let inhalte: Vec<&Value> = m
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let art = |c: &Value| c.get("type").and_then(Value::as_str).map(str::to_owned);
    for c in &inhalte {
        if art(c).as_deref() == Some("error") {
            let text = c.get("message").and_then(Value::as_str).unwrap_or_default();
            aus.fehler.push(text.to_owned());
        }
    }
    let text: String = inhalte
        .iter()
        .filter(|c| art(c).as_deref() == Some("text"))
        .filter_map(|c| c.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    let id = m.get("id").and_then(Value::as_str).map(str::to_owned);
    if id.is_some() && id == aus.letzte_id {
        // Teilstück derselben Nachricht: Text ohne Trenner anhängen (wie Goose selbst).
        if let Some(letzter) = aus.texte.last_mut() {
            letzter.push_str(&text);
        }
        return;
    }
    let vom_modell = |c: &&Value| art(c).is_some_and(|a| MODELL_INHALTE.contains(&a.as_str()));
    if !inhalte.iter().any(vom_modell) {
        aus.letzte_id = None;
        return;
    }
    aus.letzte_id = id;
    aus.antworten += 1;
    aus.texte.push(text);
}

fn zahl(v: &Value, name: &str) -> Option<u64> {
    v.get(name).and_then(Value::as_u64)
}

/// Eine Zeile `assistant` von Claude Code (`--output-format stream-json`): je Inhaltsblock eine
/// Zeile, Blöcke derselben Antwort tragen dieselbe `message.id`. Antworten von Unteragenten
/// (`parent_tool_use_id`) zählen als Antwort des Modells, ihr Text gilt aber nicht als Meldung des
/// Agenten. Meldungen des Programms selbst (Modell `<synthetic>`) sind keine Antworten.
fn claude_nachricht(v: &Value, aus: &mut LaufAusgabe) {
    let Some(m) = v.get("message") else { return };
    let inhalte: Vec<&Value> = m
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let text: String = inhalte
        .iter()
        .filter(|c| c.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|c| c.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    if m.get("model").and_then(Value::as_str) == Some("<synthetic>") {
        aus.letzte_id = None;
        aus.fehler.push(text);
        return;
    }
    if inhalte.is_empty() {
        return;
    }
    let unteragent = v.get("parent_tool_use_id").is_some_and(|p| !p.is_null());
    let text = if unteragent { String::new() } else { text };
    let id = m.get("id").and_then(Value::as_str).map(str::to_owned);
    if id.is_some() && id == aus.letzte_id {
        if let Some(letzter) = aus.texte.last_mut() {
            if !letzter.is_empty() && !text.is_empty() {
                letzter.push('\n');
            }
            letzter.push_str(&text);
        }
        return;
    }
    aus.letzte_id = id;
    aus.antworten += 1;
    aus.texte.push(text);
}

/// Die Zeile `result` am Ende eines Claude-Code-Laufs. Tokens: Summe über den Lauf, die Eingabe
/// einschließlich der Teile aus dem Zwischenspeicher (so zählen auch Goose und der Server).
fn claude_ergebnis(v: &Value, aus: &mut LaufAusgabe) {
    let fehler = v.get("is_error").and_then(Value::as_bool).unwrap_or(false);
    aus.status = Some(if fehler { "error" } else { "completed" }.into());
    if fehler {
        let grund = ["result", "terminal_reason", "subtype"]
            .iter()
            .find_map(|n| v.get(*n).and_then(Value::as_str).filter(|t| !t.is_empty()));
        aus.fehler.push(grund.unwrap_or_default().to_owned());
    }
    if let Some(u) = v.get("usage") {
        let ein = [
            "input_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
        ]
        .iter()
        .filter_map(|n| zahl(u, n))
        .reduce(|a, b| a + b);
        // Nach `--resume` meldet jeder Teil nur seine eigenen Tokens.
        aus.tokens_ein = ein.map(|n| n + aus.tokens_ein.unwrap_or(0));
        aus.tokens_aus = zahl(u, "output_tokens").map(|n| n + aus.tokens_aus.unwrap_or(0));
    }
}

/// Liest die Ausgabe eines Agentenlaufs von Goose oder Claude Code: ein JSON-Objekt (`--output-format json`) oder
/// JSON-Zeilen (`stream-json`). Zeilen, die kein JSON sind (z. B. das Startbanner von Goose auf
/// stdout), werden übergangen.
pub fn ausgabe_lesen(text: &str) -> LaufAusgabe {
    let mut aus = LaufAusgabe::default();
    // `json`: das Objekt beginnt am Anfang oder, nach dem Banner, am Anfang einer Zeile.
    let nach_banner = text.find("\n{").map(|i| &text[i + 1..]);
    for kandidat in std::iter::once(text).chain(nach_banner) {
        let Ok(v) = serde_json::from_str::<Value>(kandidat) else {
            continue;
        };
        if let Some(ms) = v.get("messages").and_then(Value::as_array) {
            for m in ms {
                nachricht(m, &mut aus);
            }
            if let Some(md) = v.get("metadata") {
                aus.status = md.get("status").and_then(Value::as_str).map(str::to_owned);
                aus.tokens_ein = zahl(md, "input_tokens");
                aus.tokens_aus = zahl(md, "output_tokens");
            }
            return aus;
        }
    }
    for zeile in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(zeile) else {
            continue;
        };
        match v.get("type").and_then(Value::as_str) {
            Some("message") => {
                if let Some(m) = v.get("message") {
                    nachricht(m, &mut aus);
                }
            }
            Some("complete") => {
                aus.status = Some("completed".into());
                aus.tokens_ein = zahl(&v, "input_tokens");
                aus.tokens_aus = zahl(&v, "output_tokens");
            }
            Some("assistant") => claude_nachricht(&v, &mut aus),
            Some("result") => claude_ergebnis(&v, &mut aus),
            Some("error") => {
                aus.status = Some("error".into());
                let text = v.get("error").and_then(Value::as_str).unwrap_or_default();
                aus.fehler.push(text.to_owned());
            }
            _ => {}
        }
    }
    aus
}

/// Nummern der Meldungen `<wort> <n> ERLEDIGT` (z. B. `SCHRITT 2 ERLEDIGT`) in Reihenfolge.
pub fn meldungen(texte: &[String], wort: &str) -> Vec<u32> {
    let mut nummern = Vec::new();
    for t in texte {
        for zeile in t.lines() {
            let mut teile = zeile
                .split_whitespace()
                .map(|w| w.trim_matches(|c: char| c == '`' || c == '*'));
            while let Some(w) = teile.next() {
                if w == wort {
                    let mut rest = teile.clone();
                    if let (Some(n), Some("ERLEDIGT")) = (rest.next(), rest.next()) {
                        if let Ok(n) = n.parse() {
                            nummern.push(n);
                        }
                    }
                }
            }
        }
    }
    nummern
}

/// Doppelt gemeldete Schritte: Summe über alle Nummern von (Anzahl − 1).
pub fn doppelte(nummern: &[u32]) -> u32 {
    let mut zaehler: BTreeMap<u32, u32> = BTreeMap::new();
    for n in nummern {
        *zaehler.entry(*n).or_default() += 1;
    }
    zaehler.values().map(|c| c - 1).sum()
}

/// Prüft eine Antwort gegen den Antwortschlüssel (Gruppe D): jeder Teil muss wörtlich vorkommen.
/// Liefert die fehlenden Teile; `None`, wenn die Aufgabe keinen Antwortschlüssel hat.
pub fn antwort_pruefen(paket: &Paket, id: &str, antwort: &str) -> Option<Vec<String>> {
    let pr = paket.pruefungen.get(id)?;
    if pr.art != PruefArt::Antwortschluessel {
        return None;
    }
    Some(
        pr.antworten
            .iter()
            .flat_map(|a| a.muss_enthalten.iter())
            .filter(|t| !antwort.contains(t.as_str()))
            .cloned()
            .collect(),
    )
}

/// Ein leerer Protokollsatz (alle Messwerte fehlen) für den Ablauf.
pub fn satz(
    paket_hash: &str,
    konfiguration: &str,
    aufgabe: &str,
    wiederholung: u32,
    ergebnis: Ergebnis,
) -> Satz {
    Satz {
        paket_hash: paket_hash.to_owned(),
        konfiguration: konfiguration.to_owned(),
        aufgabe: aufgabe.to_owned(),
        wiederholung,
        ergebnis,
        regression: None,
        review_hoch: None,
        korrekturschleifen: None,
        wanduhr_s: None,
        modellzeit_s: None,
        tokens_ein: None,
        tokens_aus: None,
        ram_spitze_mb: None,
        vram_spitze_mb: Vec::new(),
        modellaufrufe: None,
        doppelte_schritte: None,
        bemerkung: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_ausgabe() {
        let t = r#"{"messages":[{"role":"user","content":[{"type":"text","text":"Auftrag"}]},
            {"role":"assistant","content":[{"type":"text","text":"SCHRITT 1 ERLEDIGT"},{"type":"toolRequest","id":"x"}]},
            {"role":"assistant","content":[{"type":"text","text":"Fertig.\nSCHRITT 2 ERLEDIGT"}]}],
            "metadata":{"total_tokens":30,"input_tokens":20,"output_tokens":10,"status":"completed"}}"#;
        let a = ausgabe_lesen(t);
        assert_eq!(a.status.as_deref(), Some("completed"));
        assert_eq!(
            (a.tokens_ein, a.tokens_aus, a.antworten),
            (Some(20), Some(10), 2)
        );
        assert_eq!(a.letzte_antwort(), Some("Fertig.\nSCHRITT 2 ERLEDIGT"));
        assert_eq!(meldungen(&a.texte, "SCHRITT"), vec![1, 2]);
    }

    #[test]
    fn json_nach_banner() {
        // Goose schreibt vor dem JSON-Objekt ein Banner auf stdout (Upstream 9cb35ed).
        let t = "\n    __( O)>  \u{25cf} new session \u{b7} local x.gguf\n   \\____)    20261210_1\n     L L     goose is ready\n{\n  \"messages\": [\n    {\"id\": \"m\", \"role\": \"assistant\", \"content\": [{\"type\": \"text\", \"text\": \"OK\"}]}\n  ],\n  \"metadata\": {\"input_tokens\": 5, \"output_tokens\": 1, \"status\": \"completed\"}\n}\n";
        let a = ausgabe_lesen(t);
        assert_eq!(a.status.as_deref(), Some("completed"));
        assert_eq!((a.antworten, a.tokens_ein), (1, Some(5)));
        assert_eq!(a.letzte_antwort(), Some("OK"));
    }

    #[test]
    fn stream_ausgabe_und_abbruch() {
        let t = "kein json\n{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"`SCHRITT 1 ERLEDIGT`\"}]}}\n";
        let a = ausgabe_lesen(t);
        assert_eq!(a.status, None);
        assert_eq!(a.antworten, 1);
        assert_eq!(meldungen(&a.texte, "SCHRITT"), vec![1]);
        let b = ausgabe_lesen("{\"type\":\"error\",\"error\":\"x\"}\n");
        assert_eq!(b.status.as_deref(), Some("error"));
        assert_eq!(b.letzte_antwort(), None);
        let c = ausgabe_lesen(
            "{\"type\":\"complete\",\"total_tokens\":5,\"input_tokens\":3,\"output_tokens\":2}",
        );
        assert_eq!((c.tokens_ein, c.tokens_aus), (Some(3), Some(2)));
    }

    #[test]
    fn teilstuecke_und_fehler() {
        // stream-json: Teilstücke derselben Nachricht (gleiche id) bilden eine Antwort.
        let zeile = |id: &str, text: &str| {
            format!("{{\"type\":\"message\",\"message\":{{\"id\":\"{id}\",\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"{text}\"}}]}}}}\n")
        };
        let t = [
            zeile("m1", "SCHR"),
            zeile("m1", "ITT 1 ERL"),
            zeile("m1", "EDIGT"),
            "{\"type\":\"message\",\"message\":{\"id\":null,\"role\":\"user\",\"content\":[]}}\n"
                .into(),
            zeile("m2", "SCHRITT 2 ERLEDIGT"),
        ]
        .concat();
        let a = ausgabe_lesen(&t);
        assert_eq!(a.antworten, 2);
        assert_eq!(meldungen(&a.texte, "SCHRITT"), vec![1, 2]);
        // Nur Meldungen von Goose (Modell laden, Fehler): keine Antwort, Fehler festgehalten.
        let f = r#"{"messages":[{"role":"user","content":[{"type":"text","text":"x"}]},
            {"id":"n","role":"assistant","content":[{"type":"systemNotification","notificationType":"progressMessage","msg":"Loading"}]},
            {"id":"m","role":"assistant","content":[{"type":"error","kind":"other","message":"Model not found"}]}],
            "metadata":{"total_tokens":0,"input_tokens":0,"output_tokens":0,"status":"error"}}"#;
        let b = ausgabe_lesen(f);
        assert_eq!((b.antworten, b.status.as_deref()), (0, Some("error")));
        assert_eq!(b.fehler, vec!["Model not found".to_owned()]);
        let c = ausgabe_lesen("{\"type\":\"error\",\"error\":\"weg\"}");
        assert_eq!(c.fehler, vec!["weg".to_owned()]);
    }

    #[test]
    fn claude_code_ausgabe() {
        let zeile = |id: &str, eltern: &str, inhalt: &str| {
            format!("{{\"type\":\"assistant\",\"parent_tool_use_id\":{eltern},\"message\":{{\"id\":\"{id}\",\"model\":\"k1\",\"role\":\"assistant\",\"content\":[{inhalt}]}}}}\n")
        };
        let text = |t: &str| format!("{{\"type\":\"text\",\"text\":\"{t}\"}}");
        let werkzeug = "{\"type\":\"tool_use\",\"id\":\"t\",\"name\":\"Bash\",\"input\":{}}";
        let t = [
            "{\"type\":\"system\",\"subtype\":\"init\"}\n".to_owned(),
            zeile("a", "null", &text("SCHRITT 1 ERLEDIGT")),
            zeile("a", "null", werkzeug),
            "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"tool_result\",\"content\":\"SCHRITT 9 ERLEDIGT\"}]}}\n".to_owned(),
            zeile("u", "\"t\"", &text("SCHRITT 8 ERLEDIGT")),
            zeile("b", "null", &text("SCHRITT 2 ERLEDIGT")),
            "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"x\",\"usage\":{\"input_tokens\":10,\"cache_read_input_tokens\":30,\"output_tokens\":5}}\n".to_owned(),
        ]
        .concat();
        let a = ausgabe_lesen(&t);
        assert_eq!(a.status.as_deref(), Some("completed"));
        assert_eq!(
            (a.antworten, a.tokens_ein, a.tokens_aus),
            (3, Some(40), Some(5))
        );
        assert_eq!(meldungen(&a.texte, "SCHRITT"), vec![1, 2]);
        assert_eq!(a.letzte_antwort(), Some("SCHRITT 2 ERLEDIGT"));
        // Fortgesetzte Sitzung: zwei `result`, die Tokens addieren sich.
        let b = ausgabe_lesen(&[t.as_str(), t.as_str()].concat());
        assert_eq!((b.tokens_ein, b.tokens_aus), (Some(80), Some(10)));
    }

    #[test]
    fn claude_code_fehlerende() {
        let t = "{\"type\":\"assistant\",\"message\":{\"id\":\"s\",\"model\":\"<synthetic>\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"API Error\"}]}}\n{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"API Error\",\"terminal_reason\":\"api_error\"}\n";
        let a = ausgabe_lesen(t);
        assert_eq!((a.antworten, a.status.as_deref()), (0, Some("error")));
        assert_eq!(a.fehler, vec!["API Error".to_owned(); 2]);
        assert_eq!((a.letzte_antwort(), a.tokens_ein), (None, None));
    }

    #[test]
    fn doppelte_meldungen() {
        let texte = vec![
            "SCHRITT 1 ERLEDIGT\nSCHRITT 2 ERLEDIGT".to_owned(),
            "**SCHRITT 2 ERLEDIGT**\nSCHRITT 3 ERLEDIGT\nSCHRITT 4 erledigt".to_owned(),
        ];
        let n = meldungen(&texte, "SCHRITT");
        assert_eq!(n, vec![1, 2, 2, 3]);
        assert_eq!(doppelte(&n), 1);
        assert_eq!(doppelte(&[]), 0);
        assert_eq!(
            meldungen(&["TEILAUFGABE 5 ERLEDIGT".to_owned()], "TEILAUFGABE"),
            vec![5]
        );
    }
}
