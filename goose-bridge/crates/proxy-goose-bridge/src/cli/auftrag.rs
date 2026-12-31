//! AP 4, Schritt 5 (Plan `ap4/AP4_SCHRITT5_PLAN.md`, ADR-036): `proxy-goose projekt neu`, `auftrag`
//! und `bericht`, der Weg für Menschen, die nicht Befehl für Befehl arbeiten wollen.
//!
//! `auftrag` ist **keine zweite Logik**: Es ruft die vorhandenen Befehle mit denselben Argumenten
//! auf, die ein Mensch tippen würde ([`Fuehrung::rufen`]), und entscheidet allein nach dem Stand im
//! Event Store, welcher als nächster kommt ([`Fuehrung::ablaufen`]). Deshalb setzt derselbe Befehl
//! nach jedem Abbruch an der richtigen Stelle fort. Alle Prüfungen (Freigaben, Prüfplan, Stop-Gate)
//! liegen dort, wo sie immer lagen.
//!
//! **Ein Schritt zuerst** (ADR-041): Jeder Auftrag beginnt mit einem Plan aus einem einzigen Schritt,
//! den der Proxy vorlegt ([`Fuehrung::planen`]). Erst wenn der nicht fertig wird oder der Mensch ihn
//! ablehnt, plant das Modell, was noch offen ist ([`crate::planform`]).
//!
//! **Zustimmen.** Arbeitsplan und Prüfplan stehen in einer Frage, und `ja` genügt (ADR-041). Es gilt für
//! genau die gezeigten Pläne: An `arbeitsplan freigeben` und `plan freigeben` geht immer der ganze
//! SHA-256, den der Mensch gerade gesehen hat; beide Befehle vergleichen ihn mit dem Event Store. Ein
//! `ja`, das schon getippt war, bevor die Frage dastand, zählt nicht ([`BEDENKZEIT`]). `ja` mit den
//! ersten [`CODE_ZEICHEN`] Zeichen eines der beiden SHA-256 gilt weiter. Jede andere Eingabe entscheidet
//! nichts, auch keine Eingabe. Für Eingriffe am Broker (`broker einrichten`, `broker recover`) bleibt es
//! bei 16 Zeichen und dem eigenen Befehl; `auftrag` nennt ihn nur.
//!
//! **Außerhalb des Projekts** (Schritt 6b, ADR-038, nur mit `zugriff = laufwerk`): Will das Modell dort
//! oder in einer Datei mit Startwirkung schreiben, endet sein Zug, und `auftrag` fragt mit vollem Pfad
//! und verlangt `ja` mit dem Code ([`Fuehrung::zugriff_entscheiden`]). Danach geht derselbe Schritt
//! weiter. Pausiert der Mensch, bleibt die Frage offen und kommt beim nächsten Aufruf wieder.
//!
//! Das Gespräch steht auf der Fehlerausgabe, der Bericht auf der Standardausgabe und als Datei neben
//! dem Event Store. Texte des Modells sind gesäubert und mit `| ` gekennzeichnet
//! ([`crate::bericht::saeubern`]), damit sie keine Frage des Proxy vortäuschen.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use proxy_sandbox::prueflauf::{freigabe_lesen, Fehlerart};
use proxy_sandbox::pruefplan::{PlanZiel, Pruefplan};
use proxy_tasks::{ApprovalStatus, Principal, WriteAccessRequest, MAX_WRITE_ACCESS_REQUESTS};
use serde_json::{json, Value};

use super::{
    begrenzt_lesen, lesend, mensch, noetig, optionen, profile_lesen, wert, BrokerQuelle, Optionen,
};
use crate::arbeitsplan::{self, MAX_AUFTRAG, MAX_GRUND};
use crate::bereiche::{self, Bereiche};
use crate::bericht::{self, fremde_zeilen, ortszeit, saeubern, Ergebnis, FREMD};
use crate::einsicht;
use crate::einstellungen::{self, Diagnose, Einstellungen};
use crate::projekt::{self, zeige, Bauart, Projekt, ORDNER};
use crate::zug::MODELLFEHLER;

/// So viele Zeichen des SHA-256 tippt der Mensch hinter `ja`, wo eine Frage sie verlangt.
pub const CODE_ZEICHEN: usize = 4;
/// Kommt ein `ja` ohne Code schneller, stand es schon in der Eingabe, bevor die Frage zu lesen war.
pub const BEDENKZEIT: Duration = Duration::from_millis(200);
/// So oft fragt der Ablauf nach, bevor er ohne Entscheidung anhält.
const VERSUCHE: usize = 3;
/// Rolle der Planung in der Profildatei.
const ROLLE_PLANER: &str = "planer";
/// Rolle für den Plan mit einem Schritt.
const ROLLE_CODER: &str = "coder";
/// Längster Titel aus der ersten Zeile des Auftrags.
const MAX_TITEL: usize = 80;
/// Höchstens so viele Zeilen einer Antwort des Modells.
const MAX_ANTWORT_ZEILEN: usize = 12;
/// Wahl, wenn die Planung ohne gültigen Plan endete.
const WEITER_PLANEN: [(&str, &str); 3] = [
    ("weiter", "das Modell noch einmal planen lassen"),
    ("einfach", "den Rest als einen einzigen Schritt nehmen"),
    ("pause", "anhalten, der Auftrag bleibt offen"),
];
/// Beschreibung des Schritts, mit dem ein Auftrag beginnt.
const GANZER_AUFTRAG: &str =
    "Setze den ganzen Auftrag um, mit einem Testprogramm in tests für das \
neue Verhalten.";
/// Wie [`GANZER_AUFTRAG`], wenn CMake oder Cargo das Projekt baut.
const GANZER_AUFTRAG_KOMMANDO: &str =
    "Setze den ganzen Auftrag um, mit Tests für das neue Verhalten, die das Prüfkommando ausführt.";
/// Beschreibung des Schritts nach einem Nein zu den Dateien der Arbeitskopie (ADR-049).
const WEITER_NACH_NEIN: &str = "Der Mensch hat die Änderungen an Baudateien oder die Löschungen \
abgelehnt. In der Arbeitskopie steht noch alles so da. Nimm zurück, was er nicht will, und setze den \
Auftrag ohne das um.";
/// Beschreibung des Schritts, der nach einem Halt weitermacht (ADR-043).
const WEITER_NACH_HALT: &str = "Der vorige Schritt endete ohne bestandenen Prüflauf. Die Dateien sind \
so, wie er sie hinterließ. Baue zuerst, behebe den ersten Fehler und setze dann den ganzen Auftrag zu \
Ende um, mit einem Testprogramm in tests für das neue Verhalten.";
/// Der Ablauf wartete auf den Menschen: `frage` (Stelle im Ablauf), `antwort` (das gewählte Wort,
/// `keine`, oder bei einer Begründung `text` und `leer`), `dauer_ms`. Der Zeitpunkt ist die Antwort.
pub const EREIGNIS_RUECKFRAGE: &str = "goose.rueckfrage";
/// Grund für einen neuen Plan nach einem Halt.
const OHNE_PRUEFLAUF: &str = "Der Schritt endete ohne bestandenen Prüflauf.";
/// Exit-Code, wenn der Auftrag nicht fertig und geprüft endete.
pub const NICHT_FERTIG: i32 = 3;

pub(super) const AUFTRAG: &[&str] = &["projekt", "einstellungen", "auftrag-datei", "von"];

/// `projekt neu --ordner <Ordner>`
pub(super) fn projekt_neu(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["ordner"])?;
    let (p, a) = projekt::anlegen(Path::new(noetig(&o, "ordner")?))?;
    let mut t = format!("Projekt {} in {}\n", p.name, zeige(&p.ordner));
    for n in &a.neu {
        t.push_str(&format!("  neu: {n}\n"));
    }
    for n in &a.vorhanden {
        t.push_str(&format!("  schon da, unverändert: {n}\n"));
    }
    if a.eigener_quelltext {
        t.push_str("Das Projekt hat schon eigenen Quelltext, deshalb kam kein Beispiel dazu.\n");
    }
    for m in p.maengel()? {
        t.push_str(&format!("Hinweis: {m}\n"));
    }
    t.push_str(&format!(
        "Weiter mit: proxy-goose auftrag --projekt {}\n",
        in_anfuehrung(&zeige(&p.ordner))
    ));
    write!(out, "{t}").map_err(|e| e.to_string())?;
    Ok(0)
}

/// `bericht (--db <Datei> | --einstellungen <Datei>) (--projekt <Ordner> | --task <id>)`: nur lesen.
pub(super) fn bericht(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "einstellungen", "projekt", "task"])?;
    let db = match (wert(&o, "db"), wert(&o, "einstellungen")) {
        (Some(_), Some(_)) => return Err("--db oder --einstellungen, nicht beides.".into()),
        (Some(db), None) => PathBuf::from(db),
        (None, e) => einstellungen::lesen(e.map(Path::new))?.event_store,
    };
    if !db.is_file() {
        return Err(format!("Den Event Store {} gibt es nicht.", zeige(&db)));
    }
    let tm = lesend(&db)?;
    let wf = match (wert(&o, "task"), wert(&o, "projekt")) {
        (Some(t), None) => t.to_owned(),
        (None, Some(p)) => {
            let p = Projekt::oeffnen(Path::new(p))?;
            projekt::auftraege(&tm, &p.ordner)?
                .pop()
                .map(|t| t.id)
                .ok_or_else(|| format!("Zu {} gibt es noch keinen Auftrag.", zeige(&p.ordner)))?
        }
        _ => return Err("--projekt oder --task ist nötig, nicht beides.".into()),
    };
    let mut text = bericht::erstellen(&tm, &wf)?.text()?;
    text.push_str(&einsicht::abschnitt(
        &tm,
        &wf,
        &verzeichnis(&db, &wf)?,
        einsicht::Art::Lesen,
    ));
    write!(out, "{text}").map_err(|e| e.to_string())?;
    Ok(0)
}

/// Einstellungen aus den Optionen von `auftrag` (auch für die Umgebung vor dem Start).
pub(super) fn einstellungen_aus(o: &Optionen<'_>) -> Result<Einstellungen, String> {
    einstellungen::lesen(wert(o, "einstellungen").map(Path::new))
}

