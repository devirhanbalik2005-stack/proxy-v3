//! Die Schichten (H-V3): feste Reihenfolge, Inhalt als Zeilen, die als Daten gekennzeichnet sind,
//! und deterministisches Kürzen auf das Budget der Schicht.

use proxy_index::text::{sichtbar, zeilen, MAX_ZEILE};

/// Art einer Schicht. Die Reihenfolge von [`Art::ALLE`] ist die Reihenfolge in der Nachricht.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Art {
    /// Auftrag des Zuges.
    Auftrag,
    /// Aktueller Schritt des Arbeitsplans (leer bis AP 4.I).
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
    pub const ALLE: [Art; 7] = [
        Art::Auftrag,
        Art::Plan,
        Art::Wissen,
        Art::Dateien,
        Art::Ausschnitte,
        Art::Vertraege,
        Art::Diagnosen,
    ];

    /// Name in der Kopfzeile und in Ereignissen.
    pub fn name(self) -> &'static str {
        match self {
            Art::Auftrag => "auftrag",
            Art::Plan => "plan",
            Art::Wissen => "wissen",
            Art::Dateien => "dateien",
            Art::Ausschnitte => "ausschnitte",
            Art::Vertraege => "vertraege",
            Art::Diagnosen => "diagnosen",
        }
    }

    /// Anteil am verfügbaren Budget in Promille ohne Memory-Einträge (Annahme); die Summe ist
    /// 1000, [`Art::Wissen`] hat dann keinen Anteil.
    pub fn anteil(self) -> usize {
        match self {
            Art::Auftrag => 150,
            Art::Plan => 100,
            Art::Wissen => 0,
            Art::Dateien => 100,
            Art::Ausschnitte => 250,
            Art::Vertraege => 150,
            Art::Diagnosen => 250,
        }
    }

    /// Anteil in Promille, wenn es Memory-Einträge gibt (AP 4.J-b, F-M5): [`Art::Wissen`] bekommt
    /// 100, die Ausschnitte und die Diagnosen geben je 50 ab; die Summe bleibt 1000.
    pub fn anteil_mit_wissen(self) -> usize {
        match self {
            Art::Wissen => 100,
            Art::Ausschnitte | Art::Diagnosen => self.anteil() - 50,
            _ => self.anteil(),
        }
    }

    pub(crate) fn index(self) -> usize {
        self as usize
    }
}

/// Schritt des Arbeitsplans (Schnittstelle für AP 4.I; bis dahin bleibt die Schicht leer).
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
    /// Auftrag des Zuges.
    pub auftrag: String,
    /// Aktueller Schritt des Arbeitsplans.
    pub plan: Option<PlanSchritt>,
    /// Gültige Memory-Einträge (AP 4.J-b); leer: es gelten die Anteile ohne sie.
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

fn mit_einzug(aus: &mut Vec<String>, text: &str) {
    aus.extend(zeilen(text).into_iter().map(|z| format!("  {z}")));
}

/// Rohzeilen der Schicht `art` (noch nicht gekennzeichnet).
pub(crate) fn rohzeilen(e: &Eingabe, art: Art) -> Vec<String> {
    let mut aus = Vec::new();
    match art {
        Art::Auftrag => aus.extend(zeilen(&e.auftrag).into_iter().map(str::to_owned)),
        Art::Plan => {
            if let Some(p) = &e.plan {
                aus.push(format!("step {} of {}", p.nummer, p.gesamt));
                mit_einzug(&mut aus, &p.text);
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

/// Kürzt gekennzeichnete Zeilen auf `platz` Zeichen (jede Zeile zählt mit ihrem Zeilenumbruch).
/// Passt alles, bleibt alles. Sonst: die ersten Zeilen, die ganz passen, dann ein Anfang der
/// nächsten Zeile, wenn noch Platz ist, dann der Vermerk. Das Ergebnis ist nie länger als
/// `platz`, wenn `platz` für den Vermerk reicht (dafür sorgt [`crate::budget::MIN_SCHICHT`]).
pub(crate) fn kuerzen(alle: Vec<String>, platz: usize) -> Gekuerzt {
    let gesamt = alle.len();
    let bedarf: usize = alle.iter().map(|z| laenge(z) + 1).sum();
    if bedarf <= platz {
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
