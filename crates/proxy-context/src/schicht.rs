//! Die Schichten (H-V3): feste Reihenfolge, Inhalt als Zeilen, die als Daten gekennzeichnet sind,
//! und deterministisches Kürzen auf den zugeteilten Platz der Schicht. Der Auftrag ist keine
//! Schicht (AP 4.K-e, ADR-031): Er steht als eigene Nachricht wörtlich im Gespräch.

use proxy_index::text::{sichtbar, zeilen, MAX_ZEILE};

/// Art einer Schicht. Die Reihenfolge von [`Art::ALLE`] ist die Reihenfolge in der Nachricht.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Art {
    /// Aktueller Schritt des Arbeitsplans.
    Plan,
    /// Gültige Memory-Einträge des Arbeitsordners, je Eintrag eine Zeile (AP 4.J-b).
    Wissen,
    /// Geänderte Dateien mit SHA-256 oder Zustand.
    Dateien,
    /// Betroffene Symbole und Ausschnitte (H-V7).
    Ausschnitte,
    /// Verträge der benutzten Bibliotheksfunktionen (H-V7).
    Vertraege,
    /// Letzte Diagnosen (etwa die letzte fehlgeschlagene Prüfung).
    Diagnosen,
}

impl Art {
    /// Alle Schichten in der Reihenfolge der Nachricht.
    pub const ALLE: [Art; 6] = [
        Art::Plan,
        Art::Wissen,
        Art::Dateien,
        Art::Ausschnitte,
        Art::Vertraege,
        Art::Diagnosen,
    ];

    /// Alle Schichten nach Rang (AP 4.K-e, E-V2): In dieser Reihenfolge geht der Platz, den andere
    /// Schichten nicht brauchen, an Schichten mit mehr Bedarf ([`crate::Budget::zuteilen`]).
    pub const RANG: [Art; 6] = [
        Art::Plan,
        Art::Diagnosen,
        Art::Ausschnitte,
        Art::Dateien,
        Art::Vertraege,
        Art::Wissen,
    ];

    /// Name in der Kopfzeile und in Ereignissen.
    pub fn name(self) -> &'static str {
        match self {
            Art::Plan => "plan",
            Art::Wissen => "wissen",
            Art::Dateien => "dateien",
            Art::Ausschnitte => "ausschnitte",
            Art::Vertraege => "vertraege",
            Art::Diagnosen => "diagnosen",
        }
    }

    /// Grundanteil am verfügbaren Budget in Promille (Annahme): So viel bekommt die Schicht immer,
    /// wenn sie es braucht. Die Summe ist 1000 weniger [`crate::budget::FREI_PROMILLE`].
    pub fn anteil(self) -> usize {
        match self {
            Art::Plan => 100,
            Art::Wissen => 100,
            Art::Dateien => 100,
            Art::Ausschnitte => 250,
            Art::Vertraege => 150,
            Art::Diagnosen => 250,
        }
    }

    pub(crate) fn index(self) -> usize {
        self as usize
    }
}

/// Schritt des Arbeitsplans (AP 4.I). Lange Zeilen seines Textes werden umbrochen, nie
/// abgeschnitten (AP 4.K-e).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanSchritt {
    /// Nummer des Schritts, ab 1.
    pub nummer: u32,
    /// Anzahl der Schritte des Plans.
    pub gesamt: u32,
    /// Beschreibung des Schritts.
    pub text: String,
}

/// Ein gültiger Memory-Eintrag, wie ihn der Index zeigt (AP 4.J-b): nur der Titel, den Text liest
/// ein Werkzeug der Bridge. Reihenfolge, Höchstzahl und Gültigkeit bestimmt die Bridge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wissenszeile {
    /// Id des Eintrags (etwa `w7`).
    pub id: String,
    /// Quelle für das Modell (`human` oder `proxy`).
    pub quelle: String,
    /// Tag des Eintrags (`JJJJ-MM-TT`).
    pub datum: String,
    /// Titel.
    pub titel: String,
    /// An Dateien gebunden? Sonst trägt die Zeile den Zusatz `(not bound to files)`.
    pub gebunden: bool,
}

/// Eine geänderte Datei.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Datei {
    /// Pfad im Arbeitsordner.
    pub pfad: String,
    /// `sha256:<hex>` oder ein Zustand wie `fehlt`.
    pub zustand: String,
}

