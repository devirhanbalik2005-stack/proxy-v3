//! Zeiten eines Laufs: Summen je Art, Aufteilung der Wanduhr und Eigenzeit je Modul.
//!
//! Zwei Fragen, zwei Zahlen: Die **Summe** zählt jeden Abschnitt voll; laufen Stränge gleichzeitig,
//! ist sie größer als die Wanduhr. Die **Wanduhr** zählt jeden Augenblick einmal, bei Gleichzeitigem
//! für die Art, die in [`Zeitart`] weiter oben steht.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::abgleich::{Baum, Lauf};
use crate::eintrag::Status;
use crate::vorgang::{Quelle, Vorgang};

pub type Zeitraum = (i64, i64);

/// Vereinigung: überlappungsfrei und geordnet.
pub fn vereinigen(mut z: Vec<Zeitraum>) -> Vec<Zeitraum> {
    z.retain(|(a, b)| a < b);
    z.sort_unstable();
    let mut aus: Vec<Zeitraum> = Vec::new();
    for (a, b) in z {
        match aus.last_mut() {
            Some(l) if a <= l.1 => l.1 = l.1.max(b),
            _ => aus.push((a, b)),
        }
    }
    aus
}

pub fn laenge(z: &[Zeitraum]) -> u64 {
    z.iter().map(|(a, b)| b.abs_diff(*a)).sum()
}

/// `von` ohne `weg`; beide überlappungsfrei und geordnet.
pub fn abziehen(von: &[Zeitraum], weg: &[Zeitraum]) -> Vec<Zeitraum> {
    let mut aus = Vec::new();
    for &(mut a, b) in von {
        for &(x, y) in weg {
            if y <= a || x >= b {
                continue;
            }
            if x > a {
                aus.push((a, x));
            }
            a = a.max(y);
        }
        if a < b {
            aus.push((a, b));
        }
    }
    aus
}

/// Womit ein Augenblick verbracht wurde. Die Reihenfolge ist die Rangfolge bei Gleichzeitigem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Zeitart {
    /// Prüflauf im Broker: bauen und testen.
    BuildTest,
    /// Werkzeug ohne Prüflauf.
    Werkzeug,
    /// Das Modell rechnet (Anfrage bis Ende der Antwort, ohne Warteschlange).
    Modell,
    /// Warten auf einen freien Platz beim Modellserver.
    Warteschlange,
    /// Kontext zusammenstellen und ändern.
    Kontext,
    /// Goose zwischen den gemessenen Schritten.
    Goose,
    /// Übrige Schritte des Proxy.
    Proxy,
    /// Ohne Spur: Goose, Werkzeuge und Proxy zusammen, nicht getrennt messbar.
    NichtGetrennt,
    /// Mit Spur, aber kein Schritt gemessen.
    OhneZuordnung,
}

impl Zeitart {
    pub const ALLE: [Zeitart; 9] = [
        Zeitart::BuildTest,
        Zeitart::Werkzeug,
        Zeitart::Modell,
        Zeitart::Warteschlange,
        Zeitart::Kontext,
        Zeitart::Goose,
        Zeitart::Proxy,
        Zeitart::NichtGetrennt,
        Zeitart::OhneZuordnung,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Zeitart::BuildTest => "Bauen und Testen",
            Zeitart::Werkzeug => "Werkzeuge",
            Zeitart::Modell => "Modellantwort",
            Zeitart::Warteschlange => "Warten auf den Modellserver",
            Zeitart::Kontext => "Kontextverarbeitung",
            Zeitart::Goose => "Goose zwischen den Schritten",
            Zeitart::Proxy => "Übrige Schritte des Proxy",
            Zeitart::NichtGetrennt => "Goose, Werkzeuge und Proxy (ohne Spur nicht getrennt)",
            Zeitart::OhneZuordnung => "Ohne Zuordnung",
        }
    }

    /// Zeile der Kurzfassung, in der diese Zeit steht.
    pub fn gruppe(self) -> Gruppe {
        match self {
            Zeitart::Modell | Zeitart::Warteschlange => Gruppe::Modell,
            Zeitart::BuildTest => Gruppe::BuildTest,
            Zeitart::Werkzeug => Gruppe::Werkzeuge,
            Zeitart::Kontext | Zeitart::Goose | Zeitart::Proxy | Zeitart::OhneZuordnung => {
                Gruppe::Proxy
            }
            Zeitart::NichtGetrennt => Gruppe::NichtGetrennt,
        }
    }

    fn von(v: &Vorgang) -> Zeitart {
        match v.schritt.as_str() {
            "modell.aufruf" => Zeitart::Modell,
            "befehl" => Zeitart::OhneZuordnung,
            "zug" if v.quelle == Quelle::EventStore => Zeitart::NichtGetrennt,
            "pruefung.lauf" | "build.kette" | "broker.auftrag" => Zeitart::BuildTest,
            s if s.starts_with("werkzeug.") || s.starts_with("pruefung.") => Zeitart::Werkzeug,
            s if s.starts_with("goose.") => Zeitart::Goose,
            s if s.starts_with("kontext.") => Zeitart::Kontext,
            "operation" if v.modul == "proxy_kontext" => Zeitart::Kontext,
            _ => Zeitart::Proxy,
        }
    }
}

