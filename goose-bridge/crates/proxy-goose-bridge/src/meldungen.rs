//! MA-01: Meldungen an das Modell zu den festen Fehlerarten des Kerns ([`Fehlerart`]).
//!
//! Der Kern nennt die Art und einen Text für Protokoll und Menschen. Das Modell bekommt zuerst
//! einen Satz mit dem nächsten Schritt, danach den Text des Kerns in Klammern.

use proxy_sandbox::prueflauf::{Fehlerart, PlanFehler};

/// Was das Modell jetzt tun soll, ohne Punkt am Ende.
pub fn naechster_schritt(art: Fehlerart) -> &'static str {
    match art {
        Fehlerart::KeinPlan => {
            "this task has no check plan, so nothing can be built here. Do not call build again; \
             finish your changes, read the changed files once more and say in your answer that \
             nothing was built"
        }
        Fehlerart::Wartet => {
            "the check plan still waits for a human. Do not call build again; finish your changes \
             and say in your answer that nothing was built"
        }
        Fehlerart::Abgelehnt => {
            "a human rejected the check plan. Do not call build again; finish and say in your \
             answer that nothing was built"
        }
        Fehlerart::Zurueckgezogen => {
            "the check plan was withdrawn. Do not call build again; finish and say in your answer \
             which changes were not built"
        }
        Fehlerart::Verbraucht => "all approved check runs are used",
        Fehlerart::Abgelaufen => {
            "the approval of the check plan has expired. Do not call build again; finish and say \
             in your answer which changes were not built"
        }
        Fehlerart::RezeptUnbekannt => {
            "the check plan has no recipe with this name. Call build again with one of the names \
             in the brackets, or without recipe if there is only one"
        }
        Fehlerart::RezeptOffen => {
            "the check plan has several recipes. Call build again with the argument recipe set to \
             one of the names in the brackets"
        }
        Fehlerart::TestUnbekannt => {
            "there is no test program with this name, or more than one. Call build again with one \
             of the names in the brackets, or without test to run all of them"
        }
        Fehlerart::OhneTestprogramme => {
            "this recipe cannot run a single test program. Call build again without test"
        }
        Fehlerart::Stoerung => {
            "the check plan could not be read. This is a fault of the proxy, not of your code. \
             Finish and say in your answer that nothing was built"
        }
    }
}

/// Meldung zu `e`: nächster Schritt, dann der Text des Kerns.
pub fn satz(e: &PlanFehler) -> String {
    format!("{} ({})", naechster_schritt(e.art), e.text)
}
