//! Budget der Schichten (H-V3): ein fester Anteil am Kontext des Profils, je Schicht ein fester
//! Anteil davon. Gezählt wird in Zeichen (Unicode-Zeichen des Textes, den das Modell erhält); ein
//! Tokenizer wird nicht gebraucht. Die Werte sind Annahmen und Konstanten; abgestimmt werden sie
//! erst mit einer Messung (D-H1, D-H4).

use crate::schicht::Art;
use crate::{Fehler, RAHMEN};

/// Anteil aller Schichten am Kontext des Profils in Promille (Annahme).
pub const ANTEIL_PROMILLE: usize = 100;
/// Etwa drei Zeichen je Token (wie die Ausgabegrenze IK-1a der Bridge).
pub const ZEICHEN_JE_TOKEN: usize = 3;
/// Obergrenze aller Schichten zusammen in Zeichen, auch bei sehr großem Kontext (Annahme).
pub const GESAMT_MAX: usize = 48_000;
/// Kleinstes Budget einer Schicht in Zeichen: Kopfzeile, Kürzungsvermerk und etwas Inhalt.
pub const MIN_SCHICHT: usize = 200;

/// Budget in Zeichen: gesamt und je Schicht. Die Summe der Schichten und des Rahmens ist nie
/// größer als `gesamt`; jede Schicht hat mindestens [`MIN_SCHICHT`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Budget {
    gesamt: usize,
    schichten: [usize; Art::ALLE.len()],
}

impl Budget {
    /// Budget für einen Kontext von `kontext_tokens` Token: [`ANTEIL_PROMILLE`] davon, bei
    /// [`ZEICHEN_JE_TOKEN`], höchstens [`GESAMT_MAX`] Zeichen. Ist das zu wenig für jede Schicht,
    /// gibt es einen Fehler statt eines Überlaufs.
    pub fn fuer_kontext(kontext_tokens: usize) -> Result<Budget, Fehler> {
        let gesamt = kontext_tokens
            .saturating_mul(ZEICHEN_JE_TOKEN)
            .saturating_mul(ANTEIL_PROMILLE)
            / 1000;
        Self::mit_zeichen(gesamt.min(GESAMT_MAX)).map_err(|_| Fehler::KontextZuKlein {
            kontext_tokens,
            mindestens: mindestens_tokens(),
        })
    }

    /// Budget aus `gesamt` Zeichen: der Rahmen der Nachricht geht ab, der Rest verteilt sich nach
    /// [`Art::anteil`] auf die Schichten (abgerundet).
    pub fn mit_zeichen(gesamt: usize) -> Result<Budget, Fehler> {
        let zu_klein = || Fehler::BudgetZuKlein {
            zeichen: gesamt,
            mindestens: mindestens_zeichen(),
        };
        let verfuegbar = gesamt.checked_sub(RAHMEN).ok_or_else(zu_klein)?;
        let mut schichten = [0; Art::ALLE.len()];
        for art in Art::ALLE {
            let b = verfuegbar.saturating_mul(art.anteil()) / 1000;
            if b < MIN_SCHICHT {
                return Err(zu_klein());
            }
            schichten[art.index()] = b;
        }
        Ok(Budget { gesamt, schichten })
    }

    /// Zeichen für die ganze Nachricht.
    pub fn gesamt(&self) -> usize {
        self.gesamt
    }

    /// Zeichen für die Schicht `art` (Kopfzeile, Inhalt und Kürzungsvermerk).
    pub fn schicht(&self, art: Art) -> usize {
        self.schichten[art.index()]
    }
}

/// Kleinstes `gesamt` für [`Budget::mit_zeichen`].
pub fn mindestens_zeichen() -> usize {
    let verfuegbar = Art::ALLE
        .iter()
        .map(|a| (MIN_SCHICHT * 1000).div_ceil(a.anteil()))
        .max()
        .unwrap_or(0);
    RAHMEN + verfuegbar
}

/// Kleinster Kontext in Token für [`Budget::fuer_kontext`].
pub fn mindestens_tokens() -> usize {
    (mindestens_zeichen() * 1000).div_ceil(ZEICHEN_JE_TOKEN * ANTEIL_PROMILLE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anteile_ergeben_tausend() {
        assert_eq!(Art::ALLE.iter().map(|a| a.anteil()).sum::<usize>(), 1000);
    }

    #[test]
    fn budget_fuer_den_k1_kontext() {
        let b = Budget::fuer_kontext(32_768).expect("budget");
        assert_eq!(b.gesamt(), 9_830);
        let summe: usize = Art::ALLE.iter().map(|&a| b.schicht(a)).sum();
        assert!(summe + RAHMEN <= b.gesamt());
        assert!(Art::ALLE.iter().all(|&a| b.schicht(a) >= MIN_SCHICHT));
    }

    #[test]
    fn grenze_genau_an_der_mindestgroesse() {
        let m = mindestens_zeichen();
        assert!(Budget::mit_zeichen(m).is_ok());
        assert!(Budget::mit_zeichen(m - 1).is_err());
        let t = mindestens_tokens();
        // Steht so in ADR-023.
        assert_eq!((m, t), (2_151, 7_170));
        assert!(Budget::fuer_kontext(t).is_ok());
        assert!(Budget::fuer_kontext(t - 1).is_err());
    }

    #[test]
    fn grosser_kontext_bleibt_unter_der_obergrenze() {
        let b = Budget::fuer_kontext(usize::MAX).expect("budget");
        assert_eq!(b.gesamt(), GESAMT_MAX);
    }
}