/// Die Zeiten der Kurzfassung für Menschen: wenige Zeilen, zusammen die ganze Laufzeit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Gruppe {
    Modell,
    BuildTest,
    Werkzeuge,
    Proxy,
    NichtGetrennt,
}

impl Gruppe {
    pub fn name(self) -> &'static str {
        match self {
            Gruppe::Modell => "Modell",
            Gruppe::BuildTest => "Bauen und Testen",
            Gruppe::Werkzeuge => "Werkzeuge",
            Gruppe::Proxy => "Proxy selbst",
            Gruppe::NichtGetrennt => "Nicht getrennt messbar",
        }
    }
}

/// Zeit einer Art.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Anteil {
    pub summe_us: u64,
    pub wanduhr_us: u64,
}

/// Zeiten eines Laufs.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Zeiten {
    pub beginn_us: i64,
    pub ende_us: i64,
    /// Vom ersten bis zum letzten Ereignis, mit allen Pausen.
    pub gesamt_us: u64,
    /// Davon lief ein Befehl (Spur) oder ein Zug oder Prüflauf (Event Store).
    pub aktiv_us: u64,
    /// Zwischen den Befehlen.
    pub pause_us: u64,
    /// In den Pausen: eine Freigabe war angefragt und noch nicht entschieden.
    pub freigabe_us: u64,
    /// In den Pausen: eine Freigabe war offen, oder der geführte Ablauf wartete auf eine Eingabe.
    pub antwort_us: u64,
    /// Aufteilung von `aktiv_us`.
    pub arten: BTreeMap<Zeitart, Anteil>,
    /// Abschnitte ohne Ende; ihre Zeit zählt bis zum letzten Eintrag des Prozesses.
    pub ohne_ende: usize,
}

impl Zeiten {
    /// Die Laufzeit nach [`Gruppe`], jeder Augenblick einmal: Die Summe ist `aktiv_us`.
    pub fn gruppen(&self) -> BTreeMap<Gruppe, u64> {
        let mut aus = BTreeMap::new();
        for (art, t) in &self.arten {
            *aus.entry(art.gruppe()).or_default() += t.wanduhr_us;
        }
        aus
    }
}

/// Zeit eines Moduls.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Modulzeile {
    pub modul: String,
    pub funktion: String,
    pub anzahl: u64,
    pub beginn_us: i64,
    pub ende_us: i64,
    /// Summe aller Abschnitte, einschließlich der Schritte darunter.
    pub dauer_us: u64,
    /// Davon in diesem Modul selbst, ohne das Warten auf eine Freigabe.
    pub eigen_us: u64,
    /// Warten auf andere (Platz beim Modellserver, Start eines Auftrags, Freigabe).
    pub warten_us: u64,
    /// Einzelne Ereignisse ohne Dauer.
    pub ereignisse: u64,
    pub fehler: u64,
    pub abgelehnt: u64,
    pub abgebrochen: u64,
    pub ein: u64,
    pub ein_zeichen: u64,
    pub aus: u64,
    pub aus_zeichen: u64,
    /// Aufgerufene Module.
    pub ruft: BTreeSet<String>,
}

/// Übergabe von einem Modul an ein anderes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Uebergabe {
    pub von: String,
    pub nach: String,
    pub anzahl: u64,
    /// Summe der übernommenen Abschnitte.
    pub dauer_us: u64,
    pub fehler: u64,
}

/// Bis wann jeder Vorgang nachweislich lief. Ohne festgehaltenes Ende: bis zum letzten Eintrag des
/// Prozesses (Spur) oder bis zum letzten Ereignis darunter (Event Store).
fn enden(lauf: &Lauf, baum: &Baum<'_>) -> Vec<i64> {
    let letztes_darunter = |i: usize| {
        let mut max = lauf.vorgaenge[i].beginn_us;
        let (mut offen, mut gesehen) = (vec![i], BTreeSet::new());
        while let Some(n) = offen.pop() {
            if gesehen.insert(n) {
                let v = &lauf.vorgaenge[n];
                max = max.max(v.ende_us.unwrap_or(v.beginn_us));
                offen.extend(baum.kinder(n));
            }
        }
        max
    };
    lauf.vorgaenge
        .iter()
        .enumerate()
        .map(|(i, v)| match (v.ende_us, v.quelle) {
            (Some(e), _) => e,
            (None, Quelle::EventStore) => letztes_darunter(i),
            (None, Quelle::Spur) => {
                let p = v.id.rsplit_once('-').map_or("", |(p, _)| p);
                let p = lauf.prozesse.iter().find(|x| x.prozess == p);
                p.map_or(v.beginn_us, |p| p.ende_us).max(v.beginn_us)
            }
        })
        .collect()
}

