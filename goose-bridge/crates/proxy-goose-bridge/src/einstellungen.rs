//! AP 4, Schritt 5 (ADR-036): Einstellungsdatei für `proxy-goose auftrag` und `bericht`, damit der
//! Mensch die Pfade zu Event Store, Modellprofil und Broker nur einmal angibt.
//!
//! Format wie die Konfiguration des Brokers: je Zeile `name = wert`, Kommentare mit `#`. Ein Wert
//! darf in Anführungszeichen stehen (so kopiert der Windows-Explorer Pfade). Unbekannte und doppelte
//! Namen sind Fehler, nur `gesperrt` darf mehrmals vorkommen. Die Datei bestimmt, welches Programm als Broker startet; deshalb liest sie
//! `proxy_sandbox::ablage::geschuetzt_lesen` (kein Link, nur für den eigenen Benutzer beschreibbar).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Größte Einstellungsdatei.
pub const MAX_BYTES: u64 = 16 * 1024;
/// Name der Datei im Ordner des Benutzers ([`standardpfad`]).
const DATEINAME: &str = "einstellungen.conf";

/// Vorlage für die Fehlermeldung, wenn es die Datei nicht gibt.
pub const BEISPIEL: &str = r"event_store = C:\Users\ich\AppData\Local\proxy\ereignisse\events.db
modellprofil = C:\Users\ich\AppData\Local\proxy\profile.toml
broker = E:\ProxySandbox\bin\proxy-sandbox-broker.exe
broker_konfig = E:\ProxySandbox\bin\broker.conf
pruefling = E:\ProxySandbox\pruefling\pruefling.exe
arbeitsordner = E:\Projekte";

/// Diagnosespur je Aufruf (`--spur`, AP 4.L).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Diagnose {
    #[default]
    Aus,
    /// Zeiten und Größen, keine Texte.
    Technik,
    /// Dazu Texte, getrennt abgelegt.
    Inhalte,
}

/// Wo das Modell in einem Auftrag lesen und schreiben darf (Schritt 6b, ADR-038).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Zugriffsart {
    /// Nur im Projekt.
    #[default]
    Projekt,
    /// Lesen auf den lokalen Laufwerken, Ändern außerhalb des Projekts nach Rückfrage
    /// ([`crate::bereiche`]).
    Laufwerk,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Einstellungen {
    pub event_store: PathBuf,
    pub modellprofil: PathBuf,
    pub broker: PathBuf,
    pub broker_konfig: PathBuf,
    /// Pfad `programm.pruefling` der Broker-Konfiguration: dort liegt das gebaute Testprogramm.
    pub pruefling: PathBuf,
    /// Ordner, in dem die Projekte liegen (Schritt 6, ADR-037): Ein Auftrag startet nur für ein
    /// Projekt darin, und das Modell darf dann im ganzen Projekt schreiben. Ohne Angabe schreibt es
    /// nur in `app`, `src` und `tests`.
    pub arbeitsordner: Option<PathBuf>,
    pub zugriff: Zugriffsart,
    /// Ordner, die auch mit [`Zugriffsart::Laufwerk`] ganz gesperrt bleiben.
    pub gesperrt: Vec<PathBuf>,
    /// Projekt-Shell für das Modell (ADR-049): nur mit `shell = an` und einem Arbeitsordner; jeder Auftrag
    /// braucht dazu die Zustimmung des Menschen.
    pub shell: bool,
    /// Name für Freigaben; ohne Angabe der Benutzername.
    pub von: Option<String>,
    pub diagnose: Diagnose,
    /// Die Datei nennt `diagnose` nicht: Es gilt die Vorgabe ([`Einstellungen::spur`]).
    pub diagnose_offen: bool,
}

impl Einstellungen {
    /// Was ein Auftrag misst: ohne Angabe Zeiten und Größen, denn ohne sie kann der Bericht nicht
    /// sagen, wo die Zeit blieb (ADR-037). `diagnose = aus` schaltet die Messung ab.
    pub fn spur(&self) -> Diagnose {
        if self.diagnose_offen {
            Diagnose::Technik
        } else {
            self.diagnose
        }
    }
}