/// Ausschnitt einer Datei.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ausschnitt {
    /// Pfad im Arbeitsordner.
    pub pfad: String,
    /// Nummer der ersten Zeile, ab 1.
    pub erste_zeile: u32,
    /// Text des Ausschnitts.
    pub text: String,
}

/// Zusammenfassung einer Datei, die ein Modell geschrieben hat (H-V8): ungeprüft, nur Daten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zusammenfassung {
    /// Pfad im Arbeitsordner.
    pub pfad: String,
    /// SHA-256 des zusammengefassten Inhalts.
    pub sha256: String,
    /// Stufe des Modells, das sie geschrieben hat (etwa `S1`).
    pub modell: String,
    /// Text der Zusammenfassung.
    pub text: String,
}

/// Vertrag einer Bibliotheksfunktion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vertrag {
    /// Name der Funktion.
    pub name: String,
    /// Text des Vertrags.
    pub text: String,
}

/// Eingabe der Context Engine: fertige Daten, die die Bridge zusammenträgt. Das Crate liest
/// weder Dateien noch den Event Store.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Eingabe {
    /// Aktueller Schritt des Arbeitsplans.
    pub plan: Option<PlanSchritt>,
    /// Gültige Memory-Einträge (AP 4.J-b).
    pub wissen: Vec<Wissenszeile>,
    /// Geänderte Dateien.
    pub dateien: Vec<Datei>,
    /// Ausschnitte.
    pub ausschnitte: Vec<Ausschnitt>,
    /// Zusammenfassungen großer Dateien (in der Schicht der Ausschnitte, nach ihnen).
    pub zusammenfassungen: Vec<Zusammenfassung>,
    /// Verträge.
    pub vertraege: Vec<Vertrag>,
    /// Diagnosen, je Eintrag ein Text.
    pub diagnosen: Vec<String>,
}

/// Einzug des Textes unter einer Zeile, die ihn nennt.
const EINZUG: &str = "  ";

fn mit_einzug(aus: &mut Vec<String>, text: &str) {
    aus.extend(zeilen(text).into_iter().map(|z| format!("{EINZUG}{z}")));
}

/// Teilt eine Zeile in Stücke von höchstens `max` Zeichen, möglichst nach einem Leerzeichen.
/// Aneinandergehängt ergeben sie wieder genau die Zeile.
fn umbrechen(zeile: &str, max: usize) -> Vec<String> {
    let zeichen: Vec<char> = zeile.chars().collect();
    let mut aus = Vec::new();
    let mut ab = 0;
    while zeichen.len() - ab > max {
        let stueck = &zeichen[ab..ab + max];
        let laenge = stueck
            .iter()
            .rposition(|&c| c == ' ')
            .map_or(max, |i| i + 1);
        aus.push(stueck[..laenge].iter().collect());
        ab += laenge;
    }
    aus.push(zeichen[ab..].iter().collect());
    aus
}

/// Rohzeilen der Schicht `art` (noch nicht gekennzeichnet).
pub(crate) fn rohzeilen(e: &Eingabe, art: Art) -> Vec<String> {
    let mut aus = Vec::new();
    match art {
        Art::Plan => {
            if let Some(p) = &e.plan {
                aus.push(format!("step {} of {}", p.nummer, p.gesamt));
                for z in zeilen(&p.text) {
                    for teil in umbrechen(z, MAX_ZEILE - EINZUG.len()) {
                        aus.push(format!("{EINZUG}{teil}"));
                    }
                }
            }
        }
        Art::Wissen => {
            for w in &e.wissen {
                let zusatz = if w.gebunden {
                    ""
                } else {
                    " (not bound to files)"
                };
                aus.push(format!(
                    "{} {} {} {}{zusatz}",
                    w.id, w.quelle, w.datum, w.titel
                ));
            }
        }
        Art::Dateien => {
            for d in &e.dateien {
                aus.push(format!("{} {}", d.pfad, d.zustand));
            }
        }
        Art::Ausschnitte => {
            for a in &e.ausschnitte {
                aus.push(format!("{} from line {}:", a.pfad, a.erste_zeile));
                for (i, z) in zeilen(&a.text).into_iter().enumerate() {
                    let nr = u64::from(a.erste_zeile) + i as u64;
                    aus.push(format!("  {nr}: {z}"));
                }
            }
            for z in &e.zusammenfassungen {
                aus.push(format!(
                    "{} (sha256:{}) summary, unverified, written by model {}:",
                    z.pfad, z.sha256, z.modell
                ));
                mit_einzug(&mut aus, &z.text);
            }
        }
        Art::Vertraege => {
            for v in &e.vertraege {
                aus.push(format!("{}:", v.name));
                mit_einzug(&mut aus, &v.text);
            }
        }
        Art::Diagnosen => {
            for d in &e.diagnosen {
                aus.extend(zeilen(d).into_iter().map(str::to_owned));
            }
        }
    }
    aus
}

