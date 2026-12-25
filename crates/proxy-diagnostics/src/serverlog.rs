//! Log des Modellservers (llama.cpp): Prefill und Generierung je Anfrage. Gelesen werden nur Zahlen.
//!
//! **Zuordnung:** Der Server nennt die Aufgabe des Proxy nicht. Zugeordnet wird deshalb nach
//! gleicher Reihenfolge und gleicher Tokenzahl (Eingabe und Ausgabe); wo sie nicht übereinstimmt,
//! bleibt der Modellaufruf ohne Serverzeiten und wird so gekennzeichnet.
//!
//! **Uhr:** Mit `LLAMA_LOG_PREFIX=1` und `LLAMA_LOG_TIMESTAMPS=1` steht vor jeder Zeile die Zeit seit
//! Programmstart. Der Versatz zur Uhr des Proxy folgt aus zwei Schranken je Aufruf: Der Server
//! beginnt nicht vor dem Absenden und endet nicht nach dem Empfang.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::bestand::Aufruf;

/// Größtes Produkt aus Aufrufen und Anfragen, das verglichen wird.
const MAX_VERGLEICHE: usize = 60_000_000;

/// Eine Anfrage an den Server.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Anfrage {
    /// Nummer im Server.
    pub task: i64,
    /// Mikrosekunden seit Start des Servers (nur mit Zeitstempeln im Log).
    pub beginn_us: Option<i64>,
    pub ende_us: Option<i64>,
    /// Ganze Eingabe in Tokens.
    pub eingabe: Option<u64>,
    /// Davon wirklich verarbeitet; der Rest kam aus dem Zwischenspeicher.
    pub verarbeitet: Option<u64>,
    pub prefill_us: Option<u64>,
    pub ausgabe: Option<u64>,
    pub generierung_us: Option<u64>,
}

/// Uhr des Servers gegen die des Proxy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Versatz {
    /// UTC des Proxy zum Nullpunkt des Servers (Mitte des möglichen Bereichs).
    pub utc_us: i64,
    /// Halbe Breite des möglichen Bereichs.
    pub unsicherheit_us: i64,
}

fn zeitstempel(zeile: &str) -> Option<(i64, &str)> {
    let (erstes, rest) = zeile.split_once(' ')?;
    let t: Vec<&str> = erstes.split('.').collect();
    let [min, s, ms, us] = t.as_slice() else {
        return None;
    };
    if s.len() != 2 || ms.len() != 3 || us.len() != 3 {
        return None;
    }
    let z = |t: &str| t.parse::<i64>().ok().filter(|z| *z >= 0);
    let ganz = z(min)?
        .checked_mul(60)?
        .checked_add(z(s)?)?
        .checked_mul(1_000_000)?;
    Some((ganz + z(ms)? * 1000 + z(us)?, rest))
}

/// Erste Zahl nach `nach`.
fn zahl_nach(zeile: &str, nach: &str) -> Option<f64> {
    let rest = zeile.split_once(nach)?.1.trim_start();
    let ende = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(rest.len());
    rest.get(..ende)?.parse().ok()
}

fn ganzzahl_nach(zeile: &str, nach: &str) -> Option<u64> {
    zahl_nach(zeile, nach)
        .filter(|z| *z >= 0.0 && *z < 1e15)
        .map(|z| z as u64)
}

fn us(ms: f64) -> u64 {
    (ms * 1000.0).round().max(0.0) as u64
}

