//! AP 4.E-a, V-5 (IK-4, IK-2, ADR-019): Stop-Gate als P-B-Operation.
//!
//! Will das Modell einen Zug beenden (letzte Nachricht vom Assistenten ohne Werkzeugaufruf), prüft
//! [`StopGate`] vor dem Stop-Hook von Goose, ob der Task mit den aktuellen Dateien abschließen
//! kann ([`crate::pruefung::Tor`]):
//!
//! - **Kein Prüfplan, Task nicht `RUNNING`, Sitzung ohne Task:** das Gate greift nicht.
//! - **PASS:** für jedes Rezept des freigegebenen Plans ein bestandener Prüflauf zum aktuellen
//!   Dateistand (vorhanden oder jetzt gezogen). Ereignis `goose.stop_gate` mit den Nachweisen; der
//!   Zug endet, der Task bleibt `RUNNING` und kann mit dem Nachweis `pruefplan` abschließen
//!   (F-E4). AP 4.K-d, V3: Hat das Modell keine Datei geändert, kommt vorher eine Rückfrage, danach
//!   `NOT_VERIFIED`; geänderte Dateien, die kein Rezept liest, stehen als Warnung dabei.
//! - **FAIL:** Diagnosen gehen als Nachricht nur für das Modell zurück, der Zug geht weiter. Die
//!   Rundengrenze ist das freigegebene Kontingent (8 Läufe, `MAX_CHECK_RUNS`; bei einem Arbeitsplan
//!   8 je Schritt, zusammen höchstens 32, AP 4.K-d V5).
//! - **IK-2:** dieselben Fehler in [`STILLSTAND_LAEUFE`] Läufen in Folge, oder nur noch ein Lauf
//!   übrig: zuerst eine Lagemeldung (`goose.lagemeldung`); kommen dieselben Fehler danach noch
//!   einmal oder ist das Kontingent verbraucht, endet der Task mit `NOT_VERIFIED` und Nachweis.
//! - **Ohne Ziehung angehalten** (Dateien unverändert seit einem Lauf, der mit Compiler-Diagnosen
//!   scheiterte; nicht lesbar; Auftrag ungültig): höchstens [`MAX_OHNE_ZIEHUNG`]-mal in Folge,
//!   dann `NOT_VERIFIED`. Ohne Diagnosen (etwa ein Absturz von GCC) wird neu gebaut.
//! - **Kein Lauf möglich** (Plan nicht freigegeben, abgelaufen, verbraucht; kein Broker unter
//!   Linux und macOS, D-E4): `NOT_VERIFIED` (fail closed).
//!
//! Alle Zähler stehen im Event Store des Task (Prüf-Tasks, Ereignisse), nicht im Gespräch: Grenzen
//! je Task, auch über mehrere Züge.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use goose::agents::state_machine::{
    applied, ends_turn, messages_since_kickoff, not_applicable, yielded_with, Emitter, GooseEffect,
    Operation, OperationResult,
};
use goose::conversation::message::{Message, SystemNotificationType};
use goose::conversation::Conversation;
use goose::session::Session;
use proxy_policy::fs::FsCheck;

use crate::pruefung::{pruefer_fuer, Tor};
#[cfg(doc)]
use crate::pruefung::{MAX_OHNE_ZIEHUNG, STILLSTAND_LAEUFE};
use crate::Bridge;

/// Name der Operation.
pub const NAME: &str = "proxy_stop_gate";
/// Schlüssel der Notiz an Nachrichten, mit denen das Gate einen Zug anhielt.
pub const NOTIZ_ANGEHALTEN: &str = "angehalten";

/// Das Stop-Gate einer Bridge (siehe Modul).
pub struct StopGate<F: FsCheck> {
    bridge: Bridge<F>,
}

impl<F: FsCheck> StopGate<F> {
    pub fn new(bridge: Bridge<F>) -> Self {
        StopGate { bridge }
    }
}

/// Hinweis an den Benutzer (nicht an das Modell) am Ende eines Zuges.
pub(crate) fn notiz(text: String) -> Message {
    Message::assistant().with_system_notification(SystemNotificationType::InlineMessage, text)
}

#[async_trait]
impl<F: FsCheck + Send + Sync + 'static> Operation<Session, GooseEffect> for StopGate<F> {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(
        &self,
        session: &Session,
        conversation: &Conversation,
        emit: &Emitter,
    ) -> Result<OperationResult<GooseEffect>> {
        if !ends_turn(messages_since_kickoff(conversation)?) {
            return not_applicable();
        }
        let pruefer = pruefer_fuer(&self.bridge, &session.id);
        // Prüfen blockiert (Event Store, Broker): eigener Thread; ein Abbruch des Zuges gilt
        // zwischen den Schritten der Kette.
        let abbruch = Arc::new(AtomicBool::new(false));
        let mut job = tokio::task::spawn_blocking({
            let abbruch = Arc::clone(&abbruch);
            let id = session.id.clone();
            move || pruefer.tor(&id, &abbruch)
        });
        let mut gemeldet = false;
        let tor = loop {
            tokio::select! {
                r = &mut job => break r,
                _ = emit.cancelled(), if !gemeldet => {
                    abbruch.store(true, Ordering::SeqCst);
                    gemeldet = true;
                }
            }
        }
        .unwrap_or_else(|e| Tor::Gestoert {
            grund: format!("the check stopped unexpectedly: {e}"),
        });
        match tor {
            Tor::Frei => not_applicable(),
            Tor::Bestanden {
                nachweise,
                warnungen,
            } => {
                let n = nachweise.len();
                let mut text = format!(
                    "Proxy check passed: the current files build ({n} recipe{}).",
                    if n == 1 { "" } else { "s" }
                );
                for w in &warnungen {
                    text.push_str(&format!(" Warning: {w}."));
                }
                yielded_with([emit.message(notiz(text)).into()])
            }
            Tor::NichtVerifiziert { grund } => {
                let text = format!("Proxy check: the task ends as NOT VERIFIED ({grund}).");
                yielded_with([emit.message(notiz(text)).into()])
            }
            Tor::Gestoert { grund } => {
                let text = format!(
                    "Proxy check could not run ({grund}); the task stays open and cannot be \
                     completed without a passing build."
                );
                yielded_with([emit.message(notiz(text)).into()])
            }
            Tor::Weiter {
                text,
                hinweis,
                ziehung,
            } => {
                let mut nachricht = Message::user().with_text(text).agent_only();
                self.set_message_meta(
                    &mut nachricht,
                    NOTIZ_ANGEHALTEN,
                    serde_json::json!({ "ziehung": ziehung }),
                );
                emit.message(notiz(hinweis));
                applied([nachricht.into()])
            }
        }
    }
}
