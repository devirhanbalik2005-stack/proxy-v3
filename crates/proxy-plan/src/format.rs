//! Datenmodell des Arbeitsplans und seine kanonische Form.
//!
//! Gespeichert wird immer die vollständige Form aus [`Plan::to_value`] (alle Felder, auch leere
//! Listen und `null`); ihr kanonisches JSON ([`proxy_store::canonical_json`]) ist die Grundlage des
//! Hash. Zwei Einreichungen, die sich nur in Schlüsselreihenfolge, Leerraum oder weggelassenen
//! leeren Listen unterscheiden, haben deshalb denselben Hash.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{FORMAT, SCHRITT_PRAEFIX};

/// Ein geprüfter Arbeitsplan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Workflow-Task, zu dem der Plan gehört.
    pub task: String,
    /// Version, ab 1; jede Planänderung erhöht sie um 1 ([`crate::fortschreiben`]).
    pub version: u32,
    /// SHA-256 der Vorversion (`None` für Version 1).
    pub vorgaenger: Option<String>,
    /// Kurzbeschreibung des Ziels.
    pub ziel: String,
    /// Schritte in Planreihenfolge; Abhängigkeiten zeigen nur auf frühere Schritte.
    pub schritte: Vec<Schritt>,
    /// AP 4.I-b (Grenze K, S-C): höchstens so viele Schritte laufen gleichzeitig, 1 bis
    /// [`crate::MAX_PARALLEL`]; `None`: das Feld fehlt, K = 1 ([`Self::k`]). Es steht nur dann in
    /// der vollständigen Form, wenn es angegeben ist; Pläne ohne das Feld behalten so ihren Hash.
    /// Das Feld gewährt keine Rechte: der Mensch gibt den Plan mit K frei, die Slots des Profils
    /// begrenzen zusätzlich.
    pub parallel: Option<u32>,
}

/// Ein Schritt des Plans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schritt {
    /// Id, eindeutig im Plan.
    pub id: String,
    /// Titel (eine Zeile).
    pub titel: String,
    /// Beschreibung (mehrzeilig).
    pub beschreibung: String,
    /// Ids früherer Schritte, die vorher erfolgreich abgeschlossen sein müssen.
    pub abhaengig_von: Vec<String>,
    /// Erwartete Dateien (relativ zum Arbeitsordner); nur Erwartung, kein Recht.
    pub dateien: Vec<String>,
    /// Abnahmekriterien in Worten (Information für Modell und Mensch).
    pub kriterien: Vec<String>,
    /// Rolle aus der Profildatei; wählt das Modell, nicht die Rechte.
    pub rolle: String,
    /// Nur in Folgeversionen: Schritt wurde in einer früheren Version erledigt.
    pub erledigt: Option<Erledigt>,
}

/// Vermerk eines erledigten Schritts aus einer früheren Version (setzt nur der Proxy).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Erledigt {
    /// Schritt-Task, der den Schritt erledigt hat.
    pub task: String,
    /// SHA-256 des Inhalts des Schritts ([`Schritt::inhalt_sha256`]).
    pub inhalt_sha256: String,
}

/// Task-Id des Schritts `id` im Workflow `workflow`: `<workflow>.schritt-<id>`.
pub fn schritt_task_id(workflow: &str, id: &str) -> String {
    format!("{workflow}.{SCHRITT_PRAEFIX}{id}")
}

/// SHA-256 als 64 Kleinbuchstaben-Hexziffern.
pub(crate) fn sha256_hex(daten: &[u8]) -> String {
    Sha256::digest(daten)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `true`, wenn `s` aus genau 64 Hexziffern in Kleinbuchstaben besteht.
pub(crate) fn ist_sha256(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Schritt {
    /// Inhalt des Schritts ohne den Vermerk `erledigt` (Grundlage von [`Self::inhalt_sha256`]).
    pub fn inhalt(&self) -> Value {
        json!({
            "id": self.id,
            "titel": self.titel,
            "beschreibung": self.beschreibung,
            "abhaengig_von": self.abhaengig_von,
            "dateien": self.dateien,
            "kriterien": self.kriterien,
            "rolle": self.rolle,
        })
    }

    /// SHA-256 der kanonischen Form von [`Self::inhalt`].
    pub fn inhalt_sha256(&self) -> String {
        sha256_hex(proxy_store::canonical_json(&self.inhalt()).as_bytes())
    }

    /// Task-Id dieses Schritts im Workflow `workflow`.
    pub fn task_id(&self, workflow: &str) -> String {
        schritt_task_id(workflow, &self.id)
    }

    fn to_value(&self) -> Value {
        let mut v = self.inhalt();
        v["erledigt"] = match &self.erledigt {
            Some(e) => json!({ "task": e.task, "inhalt_sha256": e.inhalt_sha256 }),
            None => Value::Null,
        };
        v
    }
}

impl Plan {
    /// Vollständige Form (alle Felder; `parallel` nur, wenn angegeben); so wird der Plan
    /// gespeichert und gehasht.
    pub fn to_value(&self) -> Value {
        let mut v = json!({
            "format": FORMAT,
            "task": self.task,
            "version": self.version,
            "vorgaenger": self.vorgaenger,
            "ziel": self.ziel,
            "schritte": self.schritte.iter().map(Schritt::to_value).collect::<Vec<_>>(),
        });
        if let Some(k) = self.parallel {
            v["parallel"] = json!(k);
        }
        v
    }

    /// Grenze K: höchstens so viele Schritte gleichzeitig (ohne Feld `parallel` 1, wie in 4.I-a).
    pub fn k(&self) -> u32 {
        self.parallel.unwrap_or(1)
    }

    /// Kanonisches JSON von [`Self::to_value`].
    pub fn kanonisch(&self) -> String {
        proxy_store::canonical_json(&self.to_value())
    }

    /// SHA-256 der kanonischen Form (Gegenstand der Freigabe `arbeitsplan:<sha256>`).
    pub fn sha256(&self) -> String {
        sha256_hex(self.kanonisch().as_bytes())
    }

    /// Schritt mit der Id `id`.
    pub fn schritt(&self, id: &str) -> Option<&Schritt> {
        self.schritte.iter().find(|s| s.id == id)
    }

    /// Nummer des Schritts `id` in Planreihenfolge, ab 1.
    pub fn nummer(&self, id: &str) -> Option<u32> {
        self.schritte
            .iter()
            .position(|s| s.id == id)
            .and_then(|i| u32::try_from(i + 1).ok())
    }

    /// Anzahl der Schritte.
    pub fn gesamt(&self) -> u32 {
        u32::try_from(self.schritte.len()).unwrap_or(u32::MAX)
    }
}
