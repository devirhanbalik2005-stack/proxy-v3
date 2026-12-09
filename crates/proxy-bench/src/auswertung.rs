//! Auswertung nach `AP4_4D_MESSBASIS.md`, Abschnitt 2.
//!
//! * Erfolgsquote je Konfiguration, Gruppe und Wiederholung = PASS / ausgeführte Läufe.
//!   FAIL und ABGEBROCHEN sind Misserfolge; NOT_EXECUTED zählt nicht und macht die Gruppe
//!   unvollständig, ebenso ein fehlender Satz.
//! * Mittelwert und Stichproben-Standardabweichung über die Wiederholungen.
//! * Nachweisregel: X besser als Y, wenn Mittel X > Mittel Y und sich Mittel ± Standardabweichung
//!   nicht überschneiden; bei unvollständigen Gruppen oder fehlender Streuung nicht entscheidbar.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::paket::{Gruppe, Paket};
use crate::protokoll::{Ergebnis, Satz};
use crate::Fehler;

pub const GESAMT: &str = "gesamt";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Kennzahl {
    pub je_wiederholung: Vec<Option<f64>>,
    pub mittel: Option<f64>,
    pub stdabw: Option<f64>,
}

impl Kennzahl {
    fn aus(werte: Vec<Option<f64>>) -> Self {
        let da: Vec<f64> = werte.iter().flatten().copied().collect();
        let mittel = (!da.is_empty()).then(|| da.iter().sum::<f64>() / da.len() as f64);
        let stdabw = match (mittel, da.len()) {
            (Some(m), n) if n >= 2 => {
                Some((da.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (n - 1) as f64).sqrt())
            }
            _ => None,
        };
        Self {
            je_wiederholung: werte,
            mittel,
            stdabw,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Gruppenwert {
    pub aufgaben: usize,
    pub soll_laeufe: usize,
    pub ausgefuehrt: usize,
    pub not_executed: usize,
    pub fehlend: usize,
    pub vollstaendig: bool,
    pub erfolg: Kennzahl,
    pub korrektheit: Kennzahl,
    /// PASS-Läufe ohne Angabe zu Regression oder Review (gelten nicht als korrekt).
    pub pass_ohne_review: usize,
    /// Mittelwerte der Messgrößen über die ausgeführten Läufe mit Wert; `None` ohne Wert.
    pub mittelwerte: BTreeMap<&'static str, Option<f64>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Vergleich {
    Besser,
    NichtBesser,
    NichtEntscheidbar,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Vergleichszeile {
    pub x: String,
    pub y: String,
    pub gruppe: String,
    pub ergebnis: Vergleich,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Bericht {
    pub paket_hash: String,
    pub wiederholungen: u32,
    pub konfigurationen: BTreeMap<String, BTreeMap<String, Gruppenwert>>,
    pub vergleiche: Vec<Vergleichszeile>,
}

/// Nachweisregel für die Erfolgsquote.
pub fn vergleichen(x: &Gruppenwert, y: &Gruppenwert) -> Vergleich {
    if !x.vollstaendig || !y.vollstaendig {
        return Vergleich::NichtEntscheidbar;
    }
    match (
        x.erfolg.mittel,
        x.erfolg.stdabw,
        y.erfolg.mittel,
        y.erfolg.stdabw,
    ) {
        (Some(mx), Some(sx), Some(my), Some(sy)) => {
            if mx > my && mx - sx > my + sy {
                Vergleich::Besser
            } else {
                Vergleich::NichtBesser
            }
        }
        _ => Vergleich::NichtEntscheidbar,
    }
}

fn konfig_gueltig(k: &str) -> bool {
    !k.is_empty() && k.len() <= 32 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn mittel(werte: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    let v: Vec<f64> = werte.flatten().collect();
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

fn gruppenwert(paket: &Paket, ids: &BTreeSet<&str>, saetze: &[&Satz]) -> Gruppenwert {
    let wdh = paket.datei.paket.wiederholungen;
    let soll = ids.len() * wdh as usize;
    let ausgefuehrt: Vec<&&Satz> = saetze
        .iter()
        .filter(|s| s.ergebnis != Ergebnis::NotExecuted)
        .collect();
    let not_executed = saetze.len() - ausgefuehrt.len();
    let fehlend = soll - saetze.len();

    let mut erfolg = Vec::new();
    let mut korrekt = Vec::new();
    for w in 1..=wdh {
        let lauf: Vec<&&&Satz> = ausgefuehrt.iter().filter(|s| s.wiederholung == w).collect();
        if lauf.is_empty() {
            erfolg.push(None);
            korrekt.push(None);
            continue;
        }
        let n = lauf.len() as f64;
        let pass = lauf.iter().filter(|s| s.ergebnis == Ergebnis::Pass).count() as f64;
        let ok = lauf
            .iter()
            .filter(|s| {
                s.ergebnis == Ergebnis::Pass
                    && s.regression == Some(false)
                    && s.review_hoch == Some(false)
            })
            .count() as f64;
        erfolg.push(Some(pass / n));
        korrekt.push(Some(ok / n));
    }
    let pass_ohne_review = ausgefuehrt
        .iter()
        .filter(|s| {
            s.ergebnis == Ergebnis::Pass && (s.regression.is_none() || s.review_hoch.is_none())
        })
        .count();

    let a = &ausgefuehrt;
    let mut mittelwerte = BTreeMap::new();
    mittelwerte.insert(
        "korrekturschleifen",
        mittel(a.iter().map(|s| s.korrekturschleifen.map(f64::from))),
    );
    mittelwerte.insert("wanduhr_s", mittel(a.iter().map(|s| s.wanduhr_s)));
    mittelwerte.insert("modellzeit_s", mittel(a.iter().map(|s| s.modellzeit_s)));
    mittelwerte.insert(
        "tokens_ein",
        mittel(a.iter().map(|s| s.tokens_ein.map(|x| x as f64))),
    );
    mittelwerte.insert(
        "tokens_aus",
        mittel(a.iter().map(|s| s.tokens_aus.map(|x| x as f64))),
    );
    mittelwerte.insert("ram_spitze_mb", mittel(a.iter().map(|s| s.ram_spitze_mb)));
    mittelwerte.insert(
        "vram_spitze_mb_max",
        mittel(
            a.iter()
                .map(|s| s.vram_spitze_mb.iter().copied().reduce(f64::max)),
        ),
    );
    mittelwerte.insert(
        "modellaufrufe",
        mittel(a.iter().map(|s| s.modellaufrufe.map(|x| x as f64))),
    );
    mittelwerte.insert(
        "doppelte_schritte",
        mittel(a.iter().map(|s| s.doppelte_schritte.map(f64::from))),
    );

    Gruppenwert {
        aufgaben: ids.len(),
        soll_laeufe: soll,
        ausgefuehrt: ausgefuehrt.len(),
        not_executed,
        fehlend,
        vollstaendig: not_executed == 0 && fehlend == 0,
        erfolg: Kennzahl::aus(erfolg),
        korrektheit: Kennzahl::aus(korrekt),
        pass_ohne_review,
        mittelwerte,
    }
}

/// Wertet die Sätze gegen das eingefrorene Paket aus. Jeder Formfehler macht die Auswertung
/// ungültig; alle Fehler werden zusammen gemeldet.
pub fn auswerten(paket: &Paket, paket_hash: &str, saetze: &[Satz]) -> Result<Bericht, Fehler> {
    let wdh = paket.datei.paket.wiederholungen;
    let mut fehler = Vec::new();
    let mut gesehen = BTreeSet::new();
    for (i, s) in saetze.iter().enumerate() {
        let wo = format!("Satz {}", i + 1);
        if s.paket_hash != paket_hash {
            fehler.push(format!(
                "{wo}: paket_hash passt nicht zum eingefrorenen Paket"
            ));
        }
        if !konfig_gueltig(&s.konfiguration) {
            fehler.push(format!(
                "{wo}: ungültige konfiguration {:?}",
                s.konfiguration
            ));
        }
        if !paket.aufgaben.contains_key(&s.aufgabe) {
            fehler.push(format!("{wo}: unbekannte aufgabe {:?}", s.aufgabe));
        }
        if s.wiederholung == 0 || s.wiederholung > wdh {
            fehler.push(format!(
                "{wo}: wiederholung {} außerhalb 1..={wdh}",
                s.wiederholung
            ));
        }
        let werte_ok = [s.wanduhr_s, s.modellzeit_s, s.ram_spitze_mb]
            .iter()
            .flatten()
            .chain(s.vram_spitze_mb.iter())
            .all(|x| x.is_finite() && *x >= 0.0);
        if !werte_ok {
            fehler.push(format!(
                "{wo}: Messwerte müssen endlich und nicht negativ sein"
            ));
        }
        if !gesehen.insert((s.konfiguration.as_str(), s.aufgabe.as_str(), s.wiederholung)) {
            fehler.push(format!(
                "{wo}: doppelter Satz für {} {} Wiederholung {}",
                s.konfiguration, s.aufgabe, s.wiederholung
            ));
        }
    }
    if !fehler.is_empty() {
        return Err(Fehler::Ungueltig(fehler.join("\n")));
    }

    let konfigs: BTreeSet<&str> = saetze.iter().map(|s| s.konfiguration.as_str()).collect();
    let mut konfigurationen = BTreeMap::new();
    for k in &konfigs {
        let eigene: Vec<&Satz> = saetze.iter().filter(|s| s.konfiguration == *k).collect();
        let mut je = BTreeMap::new();
        for g in Gruppe::ALLE {
            let ids: BTreeSet<&str> = paket
                .aufgaben
                .values()
                .filter(|a| a.gruppe == g)
                .map(|a| a.id.as_str())
                .collect();
            let s: Vec<&Satz> = eigene
                .iter()
                .copied()
                .filter(|s| ids.contains(s.aufgabe.as_str()))
                .collect();
            je.insert(g.buchstabe().to_string(), gruppenwert(paket, &ids, &s));
        }
        let alle: BTreeSet<&str> = paket.aufgaben.keys().map(String::as_str).collect();
        je.insert(GESAMT.to_string(), gruppenwert(paket, &alle, &eigene));
        konfigurationen.insert((*k).to_string(), je);
    }

    let mut vergleiche = Vec::new();
    for x in &konfigs {
        for y in &konfigs {
            if x == y {
                continue;
            }
            for (gruppe, wx) in &konfigurationen[*x] {
                let wy = &konfigurationen[*y][gruppe];
                vergleiche.push(Vergleichszeile {
                    x: (*x).to_string(),
                    y: (*y).to_string(),
                    gruppe: gruppe.clone(),
                    ergebnis: vergleichen(wx, wy),
                });
            }
        }
    }

    Ok(Bericht {
        paket_hash: paket_hash.to_string(),
        wiederholungen: wdh,
        konfigurationen,
        vergleiche,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wert(erfolg: &[f64], vollstaendig: bool) -> Gruppenwert {
        Gruppenwert {
            aufgaben: 1,
            soll_laeufe: erfolg.len(),
            ausgefuehrt: erfolg.len(),
            not_executed: 0,
            fehlend: 0,
            vollstaendig,
            erfolg: Kennzahl::aus(erfolg.iter().map(|x| Some(*x)).collect()),
            korrektheit: Kennzahl::aus(vec![]),
            pass_ohne_review: 0,
            mittelwerte: BTreeMap::new(),
        }
    }

    #[test]
    fn kennzahl_mittel_und_stichproben_streuung() {
        let k = Kennzahl::aus(vec![Some(0.5), Some(0.7), Some(0.6)]);
        assert!((k.mittel.expect("mittel") - 0.6).abs() < 1e-12);
        assert!((k.stdabw.expect("stdabw") - 0.1).abs() < 1e-12);
        let k1 = Kennzahl::aus(vec![Some(0.5), None]);
        assert_eq!(k1.mittel, Some(0.5));
        assert_eq!(k1.stdabw, None);
        assert_eq!(Kennzahl::aus(vec![None, None]).mittel, None);
    }

    #[test]
    fn nachweisregel() {
        let hoch = wert(&[0.8, 0.9, 0.85], true);
        let tief = wert(&[0.3, 0.4, 0.35], true);
        let nah = wert(&[0.75, 0.85, 0.8], true);
        assert_eq!(vergleichen(&hoch, &tief), Vergleich::Besser);
        assert_eq!(vergleichen(&tief, &hoch), Vergleich::NichtBesser);
        // Bereiche überschneiden sich: nicht besser, obwohl der Mittelwert höher ist.
        assert_eq!(vergleichen(&hoch, &nah), Vergleich::NichtBesser);
        assert_eq!(
            vergleichen(&wert(&[0.8, 0.9, 0.85], false), &tief),
            Vergleich::NichtEntscheidbar
        );
        assert_eq!(
            vergleichen(&wert(&[0.9], true), &tief),
            Vergleich::NichtEntscheidbar
        );
    }
}
