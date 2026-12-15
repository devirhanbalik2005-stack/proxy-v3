//! Slots und Warteschlange eines Profils (AP 4.G, D-G7).
//!
//! Ein Server hat so viele Slots, wie das Profil nennt (`--parallel`). Eine Anfrage wartet, bis
//! ein Slot ihres Servers frei ist, höchstens bis zu ihrer Frist (RM-9). Zugeteilt wird je Server
//! nach Stufe (S1 vor S2 vor S3: kurze Entscheidungen und Zusammenfassungen zuerst) und innerhalb
//! einer Stufe in der Reihenfolge der Anfragen. Nie mehr Belegungen als Slots.
//!
//! Die Warteschlange ist reine Zustandsverwaltung mit eingespeister Uhr, ohne Threads und ohne
//! Event Store: Warten und Ereignisse übernimmt der Aufrufer (Bridge). Sie lebt in einem Prozess;
//! das genügt, weil je Event Store nur ein Harness-Prozess läuft (R-2, `harness.lock`). Warten
//! ändert den Zustand des Task nicht (H-G6).

use std::collections::BTreeMap;

use crate::profil::{Profil, Stufe};

/// Höchstens so viele wartende Anfragen; weitere werden abgelehnt.
pub const MAX_WARTEND: usize = 64;

/// Eine Anfrage nach einem Slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anfrage {
    pub nr: u64,
    pub server: String,
    pub stufe: Stufe,
    pub task: String,
    /// Bis zu diesem Zeitpunkt (ms, Uhr des Aufrufers) darf sie warten.
    pub frist_ms: u64,
}

/// Was ein [`Warteschlange::schritt`] ergibt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ereignis {
    /// Die Anfrage hat einen Slot; der Aufrufer gibt ihn mit [`Warteschlange::freigeben`] zurück.
    Zugeteilt(Anfrage),
    /// Die Frist ist abgelaufen, bevor ein Slot frei wurde; die Anfrage ist entfernt.
    Abgelaufen(Anfrage),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warteschlange {
    profil: String,
    kapazitaet: BTreeMap<String, u32>,
    belegt: BTreeMap<u64, Anfrage>,
    wartend: Vec<Anfrage>,
    naechste: u64,
}

impl Warteschlange {
    /// Leere Warteschlange für die Server eines Profils.
    pub fn neu(p: &Profil) -> Self {
        Warteschlange {
            profil: p.name.clone(),
            kapazitaet: p.server.iter().map(|s| (s.name.clone(), s.slots)).collect(),
            belegt: BTreeMap::new(),
            wartend: Vec::new(),
            naechste: 1,
        }
    }

    pub fn profil(&self) -> &str {
        &self.profil
    }

    /// Stellt eine Anfrage für einen Slot von `server` an. Gibt ihre Nummer zurück; zugeteilt
    /// wird erst mit [`Warteschlange::schritt`].
    pub fn anfragen(
        &mut self,
        server: &str,
        stufe: Stufe,
        task: &str,
        frist_ms: u64,
    ) -> Result<u64, String> {
        if !self.kapazitaet.contains_key(server) {
            return Err(format!(
                "profile {} has no model server {server:?}",
                self.profil
            ));
        }
        if self.wartend.len() >= MAX_WARTEND {
            return Err(format!(
                "queue of profile {} is full ({MAX_WARTEND} waiting requests)",
                self.profil
            ));
        }
        let nr = self.naechste;
        self.naechste += 1;
        self.wartend.push(Anfrage {
            nr,
            server: server.to_owned(),
            stufe,
            task: task.to_owned(),
            frist_ms,
        });
        Ok(nr)
    }

    /// Entfernt abgelaufene Anfragen (Frist ≤ `jetzt_ms`) und teilt danach freie Slots zu.
    pub fn schritt(&mut self, jetzt_ms: u64) -> Vec<Ereignis> {
        let mut aus = Vec::new();
        let (abgelaufen, bleiben): (Vec<_>, Vec<_>) = std::mem::take(&mut self.wartend)
            .into_iter()
            .partition(|a| a.frist_ms <= jetzt_ms);
        self.wartend = bleiben;
        aus.extend(abgelaufen.into_iter().map(Ereignis::Abgelaufen));
        // Reihenfolge: Stufe, dann Nummer (= Reihenfolge der Anfragen)
        self.wartend.sort_by_key(|a| (a.stufe, a.nr));
        let mut i = 0;
        while i < self.wartend.len() {
            let server = &self.wartend[i].server;
            if self.belegt(server) < self.kapazitaet.get(server).copied().unwrap_or(0) {
                let a = self.wartend.remove(i);
                self.belegt.insert(a.nr, a.clone());
                aus.push(Ereignis::Zugeteilt(a));
            } else {
                i += 1;
            }
        }
        aus
    }

    /// Gibt den Slot der zugeteilten Anfrage `nr` zurück.
    pub fn freigeben(&mut self, nr: u64) -> Result<Anfrage, String> {
        self.belegt
            .remove(&nr)
            .ok_or_else(|| format!("request {nr} holds no slot"))
    }

    /// Nimmt eine wartende Anfrage zurück (z. B. abgebrochener Zug). `false`, wenn sie nicht wartet.
    pub fn zuruecknehmen(&mut self, nr: u64) -> bool {
        let vorher = self.wartend.len();
        self.wartend.retain(|a| a.nr != nr);
        self.wartend.len() < vorher
    }

    /// Belegte Slots von `server`.
    pub fn belegt(&self, server: &str) -> u32 {
        let n = self.belegt.values().filter(|a| a.server == server).count();
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    pub fn wartend(&self) -> usize {
        self.wartend.len()
    }

    /// Ob die Anfrage `nr` gerade einen Slot hat.
    pub fn hat_slot(&self, nr: u64) -> bool {
        self.belegt.contains_key(&nr)
    }

    /// Ob die Anfrage `nr` noch wartet (weder zugeteilt noch abgelaufen oder zurückgenommen).
    pub fn wartet(&self, nr: u64) -> bool {
        self.wartend.iter().any(|a| a.nr == nr)
    }
}