/// Ort der Datei ohne `--einstellungen`: `%LOCALAPPDATA%\proxy` (Windows, dort schreibt nur der
/// Benutzer) oder `$XDG_CONFIG_HOME/proxy` bzw. `~/.config/proxy`.
pub fn standardpfad() -> Option<PathBuf> {
    let ordner = |v: &str| {
        std::env::var_os(v)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let basis = if cfg!(windows) {
        ordner("LOCALAPPDATA")
    } else {
        ordner("XDG_CONFIG_HOME").or_else(|| ordner("HOME").map(|h| h.join(".config")))
    }?;
    Some(basis.join("proxy").join(DATEINAME))
}

/// Die Datei `angegeben` oder die am [`standardpfad`].
pub fn ort(angegeben: Option<&Path>) -> Result<PathBuf, String> {
    match angegeben {
        Some(p) => Ok(p.to_path_buf()),
        None => standardpfad().ok_or_else(|| "--einstellungen <Datei> fehlt.".into()),
    }
}

/// Liest die Datei am [`ort`].
pub fn lesen(angegeben: Option<&Path>) -> Result<Einstellungen, String> {
    let pfad = ort(angegeben)?;
    if !pfad.exists() {
        return Err(format!(
            "Die Einstellungsdatei {} gibt es nicht. Legen Sie sie mit einem Texteditor an, mit \
             Ihren Pfaden, zum Beispiel:\n\n{BEISPIEL}\n",
            pfad.display()
        ));
    }
    let text = proxy_sandbox::ablage::geschuetzt_lesen(&pfad, MAX_BYTES)
        .map_err(|e| format!("Einstellungsdatei {}: {e}", pfad.display()))?;
    aus_text(&text).map_err(|e| format!("Einstellungsdatei {}: {e}", pfad.display()))
}

fn voller_pfad(name: &str, wert: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(wert);
    if p.is_absolute() {
        Ok(p)
    } else {
        Err(format!(
            "{name}: Der Pfad muss vollständig sein ({}).",
            p.display()
        ))
    }
}

/// Liest den Inhalt der Datei; meldet alle fehlenden Angaben auf einmal.
pub fn aus_text(text: &str) -> Result<Einstellungen, String> {
    const PFADE: [&str; 5] = [
        "event_store",
        "modellprofil",
        "broker",
        "broker_konfig",
        "pruefling",
    ];
    let mut werte: BTreeMap<&str, &str> = BTreeMap::new();
    let mut gesperrt = Vec::new();
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    for (i, zeile) in text.lines().enumerate() {
        let zeile = zeile.trim();
        if zeile.is_empty() || zeile.starts_with('#') {
            continue;
        }
        let nr = i + 1;
        let (name, wert) = zeile
            .split_once('=')
            .map(|(n, w)| (n.trim(), w.trim()))
            .ok_or_else(|| format!("Zeile {nr}: erwartet wird name = wert."))?;
        if !PFADE.contains(&name)
            && !matches!(
                name,
                "arbeitsordner" | "zugriff" | "gesperrt" | "shell" | "von" | "diagnose"
            )
        {
            return Err(format!("Zeile {nr}: {name:?} ist unbekannt."));
        }
        let wert = wert
            .strip_prefix('"')
            .and_then(|w| w.strip_suffix('"'))
            .unwrap_or(wert);
        if wert.is_empty() {
            return Err(format!("Zeile {nr}: {name} hat keinen Wert."));
        }
        if name == "gesperrt" {
            gesperrt.push(voller_pfad(name, wert)?);
            continue;
        }
        if werte.insert(name, wert).is_some() {
            return Err(format!("Zeile {nr}: {name} steht zweimal da."));
        }
    }
    let fehlt: Vec<&str> = PFADE
        .into_iter()
        .filter(|n| !werte.contains_key(n))
        .collect();
    if !fehlt.is_empty() {
        return Err(format!("Es fehlt: {}.", fehlt.join(", ")));
    }
    let pfad = |name: &str| voller_pfad(name, werte.get(name).copied().unwrap_or_default());
    let zugriff = match werte.get("zugriff").copied() {
        None | Some("projekt") => Zugriffsart::Projekt,
        Some("laufwerk") => Zugriffsart::Laufwerk,
        Some(x) => return Err(format!("zugriff = {x}: möglich sind projekt und laufwerk.")),
    };
    match zugriff {
        Zugriffsart::Projekt if !gesperrt.is_empty() => return Err(
            "gesperrt wirkt nur zusammen mit zugriff = laufwerk. Ohne das liest und schreibt das \
                 Modell nur im Projekt."
                .into(),
        ),
        Zugriffsart::Laufwerk if !werte.contains_key("arbeitsordner") => {
            return Err("zugriff = laufwerk braucht die Angabe arbeitsordner.".into())
        }
        _ => {}
    }
    let shell = match werte.get("shell").copied() {
        None | Some("aus") => false,
        Some("an") if werte.contains_key("arbeitsordner") => true,
        Some("an") => return Err("shell = an braucht die Angabe arbeitsordner.".into()),
        Some(x) => return Err(format!("shell = {x}: möglich sind an und aus.")),
    };
    Ok(Einstellungen {
        event_store: pfad("event_store")?,
        modellprofil: pfad("modellprofil")?,
        broker: pfad("broker")?,
        broker_konfig: pfad("broker_konfig")?,
        pruefling: pfad("pruefling")?,
        arbeitsordner: werte
            .contains_key("arbeitsordner")
            .then(|| pfad("arbeitsordner"))
            .transpose()?,
        zugriff,
        gesperrt,
        shell,
        von: werte.get("von").map(|v| (*v).to_owned()),
        diagnose_offen: !werte.contains_key("diagnose"),
        diagnose: match werte.get("diagnose").copied() {
            None | Some("aus") => Diagnose::Aus,
            Some("technik") => Diagnose::Technik,
            Some("inhalte") => Diagnose::Inhalte,
            Some(x) => {
                return Err(format!(
                    "diagnose = {x}: möglich sind aus, technik und inhalte."
                ))
            }
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wurzel() -> &'static str {
        if cfg!(windows) {
            r"C:\p"
        } else {
            "/p"
        }
    }

    fn text(zusatz: &str) -> String {
        let w = wurzel();
        format!(
            "\u{FEFF}# Pfade\r\nevent_store = {w}/s/events.db\r\nmodellprofil=\"{w}/mein \
             profil.toml\"\r\n\r\nbroker = {w}/broker.exe\r\nbroker_konfig = {w}/broker.conf\r\n\
             pruefling = {w}/pruefling.exe\r\n{zusatz}"
        )
    }

    #[test]
    fn liest_pfade_und_wahlfreie_angaben() {
        let e = aus_text(&text("")).expect("gueltig");
        assert_eq!(
            e.modellprofil,
            PathBuf::from(format!("{}/mein profil.toml", wurzel()))
        );
        assert_eq!((e.von, e.diagnose), (None, Diagnose::Aus));
        let e = aus_text(&text("von = Alice B\ndiagnose = technik\n")).expect("gueltig");
        assert_eq!(e.von.as_deref(), Some("Alice B"));
        assert_eq!(e.diagnose, Diagnose::Technik);
    }

    #[test]
    fn lehnt_unklares_ab() {
        for (zusatz, meldung) in [
            ("brocker = /x\n", "Zeile 8: \"brocker\" ist unbekannt"),
            ("broker = /x\n", "Zeile 8: broker steht zweimal da"),
            ("von =\n", "Zeile 8: von hat keinen Wert"),
            ("nur text\n", "Zeile 8: erwartet wird name = wert"),
            (
                "diagnose = alles\n",
                "möglich sind aus, technik und inhalte",
            ),
        ] {
            let g = aus_text(&text(zusatz)).expect_err(zusatz);
            assert!(g.contains(meldung), "{g}");
        }
        assert_eq!(
            aus_text("von = a\n").expect_err("leer"),
            "Es fehlt: event_store, modellprofil, broker, broker_konfig, pruefling."
        );
        let relativ = text("").replace(&format!("{}/broker.exe", wurzel()), "broker.exe");
        assert!(aus_text(&relativ)
            .expect_err("relativ")
            .contains("muss vollständig sein"));
    }

    /// Schritt 6: Der Arbeitsordner ist wahlfrei, sein Pfad vollständig. Ohne Angabe zur Messung wird
    /// gemessen, mit `diagnose = aus` nicht.
    #[test]
    fn arbeitsordner_und_messung() {
        let e = aus_text(&text("")).expect("gueltig");
        assert_eq!(
            (e.arbeitsordner.clone(), e.spur()),
            (None, Diagnose::Technik)
        );
        let e = aus_text(&text(&format!(
            "arbeitsordner = \"{}/meine projekte\"\ndiagnose = aus\n",
            wurzel()
        )))
        .expect("gueltig");
        assert_eq!(
            e.arbeitsordner.clone(),
            Some(PathBuf::from(format!("{}/meine projekte", wurzel())))
        );
        assert_eq!(e.spur(), Diagnose::Aus);
        let e = aus_text(&text("diagnose = inhalte\n")).expect("gueltig");
        assert_eq!(e.spur(), Diagnose::Inhalte);
        let g = aus_text(&text("arbeitsordner = projekte\n")).expect_err("relativ");
        assert!(
            g.starts_with("arbeitsordner: ") && g.contains("vollständig"),
            "{g}"
        );
        let g = aus_text(&text("arbeitsordner =\n")).expect_err("leer");
        assert!(g.contains("arbeitsordner hat keinen Wert"), "{g}");
    }

    /// ADR-049: Die Projekt-Shell ist aus, solange die Datei sie nicht nennt, und braucht den Arbeitsordner.
    #[test]
    fn projekt_shell() {
        let a = format!("arbeitsordner = {}/projekte\n", wurzel());
        for (zusatz, an) in [
            ("", false),
            ("shell = aus\n", false),
            ("shell = an\n", true),
        ] {
            let e = aus_text(&text(&format!("{a}{zusatz}"))).expect("gueltig");
            assert_eq!(e.shell, an, "{zusatz}");
        }
        let g = aus_text(&text("shell = an\n")).expect_err("ohne Arbeitsordner");
        assert!(g.contains("braucht die Angabe arbeitsordner"), "{g}");
        let g = aus_text(&text(&format!("{a}shell = ja\n"))).expect_err("ja");
        assert!(g.contains("möglich sind an und aus"), "{g}");
    }

    /// Schritt 6b: Der Zugriff auf die Laufwerke gilt nur, wenn ihn die Datei nennt, und nie ohne
    /// Arbeitsordner. Eine Sperre, die nichts bewirkte, ist ein Fehler.
    #[test]
    fn zugriff_und_gesperrte_ordner() {
        let w = wurzel();
        assert_eq!(
            aus_text(&text("")).expect("gueltig").zugriff,
            Zugriffsart::Projekt
        );
        let a = format!("arbeitsordner = {w}/projekte\n");
        let e = aus_text(&text(&format!(
            "{a}zugriff = laufwerk\ngesperrt = \"{w}/meine briefe\"\ngesperrt = {w}/fotos\n"
        )))
        .expect("gueltig");
        assert_eq!(e.zugriff, Zugriffsart::Laufwerk);
        assert_eq!(
            e.gesperrt,
            [
                PathBuf::from(format!("{w}/meine briefe")),
                PathBuf::from(format!("{w}/fotos"))
            ]
        );
        for (zusatz, meldung) in [
            (
                "zugriff = laufwerk\n".to_owned(),
                "braucht die Angabe arbeitsordner",
            ),
            (
                format!("{a}zugriff = alles\n"),
                "möglich sind projekt und laufwerk",
            ),
            (
                format!("{a}gesperrt = {w}/fotos\n"),
                "nur zusammen mit zugriff = laufwerk",
            ),
            (
                format!("{a}zugriff = laufwerk\ngesperrt = fotos\n"),
                "gesperrt: Der Pfad muss vollständig sein",
            ),
            (
                format!("{a}zugriff = laufwerk\ngesperrt =\n"),
                "gesperrt hat keinen Wert",
            ),
        ] {
            let g = aus_text(&text(&zusatz)).expect_err(&zusatz);
            assert!(g.contains(meldung), "{g}");
        }
    }

    /// Ohne Datei zeigt die Meldung, wohin sie gehört und was darin steht.
    #[test]
    fn fehlende_datei_zeigt_ein_beispiel() {
        let t = tempfile::tempdir().expect("tempdir");
        let g = lesen(Some(&t.path().join("fehlt.conf"))).expect_err("fehlt");
        assert!(
            g.contains("fehlt.conf") && g.contains("event_store = "),
            "{g}"
        );
    }

    /// Eine für andere beschreibbare Datei könnte ein fremdes Programm als Broker nennen.
    #[cfg(unix)]
    #[test]
    fn fremd_beschreibbar_wird_abgelehnt() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().expect("tempdir");
        let d = t.path().join(DATEINAME);
        std::fs::write(&d, text("")).expect("datei");
        lesen(Some(&d)).expect("eigene Datei");
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o666)).expect("chmod");
        assert!(lesen(Some(&d)).expect_err("offen").contains("Rechte"));
    }
}
