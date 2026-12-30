//! Meldungen des Rust-Compilers (`rustc --error-format=json`, je Zeile ein JSON-Objekt) als
//! [`Diagnose`] (T-1a, ADR-045).
//!
//! **Herkunft:** Die Typen [`Diagnostic`], [`DiagnosticSpan`], [`DiagnosticSpanLine`],
//! [`DiagnosticSpanMacroExpansion`], [`DiagnosticCode`], [`DiagnosticLevel`] und [`Applicability`]
//! sind aus cargo_metadata 0.23.1 übernommen (Commit `7cc507b09ac0d87bb83de45f61c17dbfb006f51b`,
//! `src/diagnostic.rs`, MIT, siehe `THIRD_PARTY_NOTICES.md`). Weggelassen sind die Ableitungen für
//! das Feature `builder`, `Serialize`, `Hash` und `Display`; Namen, Felder und ihre
//! Beschreibungen sind unverändert.
//!
//! **Eigen** ist nur die Übersetzung ([`zerlegen`]): Die Meldung mit Code und Beschriftung wird
//! ein Fehler oder eine Warnung am Hauptort, jeder weitere Ort und jeder Vorschlag ein Hinweis
//! dahinter. Der Fehler nennt keine andere Zeilennummer, damit [`crate::diagnose::fingerabdruck`]
//! ihn auch nach einer Verschiebung wiedererkennt. Der Proxy wendet keinen Vorschlag an, er zeigt
//! ihn nur.

use serde::Deserialize;

use crate::diagnose::{Diagnose, Schwere};

/// The error code associated to this diagnostic.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct DiagnosticCode {
    /// The code itself.
    pub code: String,
    /// An explanation for the code
    pub explanation: Option<String>,
}

/// A line of code associated with the Diagnostic
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct DiagnosticSpanLine {
    /// The line of code associated with the error
    pub text: String,
    /// Start of the section of the line to highlight. 1-based, character offset in self.text
    pub highlight_start: usize,
    /// End of the section of the line to highlight. 1-based, character offset in self.text
    pub highlight_end: usize,
}

/// Macro expansion information associated with a diagnostic.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct DiagnosticSpanMacroExpansion {
    /// span where macro was applied to generate this code; note that
    /// this may itself derive from a macro (if
    /// `span.expansion.is_some()`)
    pub span: DiagnosticSpan,

    /// name of macro that was applied (e.g., "foo!" or "#[derive(Eq)]")
    pub macro_decl_name: String,

    /// span where macro was defined (if known)
    pub def_site_span: Option<DiagnosticSpan>,
}

/// A section of the source code associated with a Diagnostic
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct DiagnosticSpan {
    /// The file name or the macro name this diagnostic comes from.
    pub file_name: String,
    /// The byte offset in the file where this diagnostic starts from.
    pub byte_start: u32,
    /// The byte offset in the file where this diagnostic ends.
    pub byte_end: u32,
    /// 1-based. The line in the file.
    pub line_start: usize,
    /// 1-based. The line in the file.
    pub line_end: usize,
    /// 1-based, character offset.
    pub column_start: usize,
    /// 1-based, character offset.
    pub column_end: usize,
    /// Is this a "primary" span -- meaning the point, or one of the points,
    /// where the error occurred?
    ///
    /// There are rare cases where multiple spans are marked as primary,
    /// e.g. "immutable borrow occurs here" and "mutable borrow ends here" can
    /// be two separate spans both "primary". Top (parent) messages should
    /// always have at least one primary span, unless it has 0 spans. Child
    /// messages may have 0 or more primary spans.
    pub is_primary: bool,
    /// Source text from the start of line_start to the end of line_end.
    pub text: Vec<DiagnosticSpanLine>,
    /// Label that should be placed at this location (if any)
    pub label: Option<String>,
    /// If we are suggesting a replacement, this will contain text
    /// that should be sliced in atop this span.
    pub suggested_replacement: Option<String>,
    /// If the suggestion is approximate
    pub suggestion_applicability: Option<Applicability>,
    /// Macro invocations that created the code at this span, if any.
    pub expansion: Option<Box<DiagnosticSpanMacroExpansion>>,
}

/// Whether a suggestion can be safely applied.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub enum Applicability {
    /// The suggested replacement can be applied automatically safely
    MachineApplicable,
    /// The suggested replacement has placeholders that will need to be manually
    /// replaced.
    HasPlaceholders,
    /// The suggested replacement may be incorrect in some circumstances. Needs
    /// human review.
    MaybeIncorrect,
    /// The suggested replacement will probably not work.
    Unspecified,
}

/// The diagnostic level
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticLevel {
    /// Internal compiler error
    #[serde(rename = "error: internal compiler error")]
    Ice,
    /// Error
    Error,
    /// Warning
    Warning,
    /// Failure note
    #[serde(rename = "failure-note")]
    FailureNote,
    /// Note
    Note,
    /// Help
    Help,
}

