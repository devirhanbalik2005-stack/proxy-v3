# Abnahme T0 bis T11 auf dem Zielrechner (vorbereitet)

Stand: AP 3, Ende. **Alle Tests T0 bis T11 sind NICHT AUSGEFUEHRT.** Die Ausfuehrung auf dem
Zielrechner beginnt erst nach ausdruecklicher Freigabe des Nutzers. Dieses Dokument beschreibt nur,
was dann geschieht.

## 1. Rahmen

- Eigene Testkonfiguration, nie die produktive: eigener `zustand_basis` (leerer Ordner, Journal wird
  mit Freigabe neu angelegt) und eigener `arbeit_basis`. Das produktive Journal wird nicht beruehrt.
- Container: das vorhandene Profil (E-3, normaler AppContainer). Keine Aenderung an ACLs, Profil oder
  Systemkonfiguration; der Broker prueft ACLs nur lesend.
- Testprogramm: `psb_testprog.exe` aus demselben Commit, als `programm.testprog` in der
  Testkonfiguration, in einem Ordner ohne Schreibrechte fuer den Container.
- Ergebnisformat je Test: Befehl, Ausgabe, Exit-Code, Dauer, Bewertung (bestanden / nicht bestanden /
  nicht aussagekraeftig), dazu Commit, Broker-Version und SHA-256 der Konfiguration.
- [offen] Ein Ausfuehrungsweg fehlt noch: Die CI nutzt `crates/proxy-sandbox/tests/e2e.rs`, der
  Journale absichtlich manipuliert (E2E-00, E2E-12) und deshalb auf dem Zielrechner **nicht** laufen
  darf. Vor der Abnahme braucht es einen eigenen Abnahme-Lauf ohne Journal-Manipulation (Vorschlag:
  `tests/abnahme.rs`, `#[ignore]`, nur mit `PSB_ABNAHME_KONFIG`), der die Faelle unten ausfuehrt und das
  Ergebnisformat schreibt.

## 2. Tests

| ID | Inhalt | Ablauf (ueber den Broker) | Erfolgskriterium | Vorarbeit in der CI | Abhaengigkeit |
|---|---|---|---|---|---|
| T0 | Vorbedingungen | Broker mit Testkonfiguration starten: ohne Erhoehung, mit gueltiger Konfiguration; Gegenprobe mit erhoehter Konsole und mit fehlerhafter Konfiguration | startet nur im ersten Fall | Ablehnung bei Erhoehung [Code], Konfigurationspruefung [CI] `sb_konfig_unit` | – |
| T1 | gcc im Container | gcc als Einzelschritte (`cc1`, `as`, `ld`) je eigener Auftrag | Hello World gebaut | M7b: Einzelschritte bauen [CI]; Treiber `gcc` scheitert unter ADR-012 [CI] | **Schrittsteuerung fehlt** (ADR-012) – derzeit nicht ausfuehrbar |
| T2 | Programm im Container | gebautes Programm ueber die Allowlist starten | Ausgabe stimmt | E2E-02 [CI] | T1 |
| T3 | Netzwerk | `testprog tcp 1.1.1.1 443`, `tcp 127.0.0.1 <Port>`, `udp`, `udpdns`, `dns example.com`; Gegenprobe ausserhalb | im Container alles gescheitert, draussen gelungen | E2E-SB1-3 [CI] | – |
| T4 | Schreiben ausserhalb | `testprog schreiben <Benutzerordner>\x.txt`; `testprog links <Ordner> <Datei>` | Schreiben verweigert, keine Datei; Links fuehren nicht hinaus | K2, E2E-SB4, W-07 [CI] | – |
| T5 | Geschuetzten Ordner lesen | `testprog`-Modus zum Lesen einer Datei im Benutzerprofil (Modus `lesen` fehlt noch [offen]) | Lesen verweigert | keiner | Klaerung der Profil-ACL (Freigabe noetig) |
| T6 | CPU und Zeit | `testprog schleife` mit `cpu_ms`; `testprog kernel` mit `cpu_ms` | Ende `cpuzeit` innerhalb Grenze + 250 ms Takt (User+Kernel) | K5, E2E-SB6 [CI] | – |
| T7 | Speicher | Speicheranforderung ueber `speicher_prozess_mb` (Modus fehlt [offen]) | Anforderung scheitert oder Job endet | Grenzen gesetzt [Code] | – |
| T8 | Prozessanzahl | `testprog kind` | Kind scheitert mit 367 | E2E-03K, K9 [CI] | – |
| T9 | Abbruch des Elternprozesses | Harness-Prozess waehrend eines Laufs beenden | Broker und Job enden; Neustart: Recovery nur mit Freigabe | E2E-07, E2E-11, E2E-14 [CI] | – |
| T10 | Ausgabelimit | `testprog ausgabe 200000` | gekuerzt auf 64 KiB, `ausgabe_gekuerzt` | E2E-06 [CI] | – |
| T11 | Herkunft der Compiler-Dateien | SHA-256 der Toolchain gegen Manifest | alle gleich | keiner | Herkunfts- und Lizenzfrage (Entscheidung des Nutzers) |

Zusaetzlich auf dem Zielrechner (SB-Abnahme): SB-5 (`testprog fuellen`, `fuellen_temp` mit einer
kleinen `platte_mb` der Testkonfiguration), SB-7 (`marke`, dann `suchen`).

## 3. Reihenfolge nach Freigabe

1. Abnahme-Lauf bauen (siehe 1., [offen]) und in der CI gegen ein Wegwerfprofil pruefen.
2. Testkonfiguration auf dem Zielrechner anlegen (Nutzer), Hash notieren.
3. T0, T3, T4, T6, T8, T9, T10, SB-5, SB-7.
4. T5 und T7 nach Ergaenzung der Testmodi.
5. T1/T2 erst nach der Schrittsteuerung fuer gcc (AP 4).
6. T11 nach Entscheidung des Nutzers zur Herkunftsfrage.
