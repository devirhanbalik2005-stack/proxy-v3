//! `proxy-models`: Resource Manager des Proxy (AP 4.G, Plan `ap4/AP4_4G_PLAN.md`).
//!
//! G-V1: Profildatei ([`Profile`]) mit GPUs, Profilen und ihren Modellservern ([`Server`]) und
//! Routing von Rolle zu Stufe ([`Stufe`]) und von Stufe zu Profil. [`Profile::aus_toml`] prüft
//! alles, was ohne laufenden Server geht:
//!
//! - Modellserver nur auf Loopback (`127.0.0.1`, `::1`), nur `http`, kein Name (RM-1);
//! - VRAM-Budget je Profil und GPU unter der Grenze (Standard 90 % des Speichers, RM-3);
//! - Optionen für `llama-server` nur aus einer Allowlist, ohne Download-, Werkzeug- und
//!   Web-Optionen; Modell, Adresse, Kontext und Slots setzt das Profil selbst;
//! - Modelldatei als absoluter lokaler Pfad mit SHA-256; API-Schlüssel nur als Name einer
//!   Umgebungsvariablen.
//!
//! G-V2: Routing nach Stufe ([`Profile::waehlen`]: Regel zuerst, sonst die Antwort des
//! Entscheiders, sonst die Standardstufe; eine ungültige Antwort zählt nie, RM-5) und Slots mit
//! Warteschlange je Profil ([`Warteschlange`]: nie mehr Belegungen als Slots, Reihenfolge nach
//! Stufe und Anfrage, Frist, RM-9). Warten ändert den Zustand eines Task nicht.
//!
//! [`Server::identitaet_pruefen`] vergleicht die Angaben eines laufenden Servers mit dem Profil
//! (RM-2). Das Crate liest keine Dateien, öffnet keine Verbindungen und startet keine Prozesse:
//! Lesen der Datei mit `proxy_sandbox::ablage::geschuetzt_lesen` (RM-4), Verbindung und Zug in
//! der Bridge. Den Server startet in 4.G-a der Benutzer selbst (D-G4).

pub mod profil;
pub mod routing;
pub mod server;
pub mod slots;

pub use profil::{Gpu, Profil, ProfilFehler, Profile, Routing, Stufe, MAX_BYTES};
pub use routing::{Antwort, Herkunft, Wahl};
pub use server::{Adresse, Server, ServerAngaben};
pub use slots::{Anfrage, Ereignis, Warteschlange};