/// Liest das Log eines Serverlaufs.
pub fn lesen(text: &str) -> Vec<Anfrage> {
    let mut offen: BTreeMap<i64, Anfrage> = BTreeMap::new();
    let mut fertig: Vec<Anfrage> = Vec::new();
    let mut messung: Option<i64> = None;
    for zeile in text.lines() {
        let (zeit, rest) = match zeitstempel(zeile) {
            Some((t, r)) => (Some(t), r),
            None => (None, zeile),
        };
        let task = zahl_nach(rest, "| task ").map(|t| t as i64);
        if let Some(t) = task.filter(|t| *t >= 0) {
            messung = None;
            if rest.contains("processing task") {
                let a = Anfrage {
                    task: t,
                    beginn_us: zeit,
                    ..Anfrage::default()
                };
                offen.insert(t, a);
            } else if let Some(a) = offen.get_mut(&t) {
                if rest.contains("new prompt") {
                    a.eingabe = ganzzahl_nach(rest, "task.n_tokens = ");
                } else if rest.contains("print_timing") {
                    messung = Some(t);
                } else if rest.contains("stop processing") {
                    a.ende_us = zeit;
                    fertig.extend(offen.remove(&t));
                }
            }
        } else if let Some(a) = messung.and_then(|t| offen.get_mut(&t)) {
            // Folgezeilen der Messung ohne eigenen Vorspann
            let kurz = rest.trim_start();
            let (dauer, tokens) = (zahl_nach(kurz, "time ="), ganzzahl_nach(kurz, "ms /"));
            if kurz.starts_with("prompt eval time") {
                a.prefill_us = dauer.map(us);
                a.verarbeitet = tokens;
            } else if kurz.starts_with("eval time") {
                a.generierung_us = dauer.map(us);
                a.ausgabe = tokens;
            } else {
                messung = None;
            }
        }
    }
    fertig
}

/// Ordnet Anfragen den Modellaufrufen zu: längste gemeinsame Folge gleicher Tokenzahlen. Das
/// Ergebnis nennt je Folgenummer im Event Store die Stelle in `anfragen`.
pub fn zuordnen(aufrufe: &[Aufruf], anfragen: &[Anfrage]) -> Result<BTreeMap<i64, usize>, String> {
    let (n, m) = (aufrufe.len(), anfragen.len());
    if n.saturating_mul(m) > MAX_VERGLEICHE || n > usize::from(u16::MAX) {
        return Err(format!(
            "server log: {m} requests and {n} model calls are too many to compare"
        ));
    }
    let gleich = |i: usize, j: usize| {
        let (a, s) = (&aufrufe[i], &anfragen[j]);
        a.eingabe_tokens.is_some()
            && a.ausgabe_tokens.is_some()
            && a.eingabe_tokens == s.eingabe
            && a.ausgabe_tokens == s.ausgabe
    };
    let breite = m + 1;
    let mut laenge = vec![0_u16; (n + 1) * breite];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            laenge[i * breite + j] = if gleich(i, j) {
                laenge[(i + 1) * breite + j + 1] + 1
            } else {
                laenge[(i + 1) * breite + j].max(laenge[i * breite + j + 1])
            };
        }
    }
    let mut aus = BTreeMap::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if gleich(i, j) {
            aus.insert(aufrufe[i].seq, j);
            i += 1;
            j += 1;
        } else if laenge[(i + 1) * breite + j] >= laenge[i * breite + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    Ok(aus)
}

/// Beginn und Ende auf einer Uhr.
pub type Spanne = (i64, i64);

