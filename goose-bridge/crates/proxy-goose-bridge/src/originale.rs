//! AP 4.K-e, E-V1, E-V4 und E-V5 (ADR-031): die ursprünglichen Nachrichten einer Sitzung.
//!
//! Nach einer Verdichtung stellt Goose nur die **letzte** für das Modell sichtbare Nachricht der
//! Benutzerrolle neu (`oi-kit-agent/src/compaction/layout.rs`). Im Proxy ist das oft ein eigener
//! Hinweis oder die Kontextnachricht; der Auftrag stand dann nur noch in der Zusammenfassung des
//! Modells. Dieses Modul bestimmt, welche Nachrichten ursprünglich sind, was davon nach der
//! Zusammenfassung schon dasteht, was fehlt und ob danach alles vollständig ist. Es rechnet nur auf
//! den Nachrichten eines Gesprächs (keine Dateien, kein Netz, kein Event Store); ausgeführt werden
//! die Schritte in [`crate::kontext`].
//!
//! **Ursprünglich** ist die Nachricht, mit der ein Zug beginnt. Der Proxy vergibt ihre ID selbst und
//! setzt eine Notiz [`NOTIZ_ORIGINAL`] mit Art des Zuges und SHA-256 ([`Zugnachricht`]); beides
//! speichert Goose mit der Nachricht, und beides steht im Ereignis [`crate::zug::EREIGNIS_ZUG`].
//! Nachrichten von vor AP 4.K-e haben keine Notiz: dort gilt, was in der Benutzerrolle steht, für den
//! Menschen sichtbar ist und nur aus Text besteht ([`Kennzeichen::Sichtbarkeit`]).
//!
//! **Soll** ([`soll`]): im Ausführungszug alle Nachrichten der Menschen dieser Sitzung in ihrer
//! Reihenfolge (die erste ist der Auftrag), im Schritt- und im PLAN-Zug nur die Nachricht des
//! laufenden Zuges (sie enthält den Auftrag wörtlich; die eines erledigten Schritts kommt nicht
//! zurück).
//!
//! **Kopien** von Goose haben weder die ID noch die Notiz des Originals. Erkannt werden sie am
//! zeichengleichen Text; jede zählt für höchstens ein Original.
//!
//! Alle Schritte leiten sich nur aus dem gespeicherten Gespräch ab. Angehängt wird zuerst,
//! ausgeblendet zuletzt: bricht der Vorgang dazwischen ab, fehlt nichts, und der nächste Durchlauf
//! ergibt denselben Stand.

use std::collections::{BTreeSet, HashMap, HashSet};

use goose::conversation::message::{Message, MessageContent, MessageMetadata};
use proxy_context::ANFANG;
use proxy_sandbox::protokoll::Sha256Hex;
use rmcp::model::Role;
use serde_json::{json, Value};

use crate::kontext::{kennung, NAME, NOTIZ_SCHICHT};
use crate::zug::Zugart;

/// Ereignis je Verdichtung (Status nach der Prüfung) und je Ablehnung (E-V5), ohne Inhalte.
pub const EREIGNIS_ORIGINALE: &str = "goose.originale";
/// Notiz an einer ursprünglichen Nachricht: `{ "art", "sha256" }`.
pub const NOTIZ_ORIGINAL: &str = "original";
/// Notiz an einer Kopie des Proxy: `{ "id", "zusammenfassung" }` (Kennung der Quelle und der
/// Zusammenfassung, nach der sie steht).
pub const NOTIZ_KOPIE: &str = "wiederhergestellt";

/// E-V4: Bytes je Token in der Schätzung (vorsichtig: Text hat im Mittel mehr).
pub const BYTES_JE_TOKEN: usize = 3;
/// E-V4: Die Originale dürfen höchstens diesen Teil des Kontexts belegen (ein Viertel).
pub const ANTEIL_KONTEXT: usize = 4;

pub(crate) fn sha256(text: &str) -> String {
    Sha256Hex::von_bytes(text.as_bytes()).as_str().to_owned()
}

/// Die Nachricht, mit der ein Zug beginnt: Angaben für das Ereignis und den Vergleich.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zugnachricht {
    pub id: String,
    pub art: Zugart,
    /// SHA-256 über den Text, wie Goose ihn speichert.
    pub sha256: String,
    pub zeichen: usize,
}

