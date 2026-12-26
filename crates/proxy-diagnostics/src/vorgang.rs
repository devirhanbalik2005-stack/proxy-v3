//! Ein Vorgang der Auswertung: ein Abschnitt oder ein Ereignis, gleich ob aus der Spur oder aus dem
//! Event Store, mit Zeiten auf einer gemeinsamen Achse (Mikrosekunden UTC).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::eintrag::{Kennzeichen, Status, Verweis, Wert};

/// Woher ein Vorgang stammt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quelle {
    /// Aufnahme während des Laufs.
    Spur,
    /// Ereignis der Aufgabe; Zeitpunkte auf eine Millisekunde genau.
    EventStore,
}

/// Ein Schritt der Verarbeitung.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Vorgang {
    /// Ereignis-ID: `p1-12` (Spur: Prozess und Nummer) oder `es-4711` (Event Store: Folgenummer).
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eltern: Option<String>,
    pub quelle: Quelle,
    pub modul: String,
    pub funktion: String,
    pub schritt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sitzung: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aufruf: Option<String>,
    /// Dasselbe im Event Store, wenn der Vorgang aus der Spur stammt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beleg: Option<String>,
    /// Ausführungszweig: ID des Zuges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zweig: Option<String>,
    /// Abschnitt mit Dauer (`true`) oder einzelnes Ereignis.
    pub abschnitt: bool,
    pub beginn_us: i64,
    /// Fehlt bei einem Abschnitt ohne festgehaltenes Ende.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ende_us: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dauer_us: Option<u64>,
    /// Wie die Dauer zustande kam: mit der monotonen Uhr gemessen oder aus zwei Zeitstempeln
    /// berechnet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dauer: Option<Kennzeichen>,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ein: Vec<Verweis>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aus: Vec<Verweis>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub werte: BTreeMap<String, Wert>,
    /// Was hier stehen könnte, aber nicht verfügbar ist.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nv: Vec<String>,
}

impl Vorgang {
    /// Ein Ereignis ohne Dauer.
    pub fn ereignis(id: String, quelle: Quelle, name: [&str; 3], zeit_us: i64) -> Self {
        let [modul, funktion, schritt] = name.map(str::to_owned);
        Vorgang {
            id,
            eltern: None,
            quelle,
            modul,
            funktion,
            schritt,
            task: None,
            sitzung: None,
            aufruf: None,
            beleg: None,
            zweig: None,
            abschnitt: false,
            beginn_us: zeit_us,
            ende_us: None,
            dauer_us: None,
            dauer: None,
            status: Status::Ok,
            ein: Vec::new(),
            aus: Vec::new(),
            werte: BTreeMap::new(),
            nv: Vec::new(),
        }
    }

    /// Macht daraus einen Abschnitt von `beginn_us` bis `ende_us`; ohne Ende bleibt er unterbrochen.
    pub fn bis(mut self, ende_us: Option<i64>, dauer: Kennzeichen) -> Self {
        self.abschnitt = true;
        match ende_us {
            Some(e) if e < self.beginn_us => {
                // Zurückgestellte Uhr: Das Ende ist bekannt, eine Dauer nicht
                self.ende_us = Some(self.beginn_us);
                self.nv.push("dauer_us".into());
            }
            Some(e) => {
                self.ende_us = Some(e);
                self.dauer_us = Some(e.abs_diff(self.beginn_us));
                self.dauer = Some(dauer);
            }
            None => {
                self.status = Status::Unterbrochen;
                self.nv.push("ende".into());
            }
        }
        self
    }

    pub fn wert(mut self, name: &str, wert: impl Into<Wert>) -> Self {
        self.werte.insert(name.to_owned(), wert.into());
        self
    }

    /// Wert oder die Angabe, dass er fehlt.
    pub fn wert_oder_nv(self, name: &str, wert: Option<impl Into<Wert>>) -> Self {
        match wert {
            Some(w) => self.wert(name, w),
            None => {
                let mut s = self;
                s.nv.push(name.to_owned());
                s
            }
        }
    }

    pub fn zahl(&self, name: &str) -> Option<i64> {
        self.werte.get(name).and_then(Wert::zahl)
    }

    /// Eine Zahl, die nicht negativ sein kann.
    pub fn menge(&self, name: &str) -> Option<u64> {
        self.zahl(name).and_then(|z| u64::try_from(z).ok())
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        self.werte.get(name).and_then(Wert::text)
    }

    pub fn ja(&self, name: &str) -> Option<bool> {
        self.werte.get(name).and_then(Wert::ja)
    }

    /// Der Mensch ist an der Reihe: Eine Freigabe ist offen, oder der geführte Ablauf hat gefragt. In
    /// dieser Zeit arbeitet nichts.
    pub fn wartet_auf_menschen(&self) -> bool {
        matches!(self.schritt.as_str(), "freigabe" | "rueckfrage")
    }

    /// Zeitraum eines beendeten Abschnitts.
    pub fn zeitraum(&self) -> Option<(i64, i64)> {
        self.ende_us
            .filter(|_| self.abschnitt)
            .map(|e| (self.beginn_us, e))
    }
}