/// `auftrag --projekt <Ordner> [--einstellungen <Datei>] [--auftrag-datei <Datei>] [--von <Name>]`
pub(super) fn auftrag(
    args: &[String],
    eingabe: Option<&mut dyn BufRead>,
    out: &mut dyn Write,
    err: &mut dyn Write,
    quelle: &dyn BrokerQuelle,
) -> Result<i32, String> {
    let o = optionen(args, AUFTRAG)?;
    let eingabe = eingabe.ok_or("Dieser Befehl braucht einen Menschen an der Eingabe.")?;
    let e = einstellungen_aus(&o)?;
    let mut projekt = Projekt::oeffnen(Path::new(noetig(&o, "projekt")?))?;
    let datei = einstellungen::ort(wert(&o, "einstellungen").map(Path::new))?;
    if let Some(a) = &e.arbeitsordner {
        projekt = projekt.im_arbeitsordner(a)?;
        eigene_dateien_draussen(projekt.arbeitsbereich.as_deref().unwrap_or(a), &e, &datei)?;
    }
    let bereiche = super::zugriff::ermitteln(&e, &datei)?;
    if let Some(b) = &bereiche {
        b.projekt_frei(&projekt.ordner)?;
        projekt.laufwerk = true;
    }
    // ADR-049: Mit Projekt-Shell baut CMake oder Cargo; ohne sie ändert sich nichts
    let bauart = if e.shell {
        Bauart::von(&projekt.ordner)
    } else {
        Bauart::C
    };
    if bauart == Bauart::C && !ORDNER.iter().any(|o| projekt.ordner.join(o).is_dir()) {
        return Err(format!(
            "In {ordner} gibt es keinen der Ordner app, src und tests. Legen Sie zuerst die \
             Vorlage an:\n  proxy-goose projekt neu --ordner {pfad}",
            ordner = zeige(&projekt.ordner),
            pfad = in_anfuehrung(&zeige(&projekt.ordner)),
        ));
    }
    let von = mensch(wert(&o, "von").or(e.von.as_deref()))?;
    let mut f = Fuehrung {
        e,
        projekt,
        bauart,
        bereiche,
        von,
        eingabe,
        out,
        err,
        quelle,
    };
    f.vorpruefung()?;
    let wf = match f.offener_auftrag()? {
        Offen::Keiner => f.neuer_auftrag(wert(&o, "auftrag-datei"))?,
        Offen::Weiter(wf) => {
            if wert(&o, "auftrag-datei").is_some() {
                f.sagen("Die Datei aus --auftrag-datei bleibt ungelesen: Zuerst kommt der offene Auftrag.")?;
            }
            wf
        }
        Offen::Abgebrochen(wf) => return f.berichten(&wf),
        Offen::Bleibt => return Ok(NICHT_FERTIG),
    };
    match f.ablaufen(&wf) {
        Ok(()) => f.berichten(&wf),
        Err(g) => {
            f.sagen(&format!("\nAngehalten: {g}"))?;
            f.berichten(&wf)?;
            Ok(1)
        }
    }
}

/// Keine Datei des Proxy liegt im Arbeitsordner `a` (Schritt 6, ADR-037): Dort schreibt das Modell in
/// jedem Projekt, und der Proxy soll sich über einen Auftrag nie selbst ändern.
fn eigene_dateien_draussen(a: &Path, e: &Einstellungen, datei: &Path) -> Result<(), String> {
    let programm = std::env::current_exe().map_err(|e| format!("Programmdatei: {e}"))?;
    for (was, p) in [
        ("das Programm proxy-goose", programm.as_path()),
        ("die Einstellungsdatei", datei),
        ("der Event Store", &e.event_store),
        ("das Modellprofil", &e.modellprofil),
        ("der Broker", &e.broker),
        ("die Konfiguration des Brokers", &e.broker_konfig),
        ("der Prüfling", &e.pruefling),
    ] {
        let echt = projekt::echter_pfad(p);
        if echt.starts_with(a) {
            return Err(format!(
                "Im Arbeitsordner {} liegt {was} ({}). Nehmen Sie als Arbeitsordner einen eigenen \
                 Ordner, in dem nur Ihre Projekte liegen.",
                zeige(a),
                zeige(&echt)
            ));
        }
    }
    Ok(())
}

/// Ordner des Auftrags `wf` neben dem Event Store.
fn verzeichnis(event_store: &Path, wf: &str) -> Result<PathBuf, String> {
    let oben = event_store
        .parent()
        .ok_or("event_store hat keinen Ordner.")?;
    Ok(oben.join("auftraege").join(wf))
}

/// Wert für eine Befehlszeile, die der Mensch kopiert.
fn in_anfuehrung(w: &str) -> String {
    format!("\"{w}\"")
}

/// Offener Auftrag im Projekt und was der Mensch damit tun will.
enum Offen {
    Keiner,
    Weiter(String),
    Abgebrochen(String),
    Bleibt,
}

/// Ordnet einer Eingabe (ohne Leerraum außen) und der Zeit seit der Frage eines der Worte zu. `Err`: Die
/// Eingabe zählt aus diesem Grund nicht.
type Lesen<'a> = dyn Fn(&str, Duration) -> Result<Option<usize>, &'static str> + 'a;

/// Was `ja` in einer Frage braucht.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zusage<'s> {
    /// `ja` genügt nach [`BEDENKZEIT`]; mit dem Code eines dieser SHA-256 gilt es sofort.
    Einfach(&'s [&'s str]),
    /// Nur `ja` mit dem Code dieses SHA-256.
    MitCode(&'s str),
}

/// Entscheidung über einen Plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Antwort {
    Ja,
    Nein,
    /// Keine Entscheidung: `pause`, keine passende Eingabe oder Ende der Eingabe.
    Pause,
}

struct Fuehrung<'a> {
    e: Einstellungen,
    projekt: Projekt,
    bauart: Bauart,
    /// Bestimmt beim Start; `None`: Das Modell bleibt im Projekt.
    bereiche: Option<Bereiche>,
    von: String,
    eingabe: &'a mut dyn BufRead,
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
    quelle: &'a dyn BrokerQuelle,
}

/// Gescheiterter Aufruf eines vorhandenen Befehls.
struct Fehlschlag {
    text: String,
    /// Ausgabe des Befehls, falls er eine hatte.
    ausgabe: Value,
}

impl From<Fehlschlag> for String {
    fn from(f: Fehlschlag) -> String {
        f.text
    }
}

