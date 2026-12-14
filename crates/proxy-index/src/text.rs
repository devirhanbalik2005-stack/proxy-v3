//! Darstellung von Dateitext für das Modell (I-5): Inhalte sind Daten.
//!
//! Steuerzeichen (außer Tab) und unsichtbare Formatzeichen (Bidi-Steuerung, Zeichen ohne Breite,
//! Unicode-Tags) werden als `<U+XXXX>` sichtbar gemacht, damit kein versteckter Text als
//! Anweisung durchgeht. Überlange Zeilen werden gekürzt.

/// Längste angezeigte Zeile in Zeichen.
pub const MAX_ZEILE: usize = 400;

/// Unsichtbare Formatzeichen, die Text verbergen oder umordnen können.
fn unsichtbar(c: char) -> bool {
    matches!(c,
        '\u{00AD}'
        | '\u{061C}'
        | '\u{180E}'
        | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{206F}'
        | '\u{FEFF}'
        | '\u{FFF9}'..='\u{FFFB}'
        | '\u{E0000}'..='\u{E007F}')
}

/// Eine Zeile sichtbar machen und auf `max` Zeichen kürzen.
pub fn sichtbar(zeile: &str, max: usize) -> String {
    let mut aus = String::new();
    let gesamt = zeile.chars().count();
    for (i, c) in zeile.chars().enumerate() {
        if i >= max {
            aus.push_str(&format!(" … [{} more characters]", gesamt - i));
            break;
        }
        if c != '\t' && (c.is_control() || unsichtbar(c)) {
            aus.push_str(&format!("<U+{:04X}>", c as u32));
        } else {
            aus.push(c);
        }
    }
    aus
}

/// Zeilen eines Dateiinhalts (`\n`, `\r\n`, einzelnes `\r` am Zeilenende entfernt). Eine leere
/// Datei hat keine Zeilen; ein abschließender Zeilenumbruch erzeugt keine leere letzte Zeile.
pub fn zeilen(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let t = text.strip_suffix('\n').unwrap_or(text);
    t.split('\n')
        .map(|z| z.strip_suffix('\r').unwrap_or(z))
        .collect()
}

/// Binärdatei: ein NUL-Byte in den ersten 8 KiB.
pub fn binaer(daten: &[u8]) -> bool {
    daten.iter().take(8192).any(|&b| b == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steuer_und_formatzeichen_werden_sichtbar() {
        assert_eq!(sichtbar("a\tb", 10), "a\tb");
        assert_eq!(sichtbar("a\u{1b}[31mb", 20), "a<U+001B>[31mb");
        assert_eq!(sichtbar("x\u{202E}y", 10), "x<U+202E>y");
        assert_eq!(sichtbar("\u{E0041}\u{E0042}", 10), "<U+E0041><U+E0042>");
        assert_eq!(sichtbar("abcdef", 3), "abc … [3 more characters]");
        assert_eq!(sichtbar("äöü", 3), "äöü");
    }

    #[test]
    fn zeilen_und_binaer() {
        assert!(zeilen("").is_empty());
        assert_eq!(zeilen("a\r\nb\n"), vec!["a", "b"]);
        assert_eq!(zeilen("a\n\nb"), vec!["a", "", "b"]);
        assert_eq!(zeilen("\n"), vec![""]);
        assert!(binaer(b"ab\0c"));
        assert!(!binaer("äöü".as_bytes()));
    }
}