/// A diagnostic message generated by rustc
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct Diagnostic {
    /// The error message of this diagnostic.
    pub message: String,
    /// The associated error code for this diagnostic
    pub code: Option<DiagnosticCode>,
    /// "error: internal compiler error", "error", "warning", "note", "help"
    pub level: DiagnosticLevel,
    /// A list of source code spans this diagnostic is associated with.
    pub spans: Vec<DiagnosticSpan>,
    /// Associated diagnostic messages.
    pub children: Vec<Diagnostic>,
    /// The message as rustc would render it
    pub rendered: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// Übersetzung in das Format des Proxy

/// Quelltext der Standardbibliothek: `/rustc/<commit>/library/…`, mit der Komponente `rust-src` ihr
/// Ort in der Toolchain, oder nur ein Name wie `<anon>`.
fn standardbibliothek(datei: &str) -> bool {
    datei.starts_with("/rustc/")
        || datei.starts_with('<')
        || datei.replace('\\', "/").contains("/lib/rustlib/src/")
}

/// Die Stelle im Projekt: Zeigt ein Ort in ein Makro der Standardbibliothek, gilt die Zeile, in der
/// das Projekt es aufruft.
fn im_projekt(ort: &DiagnosticSpan) -> &DiagnosticSpan {
    let mut o = ort;
    while standardbibliothek(&o.file_name) {
        match &o.expansion {
            Some(e) => o = &e.span,
            None => break,
        }
    }
    o
}

fn eintrag(ort: Option<&DiagnosticSpan>, schwere: Schwere, text: &str) -> Diagnose {
    let ort = ort.map(im_projekt);
    let zahl = |n: usize| u32::try_from(n).ok();
    Diagnose::neu(
        ort.map(|o| o.file_name.as_str()),
        ort.and_then(|o| zahl(o.line_start)),
        ort.and_then(|o| zahl(o.column_start)),
        schwere,
        &einzeilig(text),
    )
}

/// Zeilenumbrüche und Einrückungen werden ein Leerzeichen.
fn einzeilig(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Was ein Vorschlag an einer Stelle tut.
fn vorschlag(ort: &DiagnosticSpan) -> Option<String> {
    let neu = einzeilig(ort.suggested_replacement.as_deref()?);
    Some(if neu.is_empty() {
        "delete it".to_owned()
    } else if ort.byte_start == ort.byte_end {
        format!("insert `{neu}`")
    } else {
        format!("replace it with `{neu}`")
    })
}

fn mit_zusatz(text: &str, zusatz: &[String]) -> String {
    if zusatz.is_empty() {
        text.to_owned()
    } else {
        format!("{text}: {}", zusatz.join(", "))
    }
}

/// Eine Zeile der Ausgabe. `None`: keine Meldung von `rustc`. Leer: eine Meldung ohne eigenen Inhalt
/// (Zählung am Ende, Verweis auf `--explain`).
pub fn zerlegen(zeile: &str) -> Option<Vec<Diagnose>> {
    let zeile = zeile.trim();
    if !zeile.starts_with('{') {
        return None;
    }
    let m = serde_json::from_str::<Diagnostic>(zeile).ok()?;
    let schwere = match m.level {
        DiagnosticLevel::Ice | DiagnosticLevel::Error => Schwere::Fehler,
        DiagnosticLevel::Warning => Schwere::Warnung,
        DiagnosticLevel::Note | DiagnosticLevel::Help => Schwere::Hinweis,
        DiagnosticLevel::FailureNote => return Some(Vec::new()),
    };
    if m.spans.is_empty() && m.code.is_none() && ist_zaehlung(&m.message) {
        return Some(Vec::new());
    }
    let haupt = m.spans.iter().find(|s| s.is_primary).or(m.spans.first());
    let mut text = match &m.code {
        Some(c) => format!("[{}] {}", c.code, m.message),
        None => m.message.clone(),
    };
    if let Some(l) = haupt.and_then(|h| h.label.as_deref()) {
        text.push_str(&format!(" ({l})"));
    }
    let mut aus = vec![eintrag(haupt, schwere, &text)];
    for o in &m.spans {
        if let Some(l) = o.label.as_deref().filter(|_| Some(o) != haupt) {
            aus.push(eintrag(Some(o), Schwere::Hinweis, l));
        }
    }
    for k in &m.children {
        // Woher eine Warnung ihre Stufe hat, hilft beim Beheben nicht
        if k.spans.is_empty() && k.message.starts_with("`#[") {
            continue;
        }
        let zusatz: Vec<String> = k.spans.iter().filter_map(vorschlag).collect();
        let ort = k.spans.iter().find(|s| s.is_primary).or(k.spans.first());
        aus.push(eintrag(
            ort,
            Schwere::Hinweis,
            &mit_zusatz(&k.message, &zusatz),
        ));
    }
    Some(aus)
}

/// `aborting due to 2 previous errors; 1 warning emitted`, `3 warnings emitted`.
fn ist_zaehlung(text: &str) -> bool {
    text.starts_with("aborting due to ")
        || text.ends_with(" warning emitted")
        || text.ends_with(" warnings emitted")
}
