//! AP 4.E-a, V-5 (IK-4, IK-2, ADR-019): Stop-Gate als P-B-Operation.
//!
//! Will das Modell einen Zug beenden (letzte Nachricht vom Assistenten ohne Werkzeugaufruf), prüft
//! [`StopGate`] vor dem Stop-Hook von Goose, ob der Task mit den aktuellen Dateien abschließen
//! kann ([`crate::pruefung::Tor`]):
//!
//! - **Kein Prüfplan, Task nicht `RUNNING`, Sitzung ohne Task:** das Gate greift nicht. ADR-051: Hat
//!   das Modell in einer Aufgabe ohne Prüfplan nichts geändert, kommt einmal die Bitte, die Antwort mit
//!   der Aufgabe zu vergleichen ([`crate::antwortabgleich`]).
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
//! - **Mitten im Zug** (MA-02): Kann `build` nichts mehr bewirken (Kontingent oder Stillstand, oder
//!   mehrmals derselbe Fehler ohne geänderte Datei), endet der Zug mit `NOT_VERIFIED`, statt
//!   leerzulaufen ([`crate::ohne_lauf`]). Ruft es nur noch bekannte Ergebnisse ab (ADR-043), prüft
//!   das Gate, als hätte es den Zug beendet.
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
use goose::conversation::message::{Message, MessageContent, SystemNotificationType};
use goose::conversation::{effective_role, Conversation, EffectiveRole};
use goose::session::Session;
use proxy_policy::fs::FsCheck;

use crate::pruefung::{pruefer_fuer, Mitte, Tor, WERKZEUG_VOLL};
#[cfg(doc)]
use crate::pruefung::{MAX_OHNE_ZIEHUNG, STILLSTAND_LAEUFE};
use crate::start::WERKZEUG_VOLL as START_VOLL;
use crate::Bridge;

/// Name der Operation.
pub const NAME: &str = "proxy_stop_gate";
/// Schlüssel der Notiz an Nachrichten, mit denen das Gate einen Zug anhielt.
pub const NOTIZ_ANGEHALTEN: &str = "angehalten";

/// Zusatz an den Benutzer, wenn das Gate den Zug nach einem Leerlauf beendete (ADR-043).
const LEERLAUF: &str = " The model only repeated finished checks, so the proxy ended the turn.";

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

/// Notiz zu einem Ende ohne Nachweis; `None` für andere Entscheidungen.
fn endnotiz(tor: Tor) -> Option<String> {
    match tor {
        Tor::NichtVerifiziert { grund } => Some(format!(
            "Proxy check: the task ends as NOT VERIFIED ({grund})."
        )),
        Tor::Gestoert { grund } => Some(format!(
            "Proxy check could not run ({grund}); the task stays open and cannot be completed \
             without a passing build."
        )),
        _ => None,
    }
}

/// Hat das Modell zuletzt `build` oder `start` aufgerufen und eine Antwort darauf bekommen?
fn nach_pruefaufruf(nachrichten: &[Message]) -> bool {
    let Some(start) = nachrichten
        .iter()
        .rposition(|m| effective_role(m) == EffectiveRole::Assistant)
    else {
        return false;
    };
    let geprueft: Vec<&str> = nachrichten[start]
        .content
        .iter()
        .filter_map(|c| match c {
            MessageContent::ToolRequest(r) => r
                .tool_call
                .as_ref()
                .ok()
                .filter(|call| [WERKZEUG_VOLL, START_VOLL].contains(&call.name.as_ref()))
                .map(|_| r.id.as_str()),
            _ => None,
        })
        .collect();
    nachrichten[start + 1..]
        .iter()
        .flat_map(|m| &m.content)
        .any(|c| matches!(c, MessageContent::ToolResponse(a) if geprueft.contains(&a.id.as_str())))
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
        let nachrichten = messages_since_kickoff(conversation)?;
        let leerlauf = !ends_turn(nachrichten);
        if leerlauf {
            // MA-02: nach `build` ohne möglichen oder nötigen Lauf endet der Zug statt leerzulaufen
            if !nach_pruefaufruf(nachrichten) {
                return not_applicable();
            }
            let pruefer = pruefer_fuer(&self.bridge, &session.id);
            let id = session.id.clone();
            let mitte = tokio::task::spawn_blocking(move || pruefer.mitten_im_zug(&id))
                .await
                .unwrap_or_else(|e| {
                    Mitte::Ende(Tor::Gestoert {
                        grund: format!("the check stopped unexpectedly: {e}"),
                    })
                });
            match mitte {
                Mitte::Weiter => return not_applicable(),
                Mitte::Pruefen => {}
                Mitte::Ende(tor) => {
                    return match endnotiz(tor) {
                        Some(text) => yielded_with([emit.message(notiz(text)).into()]),
                        None => not_applicable(),
                    }
                }
            }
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
                if leerlauf {
                    text.push_str(LEERLAUF);
                }
                yielded_with([emit.message(notiz(text)).into()])
            }
            Tor::NichtVerifiziert { .. } | Tor::Gestoert { .. } => {
                let text = endnotiz(tor).unwrap_or_default();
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