/// Versatz aus Paaren (Beginn und Ende des Aufrufs in UTC des Proxy, Beginn und Ende im Server).
/// `None`: keine Zeitstempel, oder die Schranken widersprechen sich (Uhr gestellt oder falsche
/// Zuordnung).
pub fn versatz(paare: &[(Spanne, Spanne)]) -> Option<Versatz> {
    let unten = paare.iter().map(|(p, s)| p.0 - s.0).max()?;
    let oben = paare.iter().map(|(p, s)| p.1 - s.1).min()?;
    (unten <= oben).then(|| Versatz {
        utc_us: unten + (oben - unten) / 2,
        unsicherheit_us: (oben - unten + 1) / 2,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Aus einem Lauf vom 21.12.2026 (K1), gekürzt.
    const OHNE_ZEIT: &str = "\
main: server is listening on http://127.0.0.1:8080
slot launch_slot_: id  0 | task -1 | sampler chain: logits -> penalties
slot launch_slot_: id  0 | task 0 | processing task, is_child = 0
slot update_slots: id  0 | task 0 | new prompt, n_ctx_slot = 32768, n_keep = 0, task.n_tokens = 4369
slot update_slots: id  0 | task 0 | prompt processing done, n_tokens = 4369, batch.n_tokens = 273
srv  log_server_r: done request: POST /v1/chat/completions 127.0.0.1 200
slot print_timing: id  0 | task 0 | 
prompt eval time =    7684.23 ms /  4369 tokens (    1.76 ms per token,   568.57 tokens per second)
       eval time =     661.83 ms /    72 tokens (    9.19 ms per token,   108.79 tokens per second)
      total time =    8346.05 ms /  4441 tokens
slot      release: id  0 | task 0 | stop processing: n_tokens = 4440, truncated = 0
srv  update_slots: all slots are idle
";

    fn aufruf(seq: i64, ein: u64, aus: u64) -> Aufruf {
        Aufruf {
            seq,
            task: "t".into(),
            ende_us: 0,
            eingabe_tokens: Some(ein),
            ausgabe_tokens: Some(aus),
        }
    }

    fn anfrage(ein: u64, aus: u64) -> Anfrage {
        Anfrage {
            eingabe: Some(ein),
            ausgabe: Some(aus),
            ..Anfrage::default()
        }
    }

    #[test]
    fn zeiten_je_anfrage() {
        let l = lesen(OHNE_ZEIT);
        assert_eq!(l.len(), 1);
        let a = &l[0];
        assert_eq!((a.eingabe, a.verarbeitet), (Some(4369), Some(4369)));
        assert_eq!((a.prefill_us, a.ausgabe), (Some(7_684_230), Some(72)));
        assert_eq!(a.generierung_us, Some(661_830));
        assert_eq!((a.beginn_us, a.ende_us), (None, None));
    }

    #[test]
    fn mit_zeitstempeln() {
        let mit: String = OHNE_ZEIT
            .lines()
            .enumerate()
            .map(|(i, z)| {
                if z.starts_with("slot") || z.starts_with("srv") {
                    format!("1.02.003.{i:03} I {z}\n")
                } else {
                    format!("{z}\n")
                }
            })
            .collect();
        let l = lesen(&mit);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].beginn_us, Some(62_003_002));
        assert_eq!(l[0].ende_us, Some(62_003_010));
        assert_eq!(l[0].prefill_us, Some(7_684_230));
        assert_eq!(l[0].generierung_us, Some(661_830));
    }

    /// Ein Aufruf ohne Gegenstück und eine fremde Anfrage bleiben ohne Zuordnung.
    #[test]
    fn zuordnung_nach_reihenfolge_und_tokens() {
        let aufrufe = [
            aufruf(10, 100, 5),
            aufruf(11, 120, 7),
            aufruf(12, 999, 9),
            aufruf(13, 140, 8),
        ];
        let anfragen = [
            anfrage(50, 1),
            anfrage(100, 5),
            anfrage(120, 7),
            anfrage(140, 8),
        ];
        let z = zuordnen(&aufrufe, &anfragen).expect("zuordnen");
        assert_eq!(z, BTreeMap::from([(10, 1), (11, 2), (13, 3)]));
        let ohne = Aufruf {
            ausgabe_tokens: None,
            ..aufruf(1, 1, 1)
        };
        assert!(zuordnen(&[ohne], &[Anfrage::default()])
            .expect("zuordnen")
            .is_empty());
    }

    #[test]
    fn versatz_aus_schranken() {
        // Nullpunkt des Servers bei 1000: Aufruf 1010..1100, im Server 20..90
        let v = versatz(&[((1010, 1100), (20, 90)), ((2000, 2050), (1005, 1048))]);
        assert_eq!(
            v,
            Some(Versatz {
                utc_us: 998,
                unsicherheit_us: 4
            })
        );
        // Server länger beschäftigt als der ganze Aufruf dauerte: Widerspruch
        assert_eq!(versatz(&[((0, 10), (0, 50))]), None);
        assert_eq!(versatz(&[]), None);
    }

    #[test]
    fn abgebrochene_anfrage_ohne_messung() {
        let l = lesen(
            "slot launch_slot_: id  0 | task 7 | processing task, is_child = 0\n\
             slot      release: id  0 | task 7 | stop processing: n_tokens = 10, truncated = 0\n",
        );
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].task, l[0].prefill_us, l[0].ausgabe), (7, None, None));
    }
}
