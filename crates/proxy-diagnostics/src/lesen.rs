//! Liest die Dateien einer Spur. Was fehlt, wird benannt und nie ergänzt: unlesbare Zeilen, Lücken
//! in der Zeilennummer, ein fehlender Schluss.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use crate::eintrag::{Eintrag, Kopf, Schluss, VERSION};

/// Größte Datei, die gelesen wird (Aufnahme: [`crate::schreiber::GRENZE_BYTES`]).
const MAX_BYTES: u64 = 2 * crate::schreiber::GRENZE_BYTES;

/// Eine gelesene Datei (ein Prozess).
#[derive(Debug, Clone, PartialEq)]
pub struct Spurdatei {
    pub name: String,
    pub kopf: Kopf,
    pub eintraege: Vec<Eintrag>,
    /// Fehlt er, endete der Prozess, ohne die Spur zu schließen.
    pub schluss: Option<Schluss>,
    /// Zeilen, die kein gültiger Eintrag dieser Spur sind (ohne die abgeschnittene letzte).
    pub unlesbar: u64,
    /// Die letzte Zeile endet mittendrin (hartes Ende während des Schreibens).
    pub abgeschnitten: bool,
    /// Zeilennummern, die fehlen (verworfen, Schreibfehler oder unlesbar).
    pub luecken: u64,
}

/// Liest den Text einer Datei.
pub fn text(name: &str, inhalt: &str) -> Result<Spurdatei, String> {
    let fehler = |g: String| format!("{name}: {g}");
    let mut zeilen = inhalt.split('\n').filter(|z| !z.is_empty()).peekable();
    let erste = zeilen.next().ok_or_else(|| fehler("empty file".into()))?;
    let kopf: Kopf =
        serde_json::from_str(erste).map_err(|e| fehler(format!("no trace header ({e})")))?;
    if kopf.art != "kopf" {
        return Err(fehler("no trace header".into()));
    }
    if kopf.v != VERSION {
        return Err(fehler(format!(
            "trace format {} is not supported (only {VERSION})",
            kopf.v
        )));
    }
    let vollstaendig = inhalt.ends_with('\n');
    let mut aus = Spurdatei {
        name: name.to_owned(),
        eintraege: Vec::new(),
        schluss: None,
        unlesbar: 0,
        abgeschnitten: false,
        luecken: 0,
        kopf,
    };
    let mut nummern = BTreeSet::new();
    while let Some(z) = zeilen.next() {
        let v: Option<Value> = serde_json::from_str(z).ok();
        let schluss = v.as_ref().is_some_and(|v| v["art"] == "schluss");
        let passt =
            |trace: &str, prozess: &str| trace == aus.kopf.trace && prozess == aus.kopf.prozess;
        match v {
            Some(v) if schluss => match serde_json::from_value::<Schluss>(v) {
                Ok(s) if passt(&s.trace, &s.prozess) => {
                    nummern.insert(s.zeile);
                    aus.schluss = Some(s);
                }
                _ => aus.unlesbar += 1,
            },
            Some(v) => match serde_json::from_value::<Eintrag>(v) {
                Ok(e) if passt(&e.trace, &e.prozess) => {
                    nummern.insert(e.zeile);
                    aus.eintraege.push(e);
                }
                _ => aus.unlesbar += 1,
            },
            None if zeilen.peek().is_none() && !vollstaendig => aus.abgeschnitten = true,
            None => aus.unlesbar += 1,
        }
    }
    let hoechste = nummern.last().copied().unwrap_or(0);
    aus.luecken = hoechste - nummern.len() as u64;
    Ok(aus)
}

/// Alle Dateien `spur-*.jsonl` eines Ordners, nach Beginn geordnet.
pub fn ordner(pfad: &Path) -> Result<Vec<Spurdatei>, String> {
    let (dateien, unlesbar) = ordner_teilweise(pfad)?;
    match unlesbar.into_iter().next() {
        Some(g) => Err(g),
        None => Ok(dateien),
    }
}

