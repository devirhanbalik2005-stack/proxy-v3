//! `proxy-goose-bridge`: Anbindung von Goose an den Proxy (ADR-018, AP 4.C).
//!
//! Goose ist der Upstream-Stand `9cb35ed` mit zwei additiven Patches
//! (`goose-bridge/patches/`):
//!
//! - **P-A** `StateMachineServicesConfig::extra_inspectors`: zusätzliche
//!   `ToolInspector`, die vor den Goose-eigenen laufen.
//! - **P-B** `TurnSettings::extra_operations`: zusätzliche Operationen, die
//!   vor den zugbeendenden Goose-Operationen (Stop-Hook, Abbruch bei Fehler,
//!   Zuggrenze) laufen: vor jeder Inferenz, nach Werkzeugergebnissen, nach
//!   einer Verdichtung und am Ende eines Zuges.
//!
//! G-1 bindet Goose nur ein. Inspector, Operationen und Ereignisse folgen in
//! G-2.

pub use goose::agents::{ExtraInspectors, StateMachineServicesConfig, TurnSettings};

#[cfg(test)]
mod tests {
    use super::*;

    /// Übersetzt nur mit angewendeten Patches (Felder aus P-A und P-B).
    #[test]
    fn patches_sind_angewendet() {
        fn p_a(config: &mut StateMachineServicesConfig) -> bool {
            config.extra_inspectors.is_none()
        }
        fn p_b(settings: &TurnSettings) -> usize {
            settings.extra_operations.len()
        }
        let _ = (
            p_a as fn(&mut StateMachineServicesConfig) -> bool,
            p_b as fn(&TurnSettings) -> usize,
        );
    }
}