impl Fuehrung<'_> {
    // --- Gespräch ---------------------------------------------------------------------------

    fn sagen(&mut self, text: &str) -> Result<(), String> {
        writeln!(self.err, "{text}")
            .and_then(|()| self.err.flush())
            .map_err(|e| e.to_string())
    }

    fn fremd_sagen(&mut self, zeilen: &[String]) -> Result<(), String> {
        for z in zeilen {
            self.sagen(&format!("{FREMD}{z}"))?;
        }
        Ok(())
    }

    /// Eine Zeile vom Menschen, ohne Umbruch; `None`: Ende der Eingabe.
    fn zeile(&mut self) -> Result<Option<String>, String> {
        write!(self.err, "> ")
            .and_then(|()| self.err.flush())
            .map_err(|e| e.to_string())?;
        let mut z = String::new();
        let n = self
            .eingabe
            .read_line(&mut z)
            .map_err(|e| format!("Die Eingabe ist nicht lesbar: {e}"))?;
        Ok((n > 0).then(|| z.trim_end_matches(['\n', '\r']).to_owned()))
    }

    /// Hält fest, wie lange der Ablauf auf den Menschen wartete ([`EREIGNIS_RUECKFRAGE`]). `antwort`
    /// ist eines der angebotenen Worte, nie ein eingegebener Text.
    fn gewartet(&self, wf: &str, frage: &str, antwort: &str, seit: Instant) -> Result<(), String> {
        let ms = u64::try_from(seit.elapsed().as_millis()).unwrap_or(u64::MAX);
        super::aufgaben::ablage_oeffnen(&self.e.event_store)?
            .tm()
            .record_goose(
                wf,
                EREIGNIS_RUECKFRAGE,
                json!({ "frage": frage, "antwort": antwort, "dauer_ms": ms }),
                &Principal::System,
            )
            .map(|_| ())
            .map_err(|e| format!("Die Wartezeit ließ sich nicht festhalten: {e}"))
    }

    /// Fragt zum Auftrag `wf` nach genau einem der Worte (Wort, Bedeutung). Alles andere entscheidet
    /// nichts und wird höchstens [`VERSUCHE`]-mal gefragt; dann, und am Ende der Eingabe, `None`.
    /// `frage` nennt die Stelle im Ablauf für das Protokoll.
    fn waehlen(
        &mut self,
        wf: &str,
        frage: &str,
        worte: &[(&str, &str)],
    ) -> Result<Option<usize>, String> {
        self.waehlen_mit(wf, frage, worte, &|z, _| {
            Ok(worte.iter().position(|(w, _)| *w == z))
        })
    }

    /// Wie [`Self::waehlen`]; `lesen` entscheidet, welches Wort gemeint ist.
    fn waehlen_mit(
        &mut self,
        wf: &str,
        frage: &str,
        worte: &[(&str, &str)],
        lesen: &Lesen<'_>,
    ) -> Result<Option<usize>, String> {
        let seit = Instant::now();
        let wahl = self.worte_fragen(worte, lesen)?;
        // Hinter `ja` steht der Code des Plans; er gehört nicht ins Protokoll
        let antwort = wahl
            .and_then(|i| worte[i].0.split(' ').next())
            .unwrap_or("keine");
        self.gewartet(wf, frage, antwort, seit)?;
        Ok(wahl)
    }

    fn worte_fragen(
        &mut self,
        worte: &[(&str, &str)],
        lesen: &Lesen<'_>,
    ) -> Result<Option<usize>, String> {
        let breite = worte
            .iter()
            .map(|(w, _)| w.chars().count())
            .max()
            .unwrap_or(0);
        for versuch in 1..=VERSUCHE {
            self.sagen("Bitte tippen:")?;
            for (w, was) in worte {
                self.sagen(&format!("  {w:breite$}   {was}"))?;
            }
            let gefragt = Instant::now();
            let Some(z) = self.zeile()? else {
                self.sagen("Ende der Eingabe. Es ist nichts entschieden.")?;
                return Ok(None);
            };
            let grund = match lesen(z.trim(), gefragt.elapsed()) {
                Ok(Some(i)) => return Ok(Some(i)),
                Ok(None) => "Das war keine dieser Eingaben.",
                Err(g) => g,
            };
            self.sagen(&if versuch < VERSUCHE {
                format!("{grund} Es ist nichts entschieden.\n")
            } else {
                format!("{grund} Es ist nichts entschieden, der Ablauf hält an.")
            })?;
        }
        Ok(None)
    }

    /// Fragt nach der Zustimmung (siehe Modul).
    fn zustimmen(&mut self, wf: &str, frage: &str, zusage: Zusage<'_>) -> Result<Antwort, String> {
        let shas = match &zusage {
            Zusage::Einfach(s) => *s,
            Zusage::MitCode(s) => std::slice::from_ref(s),
        };
        let mut mit_code = Vec::new();
        for sha in shas {
            let code = sha
                .get(..CODE_ZEICHEN)
                .filter(|_| sha.len() == 64)
                .ok_or("Der Plan hat keinen lesbaren SHA-256.")?;
            mit_code.push(format!("ja {code}"));
        }
        let einfach = matches!(zusage, Zusage::Einfach(_));
        let ja = if einfach { "ja" } else { &mit_code[0] };
        let worte = [
            (ja, "zustimmen"),
            ("nein", "ablehnen"),
            ("pause", "später entscheiden"),
        ];
        let wahl = self.waehlen_mit(wf, frage, &worte, &|z, dauer| {
            if mit_code.iter().any(|c| *c == code_lesbar(z)) {
                return Ok(Some(0));
            }
            if einfach && z == "ja" && dauer < BEDENKZEIT {
                return Err("Diese Eingabe war schon da, bevor Sie die Frage lesen konnten.");
            }
            Ok(worte.iter().position(|(w, _)| *w == z))
        })?;
        Ok(match wahl {
            Some(0) => Antwort::Ja,
            Some(1) => Antwort::Nein,
            _ => Antwort::Pause,
        })
    }

    /// Eine Zeile Begründung; leer am Ende der Eingabe. Nicht erlaubte Zeichen fallen weg.
    fn grund(&mut self, wf: &str, frage: &str) -> Result<String, String> {
        self.sagen(frage)?;
        let seit = Instant::now();
        let z = self.zeile()?.unwrap_or_default();
        let grund: String = z
            .trim()
            .chars()
            .filter(|c| !proxy_plan::verbotenes_zeichen(*c))
            .take(MAX_GRUND)
            .collect();
        let antwort = if grund.is_empty() { "leer" } else { "text" };
        self.gewartet(wf, "grund", antwort, seit)?;
        Ok(grund)
    }

    // --- Vorhandene Befehle -----------------------------------------------------------------

    /// Ruft einen Befehl von `proxy-goose` auf wie von der Befehlszeile und liest seine Ausgabe.
    fn rufen(&self, befehl: &[&str], optionen: &[(&str, &str)]) -> Result<Value, Fehlschlag> {
        let mut args: Vec<String> = befehl.iter().map(|w| (*w).to_owned()).collect();
        for (name, wert) in optionen {
            args.push(format!("--{name}"));
            args.push((*wert).to_owned());
        }
        let (mut aus, mut fehler) = (Vec::new(), Vec::new());
        let code = super::ausfuehren(
            &args,
            None,
            &mut aus,
            &mut fehler,
            self.quelle,
            crate::ablauf::Schrittoptionen::default(),
        );
        let v = serde_json::from_slice(&aus).unwrap_or(Value::Null);
        if code == 0 {
            return Ok(v);
        }
        let text = String::from_utf8_lossy(&fehler);
        let text = text.trim();
        Err(Fehlschlag {
            text: match text.strip_prefix("error: ").unwrap_or(text) {
                "" => format!("proxy-goose {} endete mit {code}", befehl.join(" ")),
                t => fremde_zeilen(t).join("\n"),
            },
            ausgabe: v,
        })
    }

    fn db(&self) -> String {
        zeige(&self.e.event_store)
    }

    /// Ordner des Auftrags neben dem Event Store, außerhalb des Projekts.
    fn verzeichnis(&self, wf: &str) -> Result<PathBuf, String> {
        verzeichnis(&self.e.event_store, wf)
    }

    /// Schreibt eine Datei in den Ordner des Auftrags; nur für den eigenen Benutzer (unter Windows
    /// erbt sie die Rechte vom Ordner des Event Store).
    fn ablegen(&self, wf: &str, name: &str, inhalt: &str) -> Result<String, String> {
        let ordner = self.verzeichnis(wf)?;
        let mut b = std::fs::DirBuilder::new();
        b.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        let ziel = ordner.join(name);
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        b.create(&ordner)
            .and_then(|()| o.open(&ziel))
            .and_then(|mut f| f.write_all(inhalt.as_bytes()))
            .map_err(|e| format!("{}: {e}", zeige(&ziel)))?;
        Ok(zeige(&ziel))
    }

    /// Stand des Auftrags aus dem Event Store (wie `aufgabe zeigen`).
    fn stand(&self, wf: &str) -> Result<Value, String> {
        arbeitsplan::uebersicht(&lesend(&self.e.event_store)?, wf)
    }

    /// Regeln und Prüfplan entstehen bei jedem Aufruf neu aus der Vorlage des Programms: Was im
    /// Ordner des Auftrags liegt, ist nur eine Kopie zum Nachlesen. Im ganzen Projekt schreibt das
    /// Modell nur, wenn der Auftrag mit einem Arbeitsordner angelegt wurde und jetzt noch einer
    /// eingestellt ist. Für den Zugriff auf die Laufwerke gilt dasselbe; die Bereiche von heute und die
    /// Zustimmungen zu diesem Auftrag kommen dazu.
    fn regeln(&self, wf: &str) -> Result<String, String> {
        let damals = self.auftragsprojekt(wf)?;
        let mut p = self.projekt.clone();
        p.arbeitsbereich = p.arbeitsbereich.and(damals.arbeitsbereich);
        let shell = if self.e.shell && p.arbeitsbereich.is_some() {
            projekt::regel_shell()
        } else {
            String::new()
        };
        if !damals.laufwerk {
            return self.ablegen(wf, "regeln.toml", &(projekt::regeln(&p) + &shell));
        }
        let bereiche = self.bereiche.as_ref();
        let freigaben = {
            let mut ablage = super::aufgaben::ablage_oeffnen(&self.e.event_store)?;
            bereiche::festhalten(ablage.tm(), wf, bereiche)?;
            bereiche::freigegeben(ablage.tm(), wf)?
        };
        let text = match bereiche {
            Some(b) => projekt::regeln_mit(&p, b, &freigaben),
            None => projekt::regeln(&p),
        };
        self.ablegen(wf, "regeln.toml", &(text + &shell))
    }

    /// Bekommt der Auftrag eine Projekt-Shell? Wie der Zugriff auf Laufwerke wächst das nicht nachträglich
    /// über den Arbeitsordner hinaus, mit dem der Auftrag entstand.
    fn mit_shell(&self, wf: &str) -> Result<bool, String> {
        Ok(self.e.shell && self.auftragsprojekt(wf)?.arbeitsbereich.is_some())
    }

    /// Der Auftrag arbeitet in einer Arbeitskopie (auch, wenn die Shell inzwischen ausgeschaltet ist).
    fn in_kopie(&self, wf: &str) -> Result<bool, String> {
        crate::shellkopie::mit_shell(&lesend(&self.e.event_store)?, wf)
    }

    fn ganzer_auftrag(&self) -> &'static str {
        if self.bauart == Bauart::C {
            GANZER_AUFTRAG
        } else {
            GANZER_AUFTRAG_KOMMANDO
        }
    }

    /// Das Projekt, wie es beim Anlegen des Auftrags festgehalten wurde.
    fn auftragsprojekt(&self, wf: &str) -> Result<Projekt, String> {
        projekt::ausgangslage(&lesend(&self.e.event_store)?, wf)?
            .map(|a| a.projekt)
            .ok_or_else(|| format!("Der Auftrag {wf} nennt kein Projekt."))
    }

    /// `--spur`, wenn die Einstellungen sie verlangen.
    fn spur<'b>(&self, ordner: &'b str) -> Vec<(&'static str, &'b str)> {
        match self.e.spur() {
            Diagnose::Aus => Vec::new(),
            Diagnose::Technik => vec![("spur", ordner)],
            Diagnose::Inhalte => vec![("spur", ordner), ("spur-inhalte", "ja")],
        }
    }

    // --- Vor dem Auftrag --------------------------------------------------------------------

    /// Event Store, Modellserver und Sandbox: alles, was fehlt, bevor der Mensch etwas tippt.
    fn vorpruefung(&mut self) -> Result<(), String> {
        let db = self.db();
        if !self.e.event_store.is_file() {
            return Err(format!(
                "Den Event Store {db} gibt es noch nicht. Legen Sie ihn einmal an:\n  proxy-goose \
                 store anlegen --db {}",
                in_anfuehrung(&db)
            ));
        }
        let oben = self
            .e
            .event_store
            .parent()
            .ok_or("event_store hat keinen Ordner.")?;
        self.projekt.getrennt_von(oben)?;
        if self.bauart == Bauart::C {
            for m in self.projekt.maengel()? {
                self.sagen(&format!("Hinweis: {m}"))?;
            }
        }

        let profil_datei = zeige(&self.e.modellprofil);
        let p = profile_lesen(&profil_datei)?;
        for rolle in [ROLLE_PLANER, ROLLE_CODER] {
            if !p.routing().rollen.contains_key(rolle) {
                return Err(format!(
                    "Das Modellprofil {profil_datei} kennt die Rolle {rolle} nicht (Abschnitt \
                     routing)."
                ));
            }
        }
        let mut namen: Vec<&str> = p
            .optionen()
            .into_iter()
            .filter_map(|s| p.ziel(s).map(|(name, _)| name))
            .collect();
        namen.sort_unstable();
        namen.dedup();
        for name in namen {
            let Err(f) = self.rufen(
                &["profil", "pruefen"],
                &[("profile", &profil_datei), ("profil", name)],
            ) else {
                continue;
            };
            let mut t = String::from("Der Modellserver ist nicht bereit.");
            for s in f.ausgabe["laufende_server"]
                .as_array()
                .into_iter()
                .flatten()
            {
                if s["ok"] == false {
                    t.push_str(&format!(
                        "\n  {}: {}",
                        saeubern(s["server"].as_str().unwrap_or("?")),
                        saeubern(s["fehler"].as_str().unwrap_or("?"))
                    ));
                }
            }
            if f.ausgabe.is_null() {
                t.push_str(&format!("\n  {}", f.text));
            }
            return Err(format!(
                "{t}\nStarten Sie ihn und rufen Sie den Befehl noch einmal auf. Den Startbefehl \
                 zeigt:\n  proxy-goose profil befehl --profile {} --profil {name}",
                in_anfuehrung(&profil_datei)
            ));
        }

        let (exe, konfig) = (zeige(&self.e.broker), zeige(&self.e.broker_konfig));
        let v = self
            .rufen(
                &["broker", "zeigen"],
                &[("db", &db), ("broker", &exe), ("broker-konfig", &konfig)],
            )
            .map_err(|f| format!("Die Sandbox ist nicht bereit: {}", f.text))?;
        let befehl = |name: &str| {
            format!(
                "  proxy-goose broker {name} --db {} --von {} --grund \"...\" --broker {} \
                 --broker-konfig {}",
                in_anfuehrung(&db),
                in_anfuehrung(&self.von),
                in_anfuehrung(&exe),
                in_anfuehrung(&konfig)
            )
        };
        match v["lage"].as_str() {
            Some("bereit") => {
                self.sagen("Modellserver und Sandbox sind bereit.")?;
                let wo = match &self.projekt.arbeitsbereich {
                    Some(a) => format!(
                        "Arbeitsordner: {}. Das Modell darf im ganzen Projekt schreiben, außer in \
                         .git und in Dateien, die Programme starten können.",
                        zeige(a)
                    ),
                    None => {
                        "Es ist kein Arbeitsordner eingestellt. Das Modell darf nur in app, src \
                             und tests schreiben."
                            .to_owned()
                    }
                };
                self.sagen(&wo)?;
                if self.e.shell {
                    self.sagen(
                        "Die Projekt-Shell ist eingeschaltet. Das Modell arbeitet in einer Kopie; ins \
                         Projekt kommt erst, was die Prüfung bestanden hat.",
                    )?;
                }
                let Some(b) = &self.bereiche else {
                    return Ok(());
                };
                let mut draussen = format!(
                    "Außerhalb des Projekts darf es auf {} lesen und fragt Sie, bevor es dort etwas \
                     ändert.",
                    b.nach_rueckfrage()
                );
                let weitere = b.nur_lesen();
                if !weitere.is_empty() {
                    draussen.push_str(&format!(" Auf {} darf es nur lesen.", weitere.join(", ")));
                }
                draussen.push_str(" Die ganze Liste zeigt proxy-goose bereiche.");
                self.sagen(&draussen)
            }
            Some("recovery") => Err(format!(
                "In der Sandbox hängt noch ein Prüflauf aus einem früheren Aufruf. Schließen Sie \
                 ihn ab, danach geht es mit demselben Befehl weiter:\n{}",
                befehl("recover")
            )),
            Some("ohne_journal") => Err(format!(
                "Die Sandbox ist für diesen Event Store noch nicht eingerichtet. Das geschieht \
                 einmal:\n{}",
                befehl("einrichten")
            )),
            _ => Err(format!(
                "Protokoll der Sandbox und Event Store passen nicht zusammen ({}). Der Ablauf \
                 hält an; bitte nichts löschen.",
                saeubern(v["grund"].as_str().unwrap_or("ohne Angabe"))
            )),
        }
    }

    /// Gibt es im Projekt einen offenen Auftrag, entscheidet der Mensch, was damit geschieht.
    fn offener_auftrag(&mut self) -> Result<Offen, String> {
        let (wf, b) = {
            let tm = lesend(&self.e.event_store)?;
            let offen = projekt::auftraege(&tm, &self.projekt.ordner)?
                .into_iter()
                .rfind(|t| !t.state.is_final());
            let Some(t) = offen else {
                return Ok(Offen::Keiner);
            };
            let b = bericht::erstellen(&tm, &t.id)?;
            (t.id, b)
        };
        let (tag, zeit) = ortszeit(b.beginn_ms)?;
        self.sagen(&format!(
            "\nIn diesem Projekt gibt es einen offenen Auftrag: {wf} vom {tag}, {zeit} Uhr."
        ))?;
        self.fremd_sagen(std::slice::from_ref(&b.titel))?;
        for w in &b.warum {
            self.sagen(w)?;
        }
        let aufgeben = if self.in_kopie(&wf)? {
            "diesen Auftrag aufgeben, die Arbeitskopie wird gelöscht"
        } else {
            "diesen Auftrag aufgeben, die Dateien bleiben, wie sie sind"
        };
        let wahl = self.waehlen(
            &wf,
            "offener_auftrag",
            &[
                ("weiter", "diesen Auftrag fortsetzen"),
                ("abbrechen", aufgeben),
                ("pause", "nichts tun"),
            ],
        )?;
        Ok(match wahl {
            Some(0) => Offen::Weiter(wf),
            Some(1) => {
                self.aufgeben(&wf)?;
                Offen::Abgebrochen(wf)
            }
            _ => Offen::Bleibt,
        })
    }

    fn aufgeben(&mut self, wf: &str) -> Result<(), String> {
        self.rufen(
            &["aufgabe", "abbrechen"],
            &[
                ("db", &self.db()),
                ("task", wf),
                ("von", &self.von),
                ("grund", "im geführten Ablauf aufgegeben"),
            ],
        )?;
        self.sagen(&format!("Der Auftrag {wf} ist abgebrochen."))
    }

    /// Text des Auftrags aus der Datei oder getippt, dann `aufgabe anlegen`.
    fn neuer_auftrag(&mut self, datei: Option<&str>) -> Result<String, String> {
        let roh = match datei {
            Some(d) => begrenzt_lesen(Path::new(d), MAX_AUFTRAG)?,
            None => {
                self.sagen(
                    "\nBeschreiben Sie den Auftrag. Er darf mehrere Zeilen haben. Zum Schluss eine \
                     Zeile nur mit ENDE.",
                )?;
                let mut t = String::new();
                loop {
                    let Some(z) = self.zeile()? else {
                        return Err(
                            "Die Eingabe endete vor der Zeile ENDE. Es ist nichts angelegt.".into(),
                        );
                    };
                    if z.trim() == "ENDE" {
                        break t;
                    }
                    if t.len() + z.len() > 4 * MAX_AUFTRAG {
                        return Err("Der Auftrag ist zu lang. Es ist nichts angelegt.".into());
                    }
                    t.push_str(&z);
                    t.push('\n');
                }
            }
        };
        if roh.trim().is_empty() {
            return Err("Der Auftrag ist leer. Es ist nichts angelegt.".into());
        }
        let text = arbeitsplan::text_lesen(&roh, MAX_AUFTRAG, "Auftrag")?;
        if datei.is_some() {
            self.sagen("\nAuftrag aus der Datei:")?;
            let zeilen: Vec<String> = text.lines().map(str::to_owned).collect();
            self.fremd_sagen(&zeilen)?;
        }
        let erste = text.lines().find(|z| !z.trim().is_empty()).unwrap_or("");
        let erste = erste.trim().replace('\t', " ");
        let mut titel: String = erste.chars().take(MAX_TITEL).collect();
        if titel.len() < erste.len() {
            titel.push('…');
        }

        let wf = {
            let tm = lesend(&self.e.event_store)?;
            let vergeben: std::collections::BTreeSet<String> = tm
                .list()
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|t| t.id)
                .collect();
            (1..)
                .map(|n| format!("{}-{n}", self.projekt.name))
                .find(|id| !vergeben.contains(id))
                .ok_or("Keine freie Kennung für den Auftrag.")?
        };
        let ablage = self.ablegen(&wf, "auftrag.txt", &text)?;
        let bereich = self.projekt.arbeitsbereich.as_deref().map(zeige);
        let (db, ordner) = (self.db(), zeige(&self.projekt.ordner));
        let mut o = vec![
            ("db", db.as_str()),
            ("task", &wf),
            ("titel", &titel),
            ("auftrag-datei", &ablage),
            ("projektordner", &ordner),
            ("von", &self.von),
        ];
        if let Some(b) = &bereich {
            o.push(("arbeitsbereich", b));
        }
        if self.projekt.laufwerk {
            o.push(("zugriff", projekt::ZUGRIFF_LAUFWERK));
        }
        self.rufen(&["aufgabe", "anlegen"], &o)?;
        self.sagen(&format!("Auftrag {wf} angelegt."))?;
        Ok(wf)
    }

    // --- Ablauf -----------------------------------------------------------------------------

    /// Führt den Auftrag von seinem jetzigen Stand aus weiter, bis er abgeschlossen ist oder der
    /// Mensch anhält.
    fn ablaufen(&mut self, wf: &str) -> Result<(), String> {
        loop {
            let u = self.stand(wf)?;
            let zustand = u["zustand"].as_str().unwrap_or_default();
            let freigabe = u["arbeitsplan"]["freigabe"]["status"]
                .as_str()
                .unwrap_or_default();
            let weiter = match (zustand, freigabe) {
                ("COMPLETED" | "COMPLETED_WITH_WARNINGS" | "CANCELLED" | "FAILED", _) => false,
                ("CREATED" | "ANALYZING" | "PLANNING", _) => self.planen(wf, &u)?,
                ("AWAITING_APPROVAL", "PENDING") => self.plaene_entscheiden(wf)?,
                // ein früherer Aufruf endete zwischen Entscheidung und Rückführung: nachholen
                ("AWAITING_APPROVAL", "DENIED") => self.nachholen(wf, &u, "ablehnen")?,
                ("AWAITING_APPROVAL", "CANCELLED") => self.nachholen(wf, &u, "zurueckziehen")?,
                ("READY" | "RUNNING", "CANCELLED") => {
                    self.neu_planen(wf, "Eine Planänderung wurde unterbrochen.")?;
                    true
                }
                ("AWAITING_APPROVAL" | "READY" | "RUNNING", "GRANTED") => {
                    self.zugriff_entscheiden(wf, &u)?
                        && self.pruefplan(wf)?
                        && self.shell_entscheiden(wf)?
                        && self.uebernahme_entscheiden(wf, &u)?
                        && self.schritt(wf, &u)?
                }
                ("BLOCKED", _) => self.blockiert(wf)?,
                ("NEEDS_REVIEW", _) => self.ohne_gueltigen_plan(wf)?,
                _ => {
                    return Err(format!(
                    "Für den Zustand {zustand} gibt es keinen geführten Weg. Einzelheiten zeigt \
                         proxy-goose aufgabe zeigen --db {} --task {wf}",
                    in_anfuehrung(&self.db())
                ))
                }
            };
            if !weiter {
                return Ok(());
            }
        }
    }

    fn nachholen(&mut self, wf: &str, u: &Value, befehl: &str) -> Result<bool, String> {
        let sha = u["arbeitsplan"]["sha256"].as_str().unwrap_or_default();
        self.rufen(
            &["arbeitsplan", befehl],
            &[
                ("db", &self.db()),
                ("task", wf),
                ("sha256", sha),
                ("von", &self.von),
            ],
        )?;
        Ok(true)
    }

    /// Sitzung der Planung: die verknüpfte oder eine neue (`starten`).
    fn planer_sitzung(&self, wf: &str) -> Result<String, String> {
        let db = self.db();
        let alle = self.rufen(&["sitzungen"], &[("db", &db)])?;
        let vorhanden = alle
            .as_array()
            .into_iter()
            .flatten()
            .find(|s| s["task_id"] == wf && s["rolle"] == ROLLE_PLANER && s["aktiv"] == true);
        let s = match vorhanden {
            Some(s) => s.clone(),
            None => self.rufen(
                &["starten"],
                &[
                    ("db", &db),
                    ("task", wf),
                    ("rolle", ROLLE_PLANER),
                    ("arbeitsordner", &zeige(&self.projekt.ordner)),
                    ("projekt", &self.projekt.name),
                ],
            )?,
        };
        s["session_id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "Die Sitzung der Planung hat keine Kennung.".into())
    }

    /// Ein neuer Auftrag beginnt als ein Schritt, den der Proxy vorlegt (ADR-041). Danach plant das
    /// Modell, was offen ist; reicht es keinen gültigen Plan ein, legt der Proxy wieder einen Schritt
    /// vor. Jeder Plan gilt erst mit der Zustimmung des Menschen. Bei einem Fehler des Modellservers und
    /// nach zu vielen ungültigen Plänen entscheidet der Mensch, wie es weitergeht (`false`: anhalten).
    fn planen(&mut self, wf: &str, u: &Value) -> Result<bool, String> {
        let erster = lesend(&self.e.event_store)?
            .work_plan(wf)
            .map_err(|e| e.to_string())?
            .is_none();
        if erster {
            self.ein_schritt_vorlegen(wf, self.ganzer_auftrag())?;
            return Ok(true);
        }
        let anlass = &u["planaenderung"];
        if anlass["quelle"] == "modell" {
            self.sagen("\nDas Modell verlangt einen neuen Arbeitsplan. Seine Begründung:")?;
            self.fremd_sagen(&fremde_zeilen(anlass["grund"].as_str().unwrap_or_default()))?;
        }
        self.sagen("\nDas Modell plant, was noch offen ist. Das kann einige Minuten dauern.")?;
        let sitzung = self.planer_sitzung(wf)?;
        let regeln = self.regeln(wf)?;
        let (db, ordner, profil) = (
            self.db(),
            zeige(&self.projekt.ordner),
            zeige(&self.e.modellprofil),
        );
        let spur = zeige(&self.verzeichnis(wf)?.join(einsicht::SPUR));
        let mut o = vec![
            ("db", db.as_str()),
            ("task", wf),
            ("session", &sitzung),
            ("arbeitsordner", &ordner),
            ("regeln", &regeln),
            ("profile", &profil),
        ];
        o.extend(self.spur(&spur));
        let v = self.rufen(&["planen"], &o)?;
        // zu viele ungültige Pläne: Der Mensch entscheidet (`ablaufen`, `NEEDS_REVIEW`)
        if matches!(
            v["zustand"].as_str(),
            Some("AWAITING_APPROVAL" | "NEEDS_REVIEW")
        ) {
            return Ok(true);
        }
        if self.modellfehler(&v)? {
            match self.waehlen(wf, "modellfehler", &WEITER_PLANEN)? {
                Some(0) => return Ok(true),
                Some(1) => {}
                _ => return Ok(false),
            }
        }
        self.sagen(
            "Das Modell hat keinen gültigen Plan eingereicht. Der Proxy schlägt stattdessen einen \
             Plan mit einem einzigen Schritt vor.",
        )?;
        self.ein_schritt_vorlegen(wf, self.ganzer_auftrag())?;
        Ok(true)
    }

    /// Das Modell hat die Grenze ungültiger Pläne erreicht (`NEEDS_REVIEW`): Erst die Entscheidung
    /// des Menschen führt zurück in die Planung.
    fn ohne_gueltigen_plan(&mut self, wf: &str) -> Result<bool, String> {
        self.sagen("\nDas Modell hat mehrmals einen ungültigen Arbeitsplan eingereicht.")?;
        let einfach = match self.waehlen(wf, "ungueltige_plaene", &WEITER_PLANEN)? {
            Some(0) => false,
            Some(1) => true,
            _ => return Ok(false),
        };
        self.planung_oeffnen(wf, "Kein gültiger Arbeitsplan des Modells.")?;
        if einfach {
            self.ein_schritt_vorlegen(wf, self.ganzer_auftrag())?;
        }
        Ok(true)
    }

    /// Legt den Plan mit einem Schritt vor ([`Self::ein_schritt`]).
    fn ein_schritt_vorlegen(&mut self, wf: &str, beschreibung: &str) -> Result<(), String> {
        let (db, profil) = (self.db(), zeige(&self.e.modellprofil));
        let (plan, nr) = self.ein_schritt(wf, beschreibung)?;
        let datei = self.ablegen(wf, &format!("arbeitsplan-{nr}.json"), &plan)?;
        self.rufen(
            &["arbeitsplan", "vorlegen"],
            &[
                ("db", &db),
                ("task", wf),
                ("datei", &datei),
                ("profile", &profil),
                ("von", &self.von),
            ],
        )?;
        Ok(())
    }

    /// Plan mit einem neuen Schritt für den ganzen Auftrag; erledigte Schritte einer früheren Version
    /// bleiben davor stehen, wie es `arbeitsplan vorlegen` verlangt. Dazu die Nummer der Version.
    fn ein_schritt(&self, wf: &str, beschreibung: &str) -> Result<(String, u32), String> {
        let tm = lesend(&self.e.event_store)?;
        let alt = tm.work_plan(wf).map_err(|e| e.to_string())?;
        let stand = arbeitsplan::vorstand(&tm, wf)?;
        let mut schritte = Vec::new();
        let mut vergeben: std::collections::BTreeSet<String> = stand.keys().cloned().collect();
        for s in alt.iter().flat_map(|w| &w.plan.schritte) {
            vergeben.insert(s.id.clone());
            if s.erledigt.is_some() || stand.get(&s.id) == Some(&proxy_plan::Belegung::Erledigt) {
                schritte.push(s.inhalt());
            }
        }
        let id = (1..)
            .map(|n| format!("s{n}"))
            .find(|id| !vergeben.contains(id))
            .ok_or("Keine freie Kennung für den Schritt.")?;
        schritte.push(json!({
            "id": id,
            "titel": "Auftrag umsetzen",
            "beschreibung": beschreibung,
            "abhaengig_von": [],
            "dateien": [],
            "kriterien": [],
            "rolle": ROLLE_CODER,
        }));
        let plan = json!({
            "format": 1,
            "task": wf,
            "ziel": "Den Auftrag vollständig umsetzen.",
            "schritte": schritte,
        });
        let text = serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())?;
        Ok((text, alt.map_or(1, |w| w.version + 1)))
    }

    /// Zeigt den vorgelegten Arbeitsplan und einen frischen Prüfplan dazu und fragt einmal nach
    /// beiden. `true`: Es ist entschieden.
    fn plaene_entscheiden(&mut self, wf: &str) -> Result<bool, String> {
        let db = self.db();
        let v = self.rufen(&["arbeitsplan", "zeigen"], &[("db", &db), ("task", wf)])?;
        let sha = v["sha256"].as_str().unwrap_or_default().to_owned();
        let p = &v["plan"];
        let text = |w: &Value| w.as_str().unwrap_or_default().to_owned();
        self.sagen(&format!(
            "\nArbeitsplan, Version {} (Zeilen mit | sind Text aus dem Plan):",
            v["version"]
        ))?;
        let mut z = fremde_zeilen(&format!("Ziel: {}", text(&p["ziel"])));
        for (i, s) in p["schritte"].as_array().into_iter().flatten().enumerate() {
            let liste = |feld: &str| {
                s[feld]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(text)
                    .collect::<Vec<_>>()
            };
            z.extend(fremde_zeilen(&format!("{}. {}", i + 1, text(&s["titel"]))));
            for b in fremde_zeilen(&text(&s["beschreibung"])) {
                z.push(format!("   {b}"));
            }
            let dateien = liste("dateien");
            if !dateien.is_empty() {
                let d = format!("   Dateien: {}", dateien.join(", "));
                z.extend(fremde_zeilen(&d));
            }
            for k in liste("kriterien") {
                z.extend(fremde_zeilen(&format!("   Fertig, wenn: {k}")));
            }
        }
        self.fremd_sagen(&z)?;
        if let Some(l) = v["unterschied"].as_array() {
            self.sagen("Geändert gegenüber der vorigen Version:")?;
            let l: Vec<String> = l.iter().flat_map(|w| fremde_zeilen(&text(w))).collect();
            self.fremd_sagen(&l)?;
        }
        let k = v["parallel"].as_u64().unwrap_or(1);
        if k > 1 {
            self.sagen(&format!(
                "Bis zu {k} Schritte laufen gleichzeitig, jeder in einer eigenen Kopie."
            ))?;
        }
        let ganz = serde_json::to_string_pretty(p).map_err(|e| e.to_string())?;
        let datei = self.ablegen(wf, &format!("arbeitsplan-{}.json", v["version"]), &ganz)?;
        self.sagen(&format!("Der Plan als Datei, mit allen Angaben: {datei}"))?;
        self.sagen(&format!("SHA-256: {sha}"))?;
        let pruefplan = self.pruefplan_vorlegen(wf)?;
        let shell = match self.mit_shell(wf)? {
            true => Some(self.shell_vorlegen(wf)?),
            false => None,
        };
        self.sagen(&format!(
            "\nIhr Ja gilt für genau diese beiden Pläne{}. Danach arbeitet das Modell, bis alles fertig \
             ist oder es nicht weiterkommt.",
            if shell.is_some() {
                " und diese Projekt-Shell"
            } else {
                ""
            }
        ))?;
        let von = self.von.clone();
        let entscheiden = |sha| {
            [
                ("db", db.as_str()),
                ("task", wf),
                ("sha256", sha),
                ("von", von.as_str()),
            ]
        };
        let (arbeit, pruefung) = (entscheiden(sha.as_str()), entscheiden(pruefplan.as_str()));
        let mut shas = vec![sha.as_str(), pruefplan.as_str()];
        shas.extend(shell.as_deref());
        match self.zustimmen(wf, "arbeitsplan", Zusage::Einfach(&shas))? {
            Antwort::Pause => Ok(false),
            // Bricht der Ablauf dazwischen ab, fragt der nächste Aufruf nur nach dem Prüfplan
            Antwort::Ja => {
                self.rufen(&["arbeitsplan", "freigeben"], &arbeit)?;
                self.rufen(&["plan", "freigeben"], &pruefung)?;
                if let Some(s) = &shell {
                    self.rufen(&["shell", "freigeben"], &entscheiden(s.as_str()))?;
                }
                self.sagen(if shell.is_some() {
                    "Sie haben beiden Plänen und der Projekt-Shell zugestimmt."
                } else {
                    "Sie haben beiden Plänen zugestimmt."
                })?;
                Ok(true)
            }
            Antwort::Nein => {
                let grund = self.grund(
                    wf,
                    "Was soll anders werden? Eine Zeile, das Modell bekommt sie für den neuen Plan.",
                )?;
                let mut o = arbeit.to_vec();
                if !grund.is_empty() {
                    o.push(("grund", &grund));
                }
                if let Some(s) = &shell {
                    self.rufen(&["shell", "ablehnen"], &entscheiden(s.as_str()))?;
                }
                self.rufen(&["plan", "ablehnen"], &pruefung)?;
                self.rufen(&["arbeitsplan", "ablehnen"], &o)?;
                self.sagen("Sie haben beide Pläne abgelehnt.")?;
                Ok(true)
            }
        }
    }

    /// Fragt den Menschen nach jedem Ordner und jeder Datei, die das Modell ändern wollte und über die
    /// noch niemand entschieden hat. `false`: Eine Frage bleibt offen, der Ablauf hält an.
    fn zugriff_entscheiden(&mut self, wf: &str, u: &Value) -> Result<bool, String> {
        loop {
            let alle = lesend(&self.e.event_store)?
                .write_access(wf)
                .map_err(|e| e.to_string())?;
            let Some((i, r)) = alle
                .iter()
                .enumerate()
                .find(|(_, r)| r.status == ApprovalStatus::Pending)
            else {
                return Ok(true);
            };
            self.sagen(&rueckfrage_text(wf, r, i + 1, u))?;
            let db = self.db();
            let entscheiden = [
                ("db", db.as_str()),
                ("task", wf),
                ("sha256", &r.sha256),
                ("von", &self.von.clone()),
            ];
            match self.zustimmen(wf, "zugriff", Zusage::MitCode(&r.sha256))? {
                Antwort::Pause => return Ok(false),
                Antwort::Ja => {
                    self.rufen(&["zugriff", "freigeben"], &entscheiden)?;
                    self.sagen("Sie haben zugestimmt.")?;
                }
                Antwort::Nein => {
                    self.rufen(&["zugriff", "ablehnen"], &entscheiden)?;
                    self.sagen(
                        "Sie haben abgelehnt. Das Modell arbeitet ohne diese Änderung weiter.",
                    )?;
                }
            }
        }
    }

    /// Der Auftrag wartet auf eine Entscheidung über einen Ordner oder eine Datei.
    fn wartet_auf_zugriff(&self, wf: &str) -> Result<bool, String> {
        Ok(lesend(&self.e.event_store)?
            .write_access(wf)
            .map_err(|e| e.to_string())?
            .iter()
            .any(|r| r.status == ApprovalStatus::Pending))
    }

    /// Sorgt für einen freigegebenen, noch nutzbaren Prüfplan, der nach dem Arbeitsplan vorgelegt
    /// wurde (die Zahl der Läufe folgt aus dessen Schritten). Meist gibt es ihn schon seit
    /// [`Self::plaene_entscheiden`]; gefragt wird, wenn er abgelaufen oder aufgebraucht ist. `false`:
    /// nicht zugestimmt.
    fn pruefplan(&mut self, wf: &str) -> Result<bool, String> {
        {
            let tm = lesend(&self.e.event_store)?;
            let arbeitsplan = tm
                .work_plan(wf)
                .map_err(|e| e.to_string())?
                .map_or(0, |w| w.approval_id);
            match freigabe_lesen(&tm, wf) {
                Ok(f)
                    if f.approval_id > arbeitsplan
                        && Path::new(&f.plan.arbeitsordner) == self.projekt.ordner =>
                {
                    return Ok(true)
                }
                Err(e) if e.art == Fehlerart::Stoerung => return Err(e.text),
                _ => {}
            }
        }
        let sha = self.pruefplan_vorlegen(wf)?;
        let db = self.db();
        let entscheiden = [
            ("db", db.as_str()),
            ("task", wf),
            ("sha256", &sha),
            ("von", &self.von.clone()),
        ];
        match self.zustimmen(wf, "pruefplan", Zusage::Einfach(&[&sha]))? {
            Antwort::Pause => Ok(false),
            Antwort::Ja => {
                self.rufen(&["plan", "freigeben"], &entscheiden)?;
                self.sagen("Sie haben dem Prüfplan zugestimmt.")?;
                Ok(true)
            }
            Antwort::Nein => {
                self.rufen(&["plan", "ablehnen"], &entscheiden)?;
                self.sagen(
                    "Sie haben den Prüfplan abgelehnt. Ohne Prüfplan läuft kein Schritt; der Auftrag \
                     bleibt offen.",
                )?;
                Ok(false)
            }
        }
    }

    /// Legt einen Prüfplan aus der Vorlage des Programms vor und zeigt ihn. Gibt seinen SHA-256 zurück.
    fn pruefplan_vorlegen(&mut self, wf: &str) -> Result<String, String> {
        let plan = projekt::pruefplan_kommando(&self.projekt, self.bauart)
            .unwrap_or_else(|| projekt::pruefplan(&self.projekt));
        let vorlage = serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())?;
        let vorlage = self.ablegen(wf, "pruefplan.json", &vorlage)?;
        let db = self.db();
        let v = self.rufen(
            &["plan", "vorlegen"],
            &[
                ("db", &db),
                ("task", wf),
                ("vorlage", &vorlage),
                ("broker", &zeige(&self.e.broker)),
                ("broker-konfig", &zeige(&self.e.broker_konfig)),
            ],
        )?;
        let sha = v["sha256"].as_str().unwrap_or_default().to_owned();
        let plan = Pruefplan::aus_json(v["kanonisch"].as_str().unwrap_or_default())?;
        if plan.sha256().as_str() != sha {
            return Err("Der vorgelegte Prüfplan passt nicht zu seinem Hash.".into());
        }
        let text = pruefplan_text(&plan)?;
        self.sagen(&text)?;
        Ok(sha)
    }

    // --- Projekt-Shell (ADR-049) --------------------------------------------------------------

    /// Legt die Shell des Brokers für diesen Auftrag vor und zeigt, was sie darf. Gibt den SHA-256 zurück.
    fn shell_vorlegen(&mut self, wf: &str) -> Result<String, String> {
        let v = self.rufen(
            &["shell", "vorlegen"],
            &[
                ("db", &self.db()),
                ("task", wf),
                ("broker", &zeige(&self.e.broker)),
                ("broker-konfig", &zeige(&self.e.broker_konfig)),
            ],
        )?;
        let text = shell_text(&v)?;
        self.sagen(&text)?;
        Ok(v["sha256"].as_str().unwrap_or_default().to_owned())
    }

    /// Sorgt für eine geltende Freigabe der Projekt-Shell. Meist gibt es sie schon seit
    /// [`Self::plaene_entscheiden`]; gefragt wird, wenn sie fehlt oder abgelaufen ist. Verbrauchte Kommandos
    /// füllt niemand auf: Das Modell arbeitet dann mit den anderen Werkzeugen weiter. `false`: nicht
    /// zugestimmt.
    fn shell_entscheiden(&mut self, wf: &str) -> Result<bool, String> {
        if !self.mit_shell(wf)? {
            return Ok(true);
        }
        {
            let tm = lesend(&self.e.event_store)?;
            let g = tm.shell_grant(wf).map_err(|e| e.to_string())?;
            let jetzt = tm.store().now_ms();
            if g.is_some_and(|g| g.status == ApprovalStatus::Granted && jetzt < g.valid_until_ms) {
                return Ok(true);
            }
        }
        let sha = self.shell_vorlegen(wf)?;
        let db = self.db();
        let entscheiden = [
            ("db", db.as_str()),
            ("task", wf),
            ("sha256", &sha),
            ("von", &self.von.clone()),
        ];
        match self.zustimmen(wf, "shell", Zusage::Einfach(&[&sha]))? {
            Antwort::Pause => Ok(false),
            Antwort::Ja => {
                self.rufen(&["shell", "freigeben"], &entscheiden)?;
                self.sagen("Sie haben der Projekt-Shell zugestimmt.")?;
                Ok(true)
            }
            Antwort::Nein => {
                self.rufen(&["shell", "ablehnen"], &entscheiden)?;
                self.sagen("Sie haben die Projekt-Shell abgelehnt. Der Auftrag bleibt offen.")?;
                Ok(false)
            }
        }
    }

    /// Fragt einmal gesammelt nach allen Baudateien, Skripten und Löschungen, die der Auftrag ins Projekt
    /// bringen will. `false`: Die Frage bleibt offen.
    fn uebernahme_entscheiden(&mut self, wf: &str, u: &Value) -> Result<bool, String> {
        if u["arbeitsplan"]["naechster"]["aktion"] != "fertig" || !self.in_kopie(wf)? {
            return Ok(true);
        }
        let wartet = lesend(&self.e.event_store)?
            .latest_takeover(wf)
            .map_err(|e| e.to_string())?
            .is_some_and(|(_, a)| a.status == ApprovalStatus::Pending);
        if !wartet {
            return Ok(true);
        }
        let db = self.db();
        // Passt die Liste nicht mehr zu den Dateien, macht der nächste Aufruf von `schritt` eine neue
        let Ok(v) = self.rufen(&["uebernahme", "zeigen"], &[("db", &db), ("task", wf)]) else {
            return Ok(true);
        };
        let sha = v["sha256"].as_str().unwrap_or_default().to_owned();
        let dateien = v["dateien"].as_array().cloned().unwrap_or_default();
        let datei = self.ablegen(wf, "uebernahme.diff", &uebernahme_datei(&dateien))?;
        self.sagen(
            "\nRückfrage vom Proxy, nicht vom Modell: Die Prüfung ist bestanden. Diese Änderungen können \
             außerhalb der Sandbox Programme starten oder löschen Dateien. Sie kommen nur mit Ihrem Ja ins \
             Projekt (Zeilen mit | sind Text aus den Dateien):",
        )?;
        for d in dateien.iter().filter(|d| !d["frage"].is_null()) {
            self.sagen(&format!("\n{}", uebernahme_zeile(d)))?;
            let z: Vec<String> = d["unterschied"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .flat_map(fremde_zeilen)
                .collect();
            self.fremd_sagen(&z)?;
        }
        let ohne: Vec<String> = dateien
            .iter()
            .filter(|d| d["frage"].is_null())
            .map(uebernahme_zeile)
            .collect();
        if !ohne.is_empty() {
            self.sagen("\nDazu kommen diese geprüften Änderungen:")?;
            for z in ohne {
                self.sagen(&z)?;
            }
        }
        self.sagen(&format!("\nAlle Unterschiede als Datei: {datei}"))?;
        self.sagen(
            "Ihr Ja gilt für genau diese Fassung aller genannten Dateien. Bei Nein kommt nichts davon ins \
             Projekt.",
        )?;
        self.sagen(&format!("SHA-256: {sha}"))?;
        let entscheiden = [
            ("db", db.as_str()),
            ("task", wf),
            ("sha256", &sha),
            ("von", &self.von.clone()),
        ];
        match self.zustimmen(wf, "uebernahme", Zusage::MitCode(&sha))? {
            Antwort::Pause => Ok(false),
            Antwort::Ja => {
                self.rufen(&["uebernahme", "freigeben"], &entscheiden)?;
                self.sagen("Sie haben der Übernahme zugestimmt.")?;
                Ok(true)
            }
            Antwort::Nein => {
                self.rufen(&["uebernahme", "ablehnen"], &entscheiden)?;
                self.sagen("Sie haben die Übernahme abgelehnt. Im Projekt ist nichts geändert.")?;
                Ok(true)
            }
        }
    }

    /// Nach einem Nein zur Übernahme: weiterarbeiten lassen oder aufgeben.
    fn nach_dem_nein(&mut self, wf: &str) -> Result<bool, String> {
        self.sagen(
            "\nSie haben die Dateien dieses Auftrags abgelehnt. Im Projekt ist nichts geändert.",
        )?;
        match self.waehlen(
            wf,
            "uebernahme_abgelehnt",
            &[
                (
                    "weiter",
                    "das Modell ändert die Arbeitskopie nach Ihrer Begründung",
                ),
                (
                    "abbrechen",
                    "diesen Auftrag aufgeben, die Arbeitskopie wird gelöscht",
                ),
                ("pause", "anhalten, der Auftrag bleibt offen"),
            ],
        )? {
            Some(0) => {
                let grund = self.grund(
                    wf,
                    "Was soll anders werden? Eine Zeile, das Modell bekommt sie.",
                )?;
                let grund = if grund.is_empty() {
                    "Der Mensch hat die Übernahme abgelehnt.".to_owned()
                } else {
                    grund
                };
                self.planung_oeffnen(wf, &grund)?;
                let text = format!("{WEITER_NACH_NEIN} Begründung des Menschen: {grund}");
                self.ein_schritt_vorlegen(wf, &text)?;
                Ok(true)
            }
            Some(1) => {
                self.aufgeben(wf)?;
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    /// Ein Aufruf von `schritt`. `true`: Der Ablauf geht weiter.
    fn schritt(&mut self, wf: &str, u: &Value) -> Result<bool, String> {
        let plan = &u["arbeitsplan"];
        let gesamt = plan["fortschritt"]["gesamt"].as_u64().unwrap_or_default();
        let vorher = plan["fortschritt"]["erledigt"].as_u64().unwrap_or_default();
        let id = &plan["naechster"]["schritt"];
        let aktuell = plan["schritte"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|s| s["id"] == *id);
        if let Some(s) = aktuell {
            self.sagen(&format!(
                "\nSchritt {} von {gesamt} läuft: {}. Das kann mehrere Minuten dauern.",
                s["nummer"],
                saeubern(s["titel"].as_str().unwrap_or_default())
            ))?;
        }
        let uebernahme = aktuell.is_none() && self.in_kopie(wf)?;
        if uebernahme {
            self.sagen(
                "\nAlle Schritte sind fertig. Der Proxy prüft jetzt die Arbeitskopie und übernimmt die \
                 Dateien. Das kann einige Minuten dauern.",
            )?;
        }
        let regeln = self.regeln(wf)?;
        let (db, ordner, profil) = (
            self.db(),
            zeige(&self.projekt.ordner),
            zeige(&self.e.modellprofil),
        );
        let (exe, konfig, pruefling) = (
            zeige(&self.e.broker),
            zeige(&self.e.broker_konfig),
            zeige(&self.e.pruefling),
        );
        let spur = zeige(&self.verzeichnis(wf)?.join(einsicht::SPUR));
        let mut o = vec![
            ("db", db.as_str()),
            ("task", wf),
            ("arbeitsordner", &ordner),
            ("regeln", &regeln),
            ("profile", &profil),
            ("projekt", &self.projekt.name),
            ("broker", &exe),
            ("broker-konfig", &konfig),
            ("pruefling", &pruefling),
        ];
        o.extend(self.spur(&spur));
        let r = self.rufen(&["schritt"], &o);
        let neu = self.stand(wf)?;
        let nachher = neu["arbeitsplan"]["fortschritt"]["erledigt"]
            .as_u64()
            .unwrap_or_default();
        let v = match r {
            Ok(v) => v,
            // eine Runde mit mehreren Strängen meldet Fehler und Ergebnis zugleich
            Err(f) if f.ausgabe.is_null() => return Err(f.text),
            Err(f) => f.ausgabe,
        };
        if uebernahme {
            return match v["uebernahme"]["ergebnis"].as_str() {
                Some("abgelehnt") => self.nach_dem_nein(wf),
                Some(_) => Ok(true),
                None => Err("Die Übernahme endete ohne Ergebnis.".into()),
            };
        }
        if nachher > vorher {
            let (_, zeit) = ortszeit(lesend(&self.e.event_store)?.store().now_ms())?;
            let rust = crate::uebersetzt::nur_uebersetzt(&lesend(&self.e.event_store)?, wf)?;
            self.sagen(&if self.bauart != Bauart::C {
                format!(
                    "{nachher} von {gesamt} Schritten fertig, Prüfkommando bestanden ({zeit} Uhr)."
                )
            } else if rust {
                format!(
                    "{nachher} von {gesamt} Schritten abgeschlossen: Der Code ist übersetzt, Tests \
                     liefen nicht ({zeit} Uhr)."
                )
            } else {
                format!(
                    "{nachher} von {gesamt} Schritten fertig, Bau und Tests bestanden ({zeit} Uhr)."
                )
            })?;
            return Ok(true);
        }
        if !matches!(neu["zustand"].as_str(), Some("READY" | "RUNNING")) {
            return Ok(true);
        }

        if self.wartet_auf_zugriff(wf)? {
            return Ok(true);
        }

        // Der Zug endete, ohne dass der Schritt fertig ist (Grenze, Störung)
        self.sagen("Der Schritt ist noch nicht fertig.")?;
        if let Some(id) = id.as_str() {
            let ende = bericht::offenes_ende(
                &lesend(&self.e.event_store)?,
                &proxy_plan::schritt_task_id(wf, id),
            )?;
            for s in ende.saetze {
                self.sagen(&s)?;
            }
        }
        for r in v["runde"].as_array().into_iter().flatten() {
            if let Some(g) = r["fehler"].as_str() {
                self.sagen(&format!("Fehler: {}", saeubern(g)))?;
            }
            self.modellfehler(&r["schritt"])?;
        }
        self.modellfehler(&v["schritt"])?;
        let antwort = v["schritt"]["antworten"]
            .as_array()
            .and_then(|a| a.last())
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !antwort.trim().is_empty() {
            self.sagen("Das Modell schrieb zuletzt:")?;
            let mut z = fremde_zeilen(antwort);
            if z.len() > MAX_ANTWORT_ZEILEN {
                z.truncate(MAX_ANTWORT_ZEILEN);
                z.push("…".to_owned());
            }
            self.fremd_sagen(&z)?;
        }
        match self.waehlen(
            wf,
            "schritt",
            &[
                ("weiter", "am selben Schritt weiterarbeiten lassen"),
                ("neu", "das Modell teilt auf, was noch fehlt"),
                ("pause", "anhalten, der Auftrag bleibt offen"),
            ],
        )? {
            Some(0) => Ok(true),
            Some(1) => {
                self.neu_planen(wf, "Der Schritt wurde nicht fertig.")?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Nennt die Fehler des Modellservers in einem Zug (Feld `notizen`). `true`: Es gab einen.
    fn modellfehler(&mut self, zug: &Value) -> Result<bool, String> {
        let fehler: Vec<String> = zug["notizen"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_str()?.strip_prefix(MODELLFEHLER))
            .flat_map(fremde_zeilen)
            .filter(|z| !z.is_empty())
            .collect();
        if fehler.is_empty() {
            return Ok(false);
        }
        self.sagen("Der Modellserver meldete einen Fehler:")?;
        self.fremd_sagen(&fehler)?;
        Ok(true)
    }

    /// Ein Schritt endete ohne Nachweis: Der Mensch entscheidet, wie es weitergeht. Mit `weiter` legt der
    /// Proxy denselben Auftrag wieder als einen Schritt vor (ADR-043); neue Prüfläufe gibt es erst mit
    /// der Zustimmung zu diesem Plan.
    fn blockiert(&mut self, wf: &str) -> Result<bool, String> {
        let b = bericht::erstellen(&lesend(&self.e.event_store)?, wf)?;
        self.sagen("\nDer Auftrag kommt so nicht weiter.")?;
        for w in &b.warum {
            self.sagen(w)?;
        }
        self.fremd_sagen(&b.ausgabe)?;
        let aufgeben = if self.in_kopie(wf)? {
            "diesen Auftrag aufgeben, die Arbeitskopie wird gelöscht"
        } else {
            "diesen Auftrag aufgeben, die Dateien bleiben, wie sie sind"
        };
        match self.waehlen(
            wf,
            "blockiert",
            &[
                (
                    "weiter",
                    "am selben Auftrag weiterarbeiten lassen, mit neuen Prüfläufen",
                ),
                ("neu", "das Modell teilt auf, was noch fehlt"),
                ("abbrechen", aufgeben),
                ("pause", "anhalten, der Auftrag bleibt offen"),
            ],
        )? {
            Some(0) => {
                self.planung_oeffnen(wf, OHNE_PRUEFLAUF)?;
                self.ein_schritt_vorlegen(wf, WEITER_NACH_HALT)?;
                Ok(true)
            }
            Some(1) => {
                self.neu_planen(wf, OHNE_PRUEFLAUF)?;
                Ok(true)
            }
            Some(2) => {
                self.aufgeben(wf)?;
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    /// `arbeitsplan neu` mit der Begründung des Menschen; ohne eine gilt `sonst`.
    fn neu_planen(&mut self, wf: &str, sonst: &str) -> Result<(), String> {
        let grund = self.grund(
            wf,
            "Was soll der neue Plan anders machen? Eine Zeile, das Modell bekommt sie.",
        )?;
        self.planung_oeffnen(wf, if grund.is_empty() { sonst } else { &grund })
    }

    /// Öffnet die Planung wieder (`arbeitsplan neu`).
    fn planung_oeffnen(&mut self, wf: &str, grund: &str) -> Result<(), String> {
        self.rufen(
            &["arbeitsplan", "neu"],
            &[
                ("db", &self.db()),
                ("task", wf),
                ("von", &self.von),
                ("grund", grund),
            ],
        )?;
        Ok(())
    }

    /// Bericht im Fenster und als Datei neben dem Event Store; Exit-Code nach dem Ergebnis.
    fn berichten(&mut self, wf: &str) -> Result<i32, String> {
        let (text, ergebnis, offen) = {
            let tm = lesend(&self.e.event_store)?;
            let b = bericht::erstellen(&tm, wf)?;
            let offen = !tm.get(wf).map_err(|e| e.to_string())?.state.is_final();
            let mut text = b.text()?;
            text.push_str(&einsicht::abschnitt(
                &tm,
                wf,
                &self.verzeichnis(wf)?,
                einsicht::Art::Schreiben,
            ));
            (text, b.ergebnis, offen)
        };
        let datei = self.ablegen(wf, "bericht.md", &text)?;
        self.sagen("")?;
        write!(self.out, "{text}")
            .and_then(|()| self.out.flush())
            .map_err(|e| e.to_string())?;
        self.sagen(&format!("\nDer Bericht liegt auch hier: {datei}"))?;
        if offen {
            self.sagen("Der Auftrag bleibt offen. Derselbe Befehl setzt ihn fort.")?;
        }
        Ok(
            if matches!(
                ergebnis,
                Ergebnis::FertigUndGeprueft | Ergebnis::PruefkommandoBestanden
            ) {
                0
            } else {
                NICHT_FERTIG
            },
        )
    }
}

/// Eingabe mit den Verwechslungen, die im Code nicht vorkommen können: Er besteht aus `0` bis `9` und
/// `a` bis `f`, also ist ein `l` immer eine 1 und ein `o` immer eine 0.
fn code_lesbar(z: &str) -> String {
    let Some(code) = z.strip_prefix("ja ") else {
        return z.to_owned();
    };
    let code: String = code
        .trim()
        .chars()
        .map(|c| match c.to_ascii_lowercase() {
            'l' => '1',
            'o' => '0',
            c => c,
        })
        .collect();
    format!("ja {code}")
}

/// Die Rückfrage `nr` zu einem Ordner oder einer Datei: was genau erlaubt würde, ohne ein Wort des
/// Modells. Die Pfade sind so weit geprüft, dass sie nichts anderes vortäuschen
/// ([`bereiche::GRUND_ANZEIGE`]).
fn rueckfrage_text(wf: &str, r: &WriteAccessRequest, nr: usize, u: &Value) -> String {
    let schritt = u["arbeitsplan"]["schritte"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|s| {
            s["id"]
                .as_str()
                .is_some_and(|id| proxy_plan::schritt_task_id(wf, id) == r.occasion.step)
        })
        .map(|s| format!(", Schritt {}", s["nummer"]))
        .unwrap_or_default();
    let (was, wo, umfang) = if r.access.folder {
        (
            "in einem Ordner außerhalb des Projekts schreiben",
            format!("\n  Ordner:  {}", r.access.path),
            "für diesen Ordner mit allen Unterordnern",
        )
    } else {
        (
            "eine Datei schreiben, nach der der Proxy einzeln fragt (Skript, Baudatei oder direkt auf \
             dem Laufwerk)",
            String::new(),
            "nur für diese eine Datei",
        )
    };
    format!(
        "\nRückfrage {nr} von höchstens {MAX_WRITE_ACCESS_REQUESTS} (vom Proxy, nicht vom Modell):\n\
         Das Modell möchte {was}.\n  Auftrag: {wf}{schritt}\n  Datei:   {}{wo}\n\
         Ihr Ja gilt {umfang}, nur zum Schreiben und nur in diesem Auftrag. Eine Kopie der alten \
         Fassung legt der Proxy nicht an.\nSHA-256: {}",
        r.occasion.file, r.sha256
    )
}

/// Fremder Text ungekürzt; lange Zeilen gehen eingerückt weiter.
fn ganz(t: &str) -> String {
    fremde_zeilen(t).join("\n      ")
}

/// Die Projekt-Shell in Worten: alles, was der Mensch damit erlaubt.
fn shell_text(v: &Value) -> Result<String, String> {
    let a = &v["angabe"];
    let g = &a["grenzen"];
    let zahl = |n: &str| g[n].as_u64().unwrap_or_default();
    let (tag, zeit) = ortszeit(a["gueltig_bis_ms"].as_i64().unwrap_or_default())?;
    let werkzeuge: Vec<String> = a["werkzeuge"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|w| format!("\n    {}", ganz(w)))
        .collect();
    Ok(format!(
        "\nProjekt-Shell (vom Proxy, nicht vom Modell):\n  Hier laufen beliebige Programme im Container, \
         ohne Netz. Das Modell wählt die Kommandos selbst.\n  Projekt: {}\n  Das Modell arbeitet in einer \
         Kopie. Ins Projekt kommen am Ende nur geprüfte Dateien; Baudateien, Skripte und Löschungen erst \
         nach Ihrem Ja.\n  Höchstens {} Kommandos, jedes höchstens {} Sekunden, gültig bis {tag}, {zeit} Uhr.\n  \
         Je Kommando höchstens {} Prozesse, {} MB Speicher und {} MB neue Daten.\n  Programme aus:{}\n\
         SHA-256: {}",
        ganz(a["projekt"].as_str().unwrap_or("?")),
        a["max_aufrufe"].as_u64().unwrap_or_default(),
        zahl("wandzeit_ms") / 1000,
        zahl("prozesse"),
        zahl("speicher_job_mb"),
        zahl("platte_mb"),
        werkzeuge.concat(),
        v["sha256"].as_str().unwrap_or_default(),
    ))
}

/// Eine Datei der Übernahme mit dem, was mit ihr geschieht.
fn uebernahme_zeile(d: &Value) -> String {
    let art = match d["art"].as_str() {
        Some("neu") => "neu",
        Some("geloescht") => "wird GELÖSCHT",
        _ => "geändert",
    };
    let warum = match d["frage"].as_str() {
        Some("startwirkung") => ", kann beim Bauen oder Öffnen Programme starten",
        Some("skript") => ", ist ein Skript",
        _ => "",
    };
    format!(
        "  {} ({art}{warum})",
        ganz(d["pfad"].as_str().unwrap_or("?"))
    )
}

/// Alle Unterschiede einer Übernahme als Text.
fn uebernahme_datei(dateien: &[Value]) -> String {
    let mut t = String::new();
    for d in dateien {
        t.push_str(&format!("{}\n", uebernahme_zeile(d)));
        for z in d["unterschied"].as_array().into_iter().flatten() {
            for z in fremde_zeilen(z.as_str().unwrap_or_default()) {
                t.push_str(&format!("{FREMD}{z}\n"));
            }
        }
    }
    t
}

/// Der Prüfplan in Worten: alles, was der Mensch damit erlaubt.
fn pruefplan_text(p: &Pruefplan) -> Result<String, String> {
    let (tag, zeit) = ortszeit(p.gueltig_bis_ms)?;
    let mut t = format!(
        "\nPrüfplan für {} (vom Proxy, nicht vom Modell):\n  Höchstens {} Prüfläufe in der Sandbox, \
         gültig bis {tag}, {zeit} Uhr.",
        p.arbeitsordner, p.max_laeufe
    );
    for r in &p.rezepte {
        if let Some(rust) = r.sprache.rust() {
            t.push_str(&format!(
                "\n  Rezept {}: übersetzt die Rust-Pakete {} mit rustc in der Sandbox und führt nichts \
                 davon aus.\n    Tests und Clippy laufen nicht.\n    Optionen: {}",
                r.name,
                rust.pakete.join(", "),
                r.optionen.join(" "),
            ));
            if let Some(sha) = &rust.rust_paket {
                t.push_str(&format!("\n    Fremde Pakete aus dem Rust-Paket {sha}"));
            }
            continue;
        }
        if let Some(k) = r.sprache.kommando() {
            t.push_str(&format!(
                "\n  Prüfkommando: FÜHRT in einer frischen Kopie des Projekts in der Sandbox AUS (höchstens {} \
                 Sekunden):\n    {}\n    Bestanden heißt: Es endet mit Exit-Code 0. Baudateien und Tests kann das \
                 Modell selbst geändert haben.",
                k.wandzeit_s,
                ganz(&k.text)
            ));
            continue;
        }
        let ziel = match &r.ziel {
            PlanZiel::Programm(n) => n.as_str(),
            PlanZiel::Objekte(_) => "Objektdateien",
        };
        t.push_str(&format!(
            "\n  Rezept {}: baut {ziel} aus {}",
            r.name,
            r.quellen.join(", ")
        ));
        if let Some(tp) = &r.testprogramme {
            t.push_str(&format!(
                " und jeder Datei {}, auch neuen vom Modell",
                tp.muster.join(", ")
            ));
        }
        if let Some(test) = &r.test {
            t.push_str(&format!(
                ",\n    und FÜHRT {ziel} IN DER SANDBOX AUS (höchstens {} Sekunden)",
                test.wandzeit_s
            ));
        }
        t.push_str(&format!(
            ".\n    Optionen: {} {}",
            r.optionen.join(" "),
            r.link_optionen.join(" ")
        ));
    }
    if let Some(test) = crate::start::rezept(p).and_then(|r| r.test.as_ref()) {
        t.push_str(&format!(
            "\n  Das Modell darf das Programm aus app/ in der Sandbox selbst STARTEN, mit Argumenten und \
             Eingabetext\n    seiner Wahl (je Start höchstens {} Sekunden, {}).",
            test.wandzeit_s,
            match p.max_starts {
                Some(n) => format!("höchstens {n} Starts zusätzlich zu den Prüfläufen"),
                None => "jeder zählt als Prüflauf".to_owned(),
            }
        ));
    }
    t.push_str(&format!("\nSHA-256: {}", p.sha256().as_str()));
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T-1b: Wer zustimmt, liest, dass nur übersetzt wird und woher fremde Pakete kommen.
    #[test]
    fn pruefplan_fuer_rust_in_worten() {
        let sha = "a".repeat(64);
        let plan = format!(
            r#"{{ "version": 6, "projekt": "p", "arbeitsordner": "/w/p", "max_laeufe": 8,
                 "gueltig_bis_ms": 1765400000000, "tabelle_version": 1,
                 "broker": {{ "version": "0.6.0", "konfig_sha256": "{sha}" }},
                 "rezepte": [{{ "name": "rust", "dateien": [], "quellen": [],
                   "sprache": {{ "rust": {{ "pakete": ["crates/*", "tools/x"], "rust_paket": "{sha}" }} }},
                   "optionen": ["-Dunsafe_code"], "link_optionen": [], "ziel": {{ "objekte": true }} }}] }}"#
        );
        let t = pruefplan_text(&Pruefplan::aus_json(&plan).expect("plan")).expect("text");
        for teil in [
            "Rezept rust: übersetzt die Rust-Pakete crates/*, tools/x mit rustc in der Sandbox und führt \
             nichts davon aus.",
            "Tests und Clippy laufen nicht.",
            "Optionen: -Dunsafe_code",
            &format!("Fremde Pakete aus dem Rust-Paket {sha}"),
        ] {
            assert!(t.contains(teil), "{teil:?} fehlt in {t}");
        }
        assert!(!t.contains("baut") && !t.contains("AUS"), "{t}");
    }
}