/// Wie [`ordner`], mit jeder lesbaren Datei; dazu je unlesbarer der Grund.
pub fn ordner_teilweise(pfad: &Path) -> Result<(Vec<Spurdatei>, Vec<String>), String> {
    let fehler = |e: std::io::Error| format!("--spur {}: {e}", pfad.display());
    let (mut aus, mut unlesbar) = (Vec::new(), Vec::new());
    for e in std::fs::read_dir(pfad).map_err(fehler)? {
        let e = e.map_err(fehler)?;
        let name = e.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("spur-") && name.ends_with(".jsonl")) {
            continue;
        }
        if e.metadata().map_err(fehler)?.len() > MAX_BYTES {
            unlesbar.push(format!("{name}: larger than {MAX_BYTES} bytes"));
            continue;
        }
        match std::fs::read(e.path())
            .map_err(fehler)
            .and_then(|b| text(&name, &String::from_utf8_lossy(&b)))
        {
            Ok(d) => aus.push(d),
            Err(g) => unlesbar.push(g),
        }
    }
    unlesbar.sort();
    aus.sort_by(|a, b| (a.kopf.utc_us, &a.kopf.prozess).cmp(&(b.kopf.utc_us, &b.kopf.prozess)));
    Ok((aus, unlesbar))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inhalte::Geheimnisse;
    use crate::schreiber::{Einrichtung, Schritt, Spur, GRENZE_BYTES};
    use crate::Status;

    fn spur(ordner: &Path) -> Spur {
        Spur::anlegen(Einrichtung {
            ordner: ordner.to_owned(),
            trace: "a".repeat(32),
            task: "t".into(),
            programm: "p".into(),
            version: "1".into(),
            befehl: "zug".into(),
            inhalte: false,
            geheim: Geheimnisse::default(),
            grenze_bytes: GRENZE_BYTES,
        })
        .expect("spur")
    }

    fn inhalt() -> String {
        let d = tempfile::tempdir().expect("tempdir");
        let s = spur(d.path());
        let a = s.beginn(Schritt::neu("m", "f", "x"));
        s.punkt(Schritt::neu("m", "f", "y").eltern(a.nr()), Status::Ok);
        a.ende(Status::Ok, Schritt::default());
        s.schliessen(Status::Ok);
        std::fs::read_to_string(s.datei().expect("datei")).expect("lesen")
    }

    #[test]
    fn vollstaendige_datei() {
        let d = text("spur-p1.jsonl", &inhalt()).expect("lesbar");
        assert_eq!(d.eintraege.len(), 3);
        assert!(d.schluss.is_some() && !d.abgeschnitten);
        assert_eq!((d.unlesbar, d.luecken), (0, 0));
    }

    /// AK-5: hartes Ende; alles bis zur letzten ganzen Zeile bleibt lesbar.
    #[test]
    fn jede_abgeschnittene_datei_ist_lesbar() {
        let ganz = inhalt();
        let kopf = ganz.find('\n').expect("kopf") + 1;
        for n in kopf..ganz.len() {
            let d = text("x", &ganz[..n]).expect("lesbar");
            assert!(d.schluss.is_none() || n == ganz.len() - 1);
            assert_eq!((d.unlesbar, d.luecken), (0, 0), "{n}");
        }
        assert!(text("x", &ganz[..kopf - 5]).is_err());
        assert!(text("x", "").is_err());
    }

    #[test]
    fn luecken_und_fremde_zeilen() {
        let ganz = inhalt();
        let ohne: String = ganz
            .lines()
            .filter(|z| !z.contains("\"schritt\":\"y\""))
            .map(|z| format!("{z}\n"))
            .collect();
        let d = text("x", &ohne).expect("lesbar");
        assert_eq!((d.eintraege.len(), d.luecken, d.unlesbar), (2, 1, 0));
        let mit = format!(
            "{ganz}kein json\n{}\n",
            ganz.lines().nth(1).expect("zeile").replace("aaaa", "bbbb")
        );
        let d = text("x", &mit).expect("lesbar");
        assert_eq!((d.eintraege.len(), d.unlesbar), (3, 2));
        let neu = ganz.replacen("\"v\":1", "\"v\":2", 1);
        assert!(text("x", &neu)
            .expect_err("Version")
            .contains("not supported"));
    }

    #[test]
    fn ordner_nur_spurdateien() {
        let d = tempfile::tempdir().expect("tempdir");
        for _ in 0..2 {
            spur(d.path()).schliessen(Status::Ok);
        }
        std::fs::write(d.path().join("notiz.txt"), "x").expect("write");
        let l = ordner(d.path()).expect("ordner");
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].kopf.prozess, "p1");
        assert!(ordner(&d.path().join("fehlt")).is_err());
    }
}