fn warten(v: &Vorgang) -> u64 {
    match v.schritt.as_str() {
        "freigabe" | "rueckfrage" => v.dauer_us.unwrap_or(0),
        _ => v
            .menge("slot_us")
            .unwrap_or(0)
            .saturating_add(v.menge("start_us").unwrap_or(0)),
    }
}

/// Teile eines Abschnitts, in denen keiner seiner Unterabschnitte lief.
fn eigene_teile(lauf: &Lauf, baum: &Baum<'_>, i: usize, enden: &[i64]) -> Vec<Zeitraum> {
    let kinder = baum
        .kinder(i)
        .iter()
        .filter(|&&k| lauf.vorgaenge[k].abschnitt)
        .map(|&k| (lauf.vorgaenge[k].beginn_us, enden[k]))
        .collect();
    let ganz = (lauf.vorgaenge[i].beginn_us, enden[i]);
    abziehen(&[ganz], &vereinigen(kinder))
}

pub fn zeiten(lauf: &Lauf) -> Zeiten {
    let baum = Baum::neu(&lauf.vorgaenge);
    let vorgaenge = &lauf.vorgaenge;
    let enden = enden(lauf, &baum);
    let letztes = vorgaenge
        .iter()
        .map(|v| v.ende_us.unwrap_or(v.beginn_us))
        .chain(lauf.prozesse.iter().map(|p| p.ende_us))
        .max()
        .unwrap_or(0);
    let erstes = vorgaenge
        .iter()
        .map(|v| v.beginn_us)
        .chain(lauf.prozesse.iter().map(|p| p.beginn_us))
        .min()
        .unwrap_or(letztes);
    // Abschnitte, während derer gearbeitet wurde
    let zaehlt = |v: &Vorgang| v.abschnitt && !v.wartet_auf_menschen();
    let belegt: Vec<Zeitraum> = vorgaenge
        .iter()
        .zip(&enden)
        .filter(|(v, _)| zaehlt(v))
        .map(|(v, e)| (v.beginn_us, *e))
        .collect();
    let belegt = vereinigen(belegt);
    let mut aktiv = belegt.clone();
    aktiv.extend(lauf.prozesse.iter().map(|p| (p.beginn_us, p.ende_us)));
    let aktiv = vereinigen(aktiv);

    let mut arten: BTreeMap<Zeitart, Anteil> = Zeitart::ALLE
        .iter()
        .map(|a| (*a, Anteil::default()))
        .collect();
    let mut kanten: Vec<(i64, bool, Zeitart)> = Vec::new();
    let mut dazu = |art: Zeitart, teile: &[Zeitraum]| {
        arten.entry(art).or_default().summe_us += laenge(teile);
        for (a, b) in teile {
            kanten.push((*a, true, art));
            kanten.push((*b, false, art));
        }
    };
    for (i, v) in vorgaenge.iter().enumerate().filter(|(_, v)| zaehlt(v)) {
        let teile = eigene_teile(lauf, &baum, i, &enden);
        let art = Zeitart::von(v);
        match v.menge("slot_us").filter(|_| art == Zeitart::Modell) {
            Some(slot) => {
                let bis = v.beginn_us.saturating_add_unsigned(slot);
                let platz = [(v.beginn_us, bis)];
                dazu(art, &abziehen(&teile, &platz));
                dazu(
                    Zeitart::Warteschlange,
                    &abziehen(&teile, &abziehen(&teile, &platz)),
                );
            }
            None => dazu(art, &teile),
        }
    }
    // Laufzeit eines Prozesses ohne jeden Abschnitt (Programmstart, Ende)
    dazu(Zeitart::OhneZuordnung, &abziehen(&aktiv, &belegt));

    // Wanduhr: an jeder Stelle die ranghöchste laufende Art
    kanten.sort_unstable();
    let mut laufend: BTreeMap<Zeitart, u32> = BTreeMap::new();
    let mut vorher = None;
    for (zeit, beginn, art) in kanten {
        if let (Some(von), Some((oben, _))) = (vorher, laufend.iter().find(|(_, n)| **n > 0)) {
            let d: i64 = zeit - von;
            arten.entry(*oben).or_default().wanduhr_us += d.unsigned_abs();
        }
        let n = laufend.entry(art).or_default();
        *n = if beginn { *n + 1 } else { n.saturating_sub(1) };
        vorher = Some(zeit);
    }

    // In den Pausen, in denen einer dieser Vorgänge offen war
    let gewartet = |wer: &dyn Fn(&Vorgang) -> bool| {
        let offen = vorgaenge
            .iter()
            .filter(|v| wer(v))
            .filter_map(Vorgang::zeitraum)
            .collect();
        laenge(&abziehen(&vereinigen(offen), &aktiv))
    };
    let gesamt = letztes.abs_diff(erstes);
    let aktiv_us = laenge(&aktiv);
    Zeiten {
        beginn_us: erstes,
        ende_us: letztes,
        gesamt_us: gesamt,
        aktiv_us,
        pause_us: gesamt.saturating_sub(aktiv_us),
        freigabe_us: gewartet(&|v| v.schritt == "freigabe"),
        antwort_us: gewartet(&Vorgang::wartet_auf_menschen),
        arten,
        ohne_ende: vorgaenge
            .iter()
            .filter(|v| zaehlt(v) && v.ende_us.is_none())
            .count(),
    }
}