/// Kennzeichen jeder Inhaltszeile: eine Zeile mit diesem Anfang ist Datum, nie Anweisung, und
/// sieht nie wie eine Kopfzeile oder der Rahmen aus.
pub const DATEN: &str = "| ";

/// Eine Rohzeile als Daten: Kennzeichen vorne, Steuer- und Formatzeichen sichtbar, gekürzt auf
/// [`MAX_ZEILE`] Zeichen (wie die Werkzeuge von `proxy_index`).
pub(crate) fn als_daten(z: &str) -> String {
    format!("{DATEN}{}", sichtbar(z, MAX_ZEILE))
}

/// Kürzungsvermerk.
pub(crate) fn vermerk(nicht_ganz: usize, gesamt: usize) -> String {
    format!("{DATEN}[truncated by Proxy: {nicht_ganz} of {gesamt} lines not shown in full]")
}

/// Ergebnis von [`kuerzen`]: Zeilen (mit Vermerk), ganz gezeigte Zeilen, gekürzt ja/nein.
pub(crate) struct Gekuerzt {
    pub zeilen: Vec<String>,
    pub ganz: usize,
    pub gekuerzt: bool,
}

fn laenge(z: &str) -> usize {
    z.chars().count()
}

/// Mindestplatz, ab dem eine angeschnittene Zeile noch gezeigt wird.
const MIN_TEIL: usize = 16;

/// Zeichen, die gekennzeichnete Zeilen brauchen (jede Zeile zählt mit ihrem Zeilenumbruch).
pub(crate) fn bedarf(alle: &[String]) -> usize {
    alle.iter().map(|z| laenge(z) + 1).sum()
}

/// Kürzt gekennzeichnete Zeilen auf `platz` Zeichen (gezählt wie in [`bedarf`]).
/// Passt alles, bleibt alles. Sonst: die ersten Zeilen, die ganz passen, dann ein Anfang der
/// nächsten Zeile, wenn noch Platz ist, dann der Vermerk. Das Ergebnis ist nie länger als
/// `platz`, wenn `platz` für den Vermerk reicht (dafür sorgt [`crate::budget::MIN_SCHICHT`]).
pub(crate) fn kuerzen(alle: Vec<String>, platz: usize) -> Gekuerzt {
    let gesamt = alle.len();
    if bedarf(&alle) <= platz {
        return Gekuerzt {
            zeilen: alle,
            ganz: gesamt,
            gekuerzt: false,
        };
    }
    // Platz für den längsten möglichen Vermerk (Zahlen höchstens so lang wie `gesamt`).
    let reserve = laenge(&vermerk(gesamt, gesamt)) + 1;
    let mut rest = platz.saturating_sub(reserve);
    let mut aus = Vec::new();
    let mut ganz = 0;
    for z in &alle {
        let l = laenge(z) + 1;
        if l <= rest {
            aus.push(z.clone());
            rest -= l;
            ganz += 1;
            continue;
        }
        if rest >= MIN_TEIL {
            let teil: String = z.chars().take(rest - 3).collect();
            aus.push(format!("{teil} …"));
        }
        break;
    }
    aus.push(vermerk(gesamt - ganz, gesamt));
    Gekuerzt {
        zeilen: aus,
        ganz,
        gekuerzt: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn umbrechen_verliert_nichts() {
        assert_eq!(umbrechen("", 5), [""]);
        assert_eq!(umbrechen("abcde", 5), ["abcde"]);
        assert_eq!(umbrechen("ab cd ef", 5), ["ab ", "cd ef"]);
        assert_eq!(umbrechen("äöüäöüä", 3), ["äöü", "äöü", "ä"]);
        for text in ["wort ".repeat(300), "ohne".repeat(300), " ".repeat(900)] {
            for max in [1, 2, 7, 398] {
                let teile = umbrechen(&text, max);
                assert_eq!(teile.concat(), text);
                assert!(teile.iter().all(|t| t.chars().count() <= max));
            }
        }
    }
}