impl Zugnachricht {
    /// Nachricht mit eigener ID und Notiz. Goose bringt jeden Text beim Anlegen und beim Einlesen in
    /// eine einheitliche Unicode-Form (NFC) und entfernt unsichtbare Unicode-Tags. Entfernte Tags
    /// können Zeichen zusammenrücken, die erst beim nächsten Einlesen verschmelzen; deshalb zweimal.
    /// Danach ändert sich der Text nicht mehr, und der Hash gilt auch nach dem Neuladen.
    pub fn neu(art: Zugart, text: &str) -> (Self, Message) {
        let einmal = Message::user().with_text(text).as_concat_text();
        let mut nachricht = Message::user().with_text(einmal).with_generated_id();
        let text = nachricht.as_concat_text();
        let selbst = Zugnachricht {
            id: nachricht.id.clone().unwrap_or_default(),
            art,
            sha256: sha256(&text),
            zeichen: text.chars().count(),
        };
        nachricht.metadata.set_operation_note(
            NAME,
            NOTIZ_ORIGINAL,
            json!({ "art": art.als_str(), "sha256": selbst.sha256 }),
        );
        (selbst, nachricht)
    }

    /// Feld `nachricht` in [`crate::zug::EREIGNIS_ZUG`] (`phase: beginn`).
    pub fn als_json(&self) -> Value {
        json!({ "id": self.id, "art": self.art.als_str(), "sha256": self.sha256,
                "zeichen": self.zeichen })
    }
}

/// Woran eine ursprüngliche Nachricht erkannt wurde.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kennzeichen {
    /// Notiz des Proxy.
    Notiz,
    /// Sitzung von vor AP 4.K-e: Benutzerrolle, für den Menschen sichtbar.
    Sichtbarkeit,
}

impl Kennzeichen {
    pub fn als_str(self) -> &'static str {
        match self {
            Kennzeichen::Notiz => "notiz",
            Kennzeichen::Sichtbarkeit => "sichtbarkeit",
        }
    }
}

/// Eine ursprüngliche Nachricht im gespeicherten Gespräch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Original {
    pub id: String,
    /// Stelle im Gespräch.
    pub stelle: usize,
    pub kennzeichen: Kennzeichen,
    pub art: String,
    /// SHA-256 des gespeicherten Textes (neu berechnet).
    pub sha256: String,
    /// SHA-256 aus der Notiz.
    pub notiz_sha256: Option<String>,
    pub text: String,
}

impl Original {
    fn als_json(&self) -> Value {
        json!({ "id": self.id, "kennzeichen": self.kennzeichen.als_str(), "art": self.art,
                "sha256": self.sha256, "zeichen": self.text.chars().count() })
    }
}

/// Grund einer Ablehnung (Feld `grund` in [`EREIGNIS_ORIGINALE`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grund {
    /// E-V4: die Originale passen nicht in ihren Teil des Kontexts.
    ZuGross,
    /// Im gespeicherten Gespräch ist die ursprüngliche Nachricht nicht zu finden.
    OriginalFehlt,
    /// Der gespeicherte Text passt nicht zum Hash im Event Store.
    HashAbweichung,
    /// Nach dem Einfügen fehlt etwas, steht doppelt oder in falscher Reihenfolge.
    Unvollstaendig,
}

impl Grund {
    pub fn als_str(self) -> &'static str {
        match self {
            Grund::ZuGross => "zu_gross",
            Grund::OriginalFehlt => "original_fehlt",
            Grund::HashAbweichung => "hash_abweichung",
            Grund::Unvollstaendig => "unvollstaendig",
        }
    }
}

fn nur_text(m: &Message) -> bool {
    !m.content.is_empty()
        && m.content
            .iter()
            .all(|c| matches!(c, MessageContent::Text(_)))
}

fn notiz<'a>(m: &'a Message, schluessel: &str) -> Option<&'a Value> {
    m.metadata.operation_note(NAME, schluessel)
}

/// `m` als ursprüngliche Nachricht, sonst `None`.
fn original(stelle: usize, m: &Message) -> Option<Original> {
    if m.role != Role::User || !m.is_user_visible() || m.is_compaction_summary() {
        return None;
    }
    let (kennzeichen, art, notiz_sha256) = match notiz(m, NOTIZ_ORIGINAL) {
        Some(n) => (
            Kennzeichen::Notiz,
            n["art"].as_str().unwrap_or_default().to_owned(),
            Some(n["sha256"].as_str().unwrap_or_default().to_owned()),
        ),
        None if nur_text(m) && !m.is_turn_context() && !m.metadata.hide_response => (
            Kennzeichen::Sichtbarkeit,
            Zugart::Ausfuehrung.als_str().to_owned(),
            None,
        ),
        None => return None,
    };
    let text = m.as_concat_text();
    Some(Original {
        id: kennung(m),
        stelle,
        kennzeichen,
        art,
        sha256: sha256(&text),
        notiz_sha256,
        text,
    })
}

