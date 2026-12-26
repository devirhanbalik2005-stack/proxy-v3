//! AP 4.J-a, J-V4: Der „Mensch“ von `proxy-goose broker recover`: liest die Frage auf der
//! Fehlerausgabe und tippt eine Zeile auf der Standardeingabe (`cli::run_mit_eingabe`); für
//! `proxy-goose auftrag` je Frage eine.

use std::io::{BufRead, Read, Write};
use std::sync::{Arc, Mutex};

use proxy_goose_bridge::cli::{run_mit_eingabe, BrokerQuelle};

/// Fehlerausgabe, die der Mensch liest, bevor er tippt.
#[derive(Clone, Default)]
pub struct Geteilt(Arc<Mutex<Vec<u8>>>);

impl Geteilt {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().expect("err")).into_owned()
    }
}

impl Write for Geteilt {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("err").extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Standardeingabe: je Frage eine Zeile, die `antwort` aus der bisherigen Fehlerausgabe bildet
/// (`None`: Ende der Eingabe ohne Zeile).
pub struct Mensch<F: FnMut(&str) -> Option<String>> {
    err: Geteilt,
    antwort: F,
    zeile: Option<Vec<u8>>,
    pos: usize,
}

impl<F: FnMut(&str) -> Option<String>> Read for Mensch<F> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = {
            let b = self.fill_buf()?;
            let n = b.len().min(buf.len());
            buf[..n].copy_from_slice(&b[..n]);
            n
        };
        self.consume(n);
        Ok(n)
    }
}

impl<F: FnMut(&str) -> Option<String>> BufRead for Mensch<F> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        // Schritt 5: ist eine Zeile gelesen, tippt der Mensch die nächste; das Ende der Eingabe bleibt
        if self
            .zeile
            .as_ref()
            .is_some_and(|z| !z.is_empty() && self.pos >= z.len())
        {
            (self.zeile, self.pos) = (None, 0);
        }
        if self.zeile.is_none() {
            let gelesen = self.err.text();
            self.zeile = Some(match (self.antwort)(&gelesen) {
                Some(z) => format!("{z}\n").into_bytes(),
                None => Vec::new(),
            });
        }
        Ok(&self.zeile.as_ref().expect("zeile")[self.pos..])
    }
    fn consume(&mut self, n: usize) {
        self.pos += n;
    }
}

/// Befehl mit Standardeingabe des Menschen; Exit-Code, Ausgabe, Fehlerausgabe.
pub fn rufen_mit_mensch(
    args: &[String],
    quelle: &dyn BrokerQuelle,
    antwort: impl FnMut(&str) -> Option<String>,
) -> (i32, String, String) {
    let err = Geteilt::default();
    let mut m = Mensch {
        err: err.clone(),
        antwort,
        zeile: None,
        pos: 0,
    };
    let mut out = Vec::new();
    let code = run_mit_eingabe(args, &mut m, &mut out, &mut err.clone(), quelle);
    (code, String::from_utf8_lossy(&out).into_owned(), err.text())
}

/// Was der Mensch tippt: die ersten 16 Zeichen des SHA-256 des Befunds aus der Frage.
pub fn bestaetigen(frage: &str) -> Option<String> {
    let i = frage.find("finding sha256: ").expect("sha256 in der Frage") + 16;
    Some(frage[i..i + 16].to_owned())
}

/// Der ganze SHA-256 des Befunds aus der Frage.
pub fn ganzer_hash(frage: &str) -> Option<String> {
    let i = frage.find("finding sha256: ").expect("sha256 in der Frage") + 16;
    Some(frage[i..i + 64].to_owned())
}