/// Je Modul und Funktion eine Zeile, die mit der meisten Eigenzeit zuerst.
pub fn module(lauf: &Lauf) -> Vec<Modulzeile> {
    let baum = Baum::neu(&lauf.vorgaenge);
    let enden = enden(lauf, &baum);
    let mut zeilen: BTreeMap<(String, String), Modulzeile> = BTreeMap::new();
    for (i, v) in lauf.vorgaenge.iter().enumerate() {
        let bis = v.ende_us.unwrap_or(v.beginn_us);
        let z = zeilen
            .entry((v.modul.clone(), v.funktion.clone()))
            .or_insert_with(|| Modulzeile {
                modul: v.modul.clone(),
                funktion: v.funktion.clone(),
                beginn_us: v.beginn_us,
                ende_us: bis,
                ..Modulzeile::default()
            });
        z.beginn_us = z.beginn_us.min(v.beginn_us);
        z.ende_us = z.ende_us.max(bis);
        if v.abschnitt {
            z.anzahl += 1;
            z.dauer_us += v.dauer_us.unwrap_or(0);
            // Ohne Ende gibt es keine Dauer, also auch keine Eigenzeit; Freigabe und Rückfrage sind
            // nur Warten
            if v.ende_us.is_some() && !v.wartet_auf_menschen() {
                z.eigen_us += laenge(&eigene_teile(lauf, &baum, i, &enden));
            }
        } else {
            z.ereignisse += 1;
        }
        z.warten_us += warten(v);
        match v.status {
            Status::Fehler | Status::Frist => z.fehler += 1,
            Status::Abgelehnt => z.abgelehnt += 1,
            Status::Abgebrochen | Status::Unterbrochen => z.abgebrochen += 1,
            Status::Begonnen | Status::Ok | Status::Unbekannt => {}
        }
        z.ein += v.ein.len() as u64;
        z.aus += v.aus.len() as u64;
        z.ein_zeichen += v.ein.iter().map(|x| x.zeichen).sum::<u64>();
        z.aus_zeichen += v.aus.iter().map(|x| x.zeichen).sum::<u64>();
        z.ruft.extend(
            baum.kinder(i)
                .iter()
                .map(|&k| &lauf.vorgaenge[k].modul)
                .filter(|m| **m != v.modul)
                .cloned(),
        );
    }
    let mut aus: Vec<Modulzeile> = zeilen.into_values().collect();
    aus.sort_by(|a, b| b.eigen_us.cmp(&a.eigen_us).then(a.modul.cmp(&b.modul)));
    aus
}

/// Übergaben zwischen Modulen, die häufigsten zuerst.
pub fn uebergaben(lauf: &Lauf) -> Vec<Uebergabe> {
    let baum = Baum::neu(&lauf.vorgaenge);
    let mut aus: BTreeMap<(&str, &str), Uebergabe> = BTreeMap::new();
    for (i, v) in lauf.vorgaenge.iter().enumerate() {
        let Some(e) = baum.eltern(i).map(|e| &lauf.vorgaenge[e]) else {
            continue;
        };
        if e.modul == v.modul {
            continue;
        }
        let u = aus
            .entry((&e.modul, &v.modul))
            .or_insert_with(|| Uebergabe {
                von: e.modul.clone(),
                nach: v.modul.clone(),
                anzahl: 0,
                dauer_us: 0,
                fehler: 0,
            });
        u.anzahl += 1;
        u.dauer_us += v.dauer_us.unwrap_or(0);
        u.fehler += u64::from(matches!(v.status, Status::Fehler | Status::Frist));
    }
    let mut aus: Vec<Uebergabe> = aus.into_values().collect();
    aus.sort_by_key(|u| std::cmp::Reverse(u.anzahl));
    aus
}