/// Die Originale, die im Zug mit der Nachricht `aktuell` (ID und Art) vollständig dastehen müssen.
/// Fehlt die Nachricht des laufenden Zuges, ist das Gespräch nicht belegbar vollständig.
pub fn soll(nachrichten: &[Message], aktuell: &str, art: Zugart) -> Result<Vec<Original>, Grund> {
    let alle = nachrichten
        .iter()
        .enumerate()
        .filter_map(|(i, m)| original(i, m));
    let soll: Vec<Original> = match art {
        Zugart::Ausfuehrung => alle.filter(|o| o.art == art.als_str()).collect(),
        Zugart::Schritt | Zugart::Plan => alle.filter(|o| o.id == aktuell).collect(),
    };
    if soll.iter().any(|o| o.id == aktuell) {
        Ok(soll)
    } else {
        Err(Grund::OriginalFehlt)
    }
}

/// E-V4: (Bedarf, Grenze) in Tokens. Gezählt werden Bytes statt Zeichen, damit auch Schriften mit
/// vielen Tokens je Zeichen richtig zählen.
pub fn bedarf(soll: &[Original], kontext_tokens: usize) -> (usize, usize) {
    let bytes: usize = soll.iter().map(|o| o.text.len()).sum();
    (
        bytes.div_ceil(BYTES_JE_TOKEN),
        kontext_tokens / ANTEIL_KONTEXT,
    )
}

/// Hat das Modell seit der Zusammenfassung schon geantwortet (`danach`: die Nachrichten nach ihr)?
/// Wie Goose selbst (`replied_since_last_summary`). Dann wird das Gespräch nicht mehr verändert.
pub fn beantwortet(danach: &[Message]) -> bool {
    danach
        .iter()
        .any(|m| m.role == Role::Assistant && m.metadata.inference.is_some())
}

/// Von wem eine Nachricht nach der Zusammenfassung stammt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Herkunft {
    /// Das Original selbst (es kam erst nach der Zusammenfassung).
    Selbst,
    /// Von Goose neu gestellt.
    Goose,
    /// Vom Proxy eingefügt.
    Proxy,
}

impl Herkunft {
    pub fn als_str(self) -> &'static str {
        match self {
            Herkunft::Selbst => "selbst",
            Herkunft::Goose => "goose",
            Herkunft::Proxy => "proxy",
        }
    }
}

/// Eine für das Modell sichtbare Nachricht nach der Zusammenfassung. `quelle` ist die Stelle ihres
/// Originals im Gespräch (bei einem Hinweis die der Kopie von Goose); aus der Reihenfolge der Quellen
/// folgt die richtige Reihenfolge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Platz {
    stelle: usize,
    quelle: usize,
    herkunft: Herkunft,
}

/// Einordnung aller für das Modell sichtbaren Nachrichten nach der Zusammenfassung.
#[derive(Debug, Default)]
struct Einordnung {
    plaetze: Vec<Platz>,
    /// Überzählige Kopien, Nachrichten früherer Schritte und frühere Kontextnachrichten.
    entbehrlich: Vec<usize>,
}

