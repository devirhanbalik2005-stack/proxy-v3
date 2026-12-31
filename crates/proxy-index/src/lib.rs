//! Lesende Werkzeuge für das Modell im Proxy (AP 4.F, Plan `ap4/AP4_4F_PLAN.md`, D-F1 bis D-F5).
//!
//! In einer Proxy-Sitzung ist `shell` gesperrt, und Goose hat dann kein Werkzeug, das Textdateien
//! liest (IK-5). Dieses Crate liefert die Logik der Werkzeuge der Erweiterung `proxy_index`
//! deterministisch und ohne Goose: [`lesen()`] (`read`) und [`suchen()`] (`search`); für C und
//! C++ mit tree-sitter ([`quelle`]) der [`Index`] im Speicher und die Antworten von `symbols`,
//! `includes` und `callers` ([`index`], F-V2); `symbols` und `callers` auch für Rust (T-1a).
//!
//! Sicherheitsregeln (D-F5): Die Bridge prüft jeden Aufruf vorher mit `proxy-policy` als `read`
//! mit dem aufgelösten Pfad ([`ModellPfad::absolut`]). Dieses Crate liest zusätzlich nur innerhalb
//! des [`Arbeitsordner`], folgt keinem Link und keinem Reparse Point (jeder Bestandteil unterhalb
//! des Arbeitsordners, beim Durchlauf jeder Eintrag), öffnet nur normale Dateien mit genau einem
//! Hardlink und prüft am geöffneten Handle ([`proxy_policy::fs::open_regular_file`]). Alles ist
//! nur lesend; Dateiinhalte gehen als Daten an das Modell (Steuer- und Formatzeichen sichtbar).

pub mod baum;
pub mod index;
pub mod lesen;
pub mod naechste;
pub mod ordner;
pub mod quelle;
mod rust;
pub mod suchen;
pub mod text;

pub use baum::{dateien, dateien_mit, Bestand, Eintrag, Grenzen};
pub use index::{Datei, Index, Stand};
pub use lesen::{ausschnitt, lesen, lesen_mit_text, Dateitext, Seite, MAX_ZEILEN};
pub use naechste::naechste;
pub use ordner::{Arbeitsordner, IndexFehler, ModellPfad};
pub use quelle::{klammern, Klammerfehler, Quelle, Sprache};
pub use suchen::{
    suchen, suchen_mit, Ersatz, Ersatzart, Suchauftrag, Suchergebnis, Treffer, MAX_TREFFER,
};