fn einordnen(nachrichten: &[Message], ab: usize, k: &str, soll: &[Original]) -> Einordnung {
    let andere: Vec<Original> = nachrichten
        .iter()
        .enumerate()
        .filter_map(|(i, m)| original(i, m))
        .filter(|o| !soll.iter().any(|s| s.stelle == o.stelle))
        .collect();
    let mut e = Einordnung::default();
    let mut belegt: HashSet<usize> = HashSet::new();
    // Ohne ID und ohne Notiz: erst nach allen sicheren Zuordnungen am Text vergleichen
    let mut offen: Vec<usize> = Vec::new();
    for (i, m) in nachrichten.iter().enumerate().skip(ab) {
        if !m.is_agent_visible()
            || m.role != Role::User
            || m.is_turn_context()
            || m.is_tool_response()
            || m.is_compaction_summary()
            || m.metadata.hide_response
            || notiz(m, NOTIZ_SCHICHT).is_some()
        {
            continue;
        }
        let platz = |quelle, herkunft| Platz {
            stelle: i,
            quelle,
            herkunft,
        };
        if soll.iter().any(|o| o.stelle == i) {
            belegt.insert(i);
            e.plaetze.push(platz(i, Herkunft::Selbst));
        } else if let Some(n) = notiz(m, NOTIZ_KOPIE) {
            let id = n["id"].as_str().unwrap_or_default();
            let quelle = soll.iter().find(|o| o.id == id).map(|o| o.stelle);
            if n["zusammenfassung"] != k || andere.iter().any(|o| o.id == id) {
                e.entbehrlich.push(i);
            } else if let Some(quelle) = quelle {
                belegt.insert(quelle);
                e.plaetze.push(platz(quelle, Herkunft::Proxy));
            } else {
                // Ein Hinweis: Quelle ist die (ausgeblendete) Kopie von Goose
                let quelle = nachrichten[ab..]
                    .iter()
                    .position(|q| kennung(q) == id)
                    .map_or(i, |p| ab + p);
                e.plaetze.push(platz(quelle, Herkunft::Proxy));
            }
        } else if andere.iter().any(|o| o.stelle == i) {
            e.entbehrlich.push(i);
        } else {
            offen.push(i);
        }
    }
    for i in offen {
        let m = &nachrichten[i];
        let text = m.as_concat_text();
        let kopie = !m.is_user_visible() && nur_text(m);
        // Vom letzten zum ersten: Goose stellt die letzte Nachricht neu
        let frei = soll
            .iter()
            .rev()
            .find(|o| kopie && o.text == text && !belegt.contains(&o.stelle));
        if let Some(o) = frei {
            belegt.insert(o.stelle);
            e.plaetze.push(Platz {
                stelle: i,
                quelle: o.stelle,
                herkunft: Herkunft::Goose,
            });
        } else if kopie
            && (soll.iter().chain(&andere).any(|o| o.text == text) || text.starts_with(ANFANG))
        {
            e.entbehrlich.push(i);
        } else {
            // Der letzte Hinweis des Proxy, den Goose neu gestellt hat
            e.plaetze.push(Platz {
                stelle: i,
                quelle: i,
                herkunft: Herkunft::Goose,
            });
        }
    }
    e.plaetze.sort_by_key(|p| p.stelle);
    e
}

/// Was zu tun ist, damit nach der Zusammenfassung alles genau einmal und in der richtigen
/// Reihenfolge steht: zuerst anhängen, dann ausblenden.
#[derive(Debug, Default)]
pub struct Schritte {
    /// Neue Nachrichten nur für das Modell, in dieser Reihenfolge.
    pub anhaengen: Vec<Message>,
    /// Stellen der Nachrichten, die das Modell nicht mehr sehen soll.
    pub ausblenden: Vec<usize>,
}

impl Schritte {
    pub fn leer(&self) -> bool {
        self.anhaengen.is_empty() && self.ausblenden.is_empty()
    }
}

/// Neue Nachricht nur für das Modell, die beim Neuladen hinter allen vorhandenen steht (Goose ordnet
/// nach Zeitpunkt und Folge).
pub fn nur_fuer_modell(nachrichten: &[Message]) -> Message {
    let mut m = Message::user().with_metadata(MessageMetadata::agent_only());
    if let Some(spaeteste) = nachrichten.iter().map(|m| m.created).max() {
        m.created = m.created.max(spaeteste);
    }
    m
}

/// Schritte zur Zusammenfassung mit der Kennung `k`; `ab` ist die Stelle nach ihr.
pub fn herstellen(nachrichten: &[Message], ab: usize, k: &str, soll: &[Original]) -> Schritte {
    let e = einordnen(nachrichten, ab, k, soll);
    // Ziel: Quellen in der Reihenfolge des Gesprächs. Originale von vor der Zusammenfassung kommen
    // damit vor dem Hinweis, neue Nachrichten eines Menschen bleiben dahinter.
    let ziel: BTreeSet<usize> = soll
        .iter()
        .map(|o| o.stelle)
        .chain(e.plaetze.iter().map(|p| p.quelle))
        .collect();
    let mut ziel = ziel.into_iter().peekable();
    let mut ausblenden = e.entbehrlich;
    for p in &e.plaetze {
        if ziel.peek() == Some(&p.quelle) {
            ziel.next();
        } else {
            ausblenden.push(p.stelle);
        }
    }
    ausblenden.sort_unstable();
    let anhaengen = ziel
        .map(|quelle| {
            let q = &nachrichten[quelle];
            let mut kopie = q
                .agent_visible_content()
                .content
                .into_iter()
                .fold(nur_fuer_modell(nachrichten), Message::with_content);
            kopie.metadata.set_operation_note(
                NAME,
                NOTIZ_KOPIE,
                json!({ "id": kennung(q), "zusammenfassung": k }),
            );
            kopie
        })
        .collect();
    Schritte {
        anhaengen,
        ausblenden,
    }
}

/// Hashes der gespeicherten Originale gegen den Event Store (`store`: Nachrichten-ID und SHA-256 aus
/// [`crate::zug::EREIGNIS_ZUG`]). Nachrichten ohne Notiz (von vor AP 4.K-e) haben dort keinen.
pub fn hashes_pruefen(soll: &[Original], store: &HashMap<String, String>) -> Result<(), Grund> {
    let gleich = soll.iter().all(|o| match &o.notiz_sha256 {
        None => true,
        Some(n) => *n == o.sha256 && store.get(&o.id) == Some(&o.sha256),
    });
    if gleich {
        Ok(())
    } else {
        Err(Grund::HashAbweichung)
    }
}

/// Bestätigte Vollständigkeit.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Befund {
    /// Je Original: Herkunft der Nachricht, die das Modell sieht, und ihre Kennung.
    pub stellen: Vec<(Herkunft, String)>,
    /// Kopien von Goose, die an falscher Stelle standen und durch eigene ersetzt sind.
    pub von_goose_ersetzt: usize,
}

impl Befund {
    fn anzahl(&self, h: Herkunft) -> usize {
        self.stellen.iter().filter(|(x, _)| *x == h).count()
    }
}

/// Nachprüfen am gespeicherten Gespräch: jedes Original genau einmal, zeichengleich und in der
/// richtigen Reihenfolge. Die Hashes prüft [`hashes_pruefen`].
pub fn nachpruefen(
    nachrichten: &[Message],
    ab: usize,
    k: &str,
    soll: &[Original],
) -> Result<Befund, Grund> {
    if !herstellen(nachrichten, ab, k, soll).leer() {
        return Err(Grund::Unvollstaendig);
    }
    // Zweiter Weg, ohne die Einordnung: die Texte, die das Modell nach der Zusammenfassung in der
    // Benutzerrolle sieht (ohne Kontextnachrichten und Zugkontext), enthalten die Folge der
    // Originale genau einmal.
    let gesehen: Vec<String> = nachrichten[ab..]
        .iter()
        .filter(|m| {
            m.is_agent_visible()
                && m.role == Role::User
                && !m.is_turn_context()
                && notiz(m, NOTIZ_SCHICHT).is_none()
        })
        .map(Message::as_concat_text)
        .filter(|t| soll.iter().any(|o| o.text == *t))
        .collect();
    if !gesehen.iter().eq(soll.iter().map(|o| &o.text)) {
        return Err(Grund::Unvollstaendig);
    }
    let plaetze = einordnen(nachrichten, ab, k, soll).plaetze;
    let stellen = soll
        .iter()
        .map(|o| {
            plaetze
                .iter()
                .find(|p| p.quelle == o.stelle)
                .map(|p| (p.herkunft, kennung(&nachrichten[p.stelle])))
                .ok_or(Grund::Unvollstaendig)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let von_goose_ersetzt = nachrichten[ab..]
        .iter()
        .filter(|m| {
            m.role == Role::User
                && !m.is_agent_visible()
                && !m.is_user_visible()
                && !m.metadata.hide_response
                && notiz(m, NOTIZ_KOPIE).is_none()
                && notiz(m, NOTIZ_SCHICHT).is_none()
                && nur_text(m)
        })
        .filter(|m| {
            let t = m.as_concat_text();
            soll.iter().any(|o| o.text == t)
        })
        .count();
    Ok(Befund {
        stellen,
        von_goose_ersetzt,
    })
}

/// Inhalt von [`EREIGNIS_ORIGINALE`]: Status, Anzahlen, IDs und Hashes, nie Texte. Sitzung, Anlass,
/// Zusammenfassung und Nummer trägt der Aufrufer ein.
pub fn ereignis(soll: &[Original], ergebnis: Result<&Befund, Grund>) -> Value {
    let mut liste: Vec<Value> = soll.iter().map(Original::als_json).collect();
    let mut v = json!({
        "status": if ergebnis.is_ok() { "vollstaendig" } else { "abgelehnt" },
        "grund": ergebnis.err().map(Grund::als_str),
        "erwartet": soll.len(),
    });
    if let Ok(b) = ergebnis {
        for (o, (herkunft, id)) in liste.iter_mut().zip(&b.stellen) {
            o["herkunft"] = json!(herkunft.als_str());
            o["id_kopie"] = json!((*herkunft != Herkunft::Selbst).then_some(id));
        }
        v["von_goose"] = json!(b.anzahl(Herkunft::Goose));
        v["eingefuegt"] = json!(b.anzahl(Herkunft::Proxy));
        v["selbst"] = json!(b.anzahl(Herkunft::Selbst));
        v["von_goose_ersetzt"] = json!(b.von_goose_ersetzt);
    }
    v["originale"] = json!(liste);
    v
}
