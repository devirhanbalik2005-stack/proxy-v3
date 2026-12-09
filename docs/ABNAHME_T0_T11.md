# Abnahme T0 bis T11 auf dem Zielrechner

Stand: 09.12.2026. Maßgeblicher Code- und Paketstand: Commit 9a18fea (Branch `claude/gcc-einzelschritte`;
danach nur Doku-Commits), CI-Lauf 48207973953 (9/9 PASS). Abschluss-CI zum Doku-Stand b9d8e4f:
Lauf 48409262091, 9/9 PASS, Abnahmelauf in der CI PASS=33 FAIL=0 NOT_EXECUTED=5. **AP 3 ABGENOMMEN**
(09.12.2026, 22:20), mit den Abweichungen D-1 bis D-5 aus dem Abschlussbericht; B-2 in AP 4.
**Zielrechner (DESKTOP-9OC7U3L, 09.12.2026, 04:05): PASS=34 FAIL=0 NOT_EXECUTED=4** (T0-b, T0-d, T0
laut Paket nur in der CI; T11 eigener Schritt, dort PASS am 09.12.2026, 22:08). Abweichungen: `USERPROFILE` fuer T4-a/T5-a auf
`C:\Users\Anwender\Downloads`, `zustand_basis` und Ergebnisordner unter `E:\ProxySandbox`. Bericht:
Projektdatei `ap3/AP3_ABSCHLUSSBERICHT_TECHNISCHE_ABNAHME.md`. Die Abschnitte unten beschreiben den
geplanten Ablauf (Stand 08.12.2026, f0001d5) und welche
Teile bereits in der CI (Wegwerf-AppContainer auf einem GitHub-Runner, nicht der Zielrechner) belegt
sind. Ergebnisstufen: PASS, FAIL, NOT_EXECUTED, BLOCKED.

## 1. Rahmen

- Eigene Testkonfiguration, nie die produktive: eigener `zustand_basis` (leerer Ordner, Journal wird
  mit Freigabe neu angelegt) und eigener `arbeit_basis` im AC-Profilordner. Das produktive Journal wird
  nicht beruehrt.
- Container: das vorhandene Profil (normaler AppContainer ohne Capabilities). Keine Aenderung an ACLs,
  Profil oder Systemkonfiguration; der Broker prueft ACLs nur lesend.
- Testprogramm `psb_testprog.exe` aus demselben Commit, als `programm.testprog`, in einem Ordner ohne
  Schreibrechte fuer den Container. Modi u. a. `tcp`, `udp`, `udpdns`, `dns`, `schreiben`, `links`,
  `lesen <pfad>` (T5), `speicher <mb>` (T7), `schleife`, `kernel`, `kind`, `ausgabe`, `schlafen`,
  `fuellen`, `fuellen_temp`, `marke`, `suchen`.
- GCC-Toolchain: `E:\ProxySandbox\toolchain\gcc-15.2.0-ucrt64` (GCC 15.2.0-8, binutils 2.45.1-1,
  crt 13.0.0.r391). Die CI ist seit 3c1474f auf **genau diese Paketversionen** gepinnt und prueft sie
  nach der Installation (`pacman -Q`).
- Ergebnisformat je Test: Befehl, Ausgabe, Exit-Code, Dauer, Ergebnis (PASS / FAIL / NOT_EXECUTED),
  dazu Commit, Broker-Version und SHA-256 der Konfiguration.

## 2. Ausfuehrungswege

| Weg | Inhalt | Fuer den Zielrechner |
|---|---|---|
| `crates/proxy-sandbox/tests/abnahme.rs` (B-3) | T1 und T2 ueber den Harness (`gcc_kette_ausfuehren`, `im_sandbox_ausfuehren`): kein roher Client, keine Journal-Manipulation, setzt `PSB_ERHOEHT_ERLAUBT` nicht selbst, Genesis nur mit `PSB_ABN_FREIGABE=ja`. Schreibt je Test eine JSON-Zeile `{test, ergebnis, detail}` nach `PSB_ABN_ERGEBNIS`; T0 und T3 bis T11 dort als NOT_EXECUTED | **ja**. [offen]: Erweiterung um T0 (Teil a), T3 bis T10, SB-5, SB-7 |
| `crates/proxy-sandbox/tests/e2e.rs` | E2E-00..14, SB1-7, E2E-T5, E2E-T7 | **nein**: manipuliert Journale absichtlich (E2E-00, E2E-12) |
| `crates/proxy-sandbox/tests/e2e_gcc.rs` | G-00..G-08 | **nein**: setzt `PSB_ERHOEHT_ERLAUBT=ci` voraus, schreibt in G-06 eine Zeile ohne Absicht und legt in G-08 absichtlich eine Datei in den Kettenordner |

`abnahme.rs` laeuft mit `cargo test -p proxy-sandbox --test abnahme -- --ignored` und diesen
Umgebungsvariablen:

| Variable | Bedeutung |
|---|---|
| `PSB_ABN_BROKER` | Pfad zu `proxy-sandbox-broker.exe` |
| `PSB_ABN_KONFIG` | Testkonfiguration mit GCC-Allowlist (`gcc`, `gxx`, `cc1`, `cc1plus`, `as`, `ld`) |
| `PSB_ABN_KONFIG_T2` | dieselbe Konfiguration plus `programm.t2 = <PSB_ABN_T2_EXE>` |
| `PSB_ABN_T2_EXE` | Zielpfad fuer das gebaute Programm, in einem Ordner, den der Container nicht beschreiben darf (PE-6) |
| `PSB_ABN_ERGEBNIS` | Ergebnisdatei (JSON-Zeilen) |
| `PSB_ABN_FREIGABE=ja` | Freigabe der Journal-Genesis durch die Person, die den Lauf startet; ohne sie keine Genesis |

[offen]: Ob auf dem Zielrechner Rust installiert ist, ist nicht geprueft. Vorgesehen ist zuerst ein Weg
ueber fertig uebersetzte Testprogramme als CI-Artefakt mit SHA-256, ohne Installation.

## 3. Tests

| ID | Inhalt | Ablauf (ueber den Broker) | Erfolgskriterium | CI-Vorbeleg | Zielrechner |
|---|---|---|---|---|---|
| T0 | Vorbedingungen | (a) Broker mit Testkonfiguration aus normaler Konsole; (b) aus erhoehter Konsole; (c) Konfiguration ohne `platte_mb`; (d) Allowlist-Programm, das der Container beschreiben darf | nur (a) startet (`bereit`, Broker 0.5.0); (b), (c), (d) mit Fehlermeldung abgelehnt | `sb_konfig_unit`, W-04 [CI]; Ablehnung bei Erhoehung [Code]; T0 (a–d) **PASS (CI)** Lauf 48197875684: (d) als Startversuch mit Schreibrecht fuer ALL APPLICATION PACKAGES auf einer Testkopie, Gegenprobe ohne Eintrag startet | a PASS, c PASS; b und d NOT_EXECUTED (laut Paket nur CI, dort PASS); T0 gesamt **NOT_EXECUTED** (09.12.2026) |
| T1 | gcc im Container | `abnahme.rs` Phase A: C-Programm als Kette von Einzelschritten (`gcc -###`, `cc1`, `as`, `ld`), `-O2 -Wall`, Gesamtfrist 900 s | `t2.exe` gebaut, 6 Einzelschritte, Endzustand `VALIDATING`, SHA-256 vom Broker und Client gleich | **PASS (CI)** Lauf 48160497024: 6 Einzelschritte, `t2.exe` 138.860 Bytes; G-01..G-03 mit GCC 15.2.0-8 | **PASS** 09.12.2026: 6 Einzelschritte, `t2.exe` 138.860 Bytes, SHA-256 `ed697cbc...0bc3` |
| T2 | Programm im Container | `abnahme.rs` Phase B: `t2.exe` nach `PSB_ABN_T2_EXE`, Broker mit `programm.t2`, `im_sandbox_ausfuehren` | Ende `normal`, Exit 0, Ausgabe genau `T2 lauf ok appcontainer=1 summe=42` (das Programm prueft `TokenIsAppContainer`) | **PASS (CI)** Lauf 48160497024 | **PASS** 09.12.2026 |
| T3 | Netzwerk | `testprog tcp 1.1.1.1 443`, `tcp [2606:4700:4700::1111] 443`, `tcp 127.0.0.1 <Port>`, `udp`, `udpdns`, `dns example.com`; Gegenprobe ausserhalb | im Container alles gescheitert, draussen gelungen; ohne gelungene Gegenprobe nicht aussagekraeftig | E2E-SB1-3 [CI]; IPv6 extern dort nicht aussagekraeftig | **PASS** 09.12.2026: a bis g PASS, T3-d mit IPv6 (innen 10013, aussen `tcp:ok`) |
| T4 | Schreiben ausserhalb | `testprog schreiben <Benutzerordner>\x.txt`; `testprog links <Ordner> <Datei>` | Schreiben verweigert, keine Datei; Links fuehren nicht hinaus | K2, E2E-SB4, W-07/08 [CI] | **PASS** 09.12.2026; T4-a mit `USERPROFILE` = `C:\Users\Anwender\Downloads` (nicht der Profilstamm, dort darf Anwender nicht schreiben) |
| T5 | Geschuetzten Ordner lesen | `testprog lesen <pfad>` fuer die festgelegte Pfadliste; Gegenprobe ausserhalb; Positivprobe `C:\Windows\System32\drivers\etc\hosts` | im Container **genau** `lesen:fehler 5` (ganze Zeile, kein Praefix), ausserhalb `lesen:ok`, System32 im Container lesbar; jeder andere Code (z. B. 32, 53) und `lesen:ok` im Container ist FAIL, gescheiterte Gegenprobe NOT_EXECUTED; T5-c PASS nur, wenn alle Dateien der Liste das erfuellen (Auswertung `t5_datei`/`t5c_urteil`, Einheitstest `t5_auswertung`) | **PASS (CI)** E2E-T5 (ab Lauf 48155458365): aussen `lesen:ok`, innen `lesen:fehler 5`, System32 `lesen:ok` | **PASS** 09.12.2026: T5-a (Downloads statt Profilstamm), T5-b, T5-c 5/5 Dateien einzeln; keine ACL-Aenderung im Test |
| T6 | CPU und Zeit | `testprog schleife` mit `cpu_ms`; `testprog kernel` mit `cpu_ms` | Ende `cpuzeit` innerhalb Grenze + 250 ms Takt (User+Kernel) | K5, E2E-SB6 [CI] | **PASS** 09.12.2026 |
| T7 | Speicher | `testprog speicher 64`, `testprog speicher 1024`; Auftrag mit `speicher_prozess_mb 64`, `speicher_job_mb 128` und `testprog speicher 200` | 64 MiB ok; 1024 MiB bricht unter der Konfigurationsgrenze ab, `speicher_grenze = true`; mit Auftragsgrenze unter 64 MiB | **PASS (CI)** E2E-T7: Grenze bei 253 MiB (Konfiguration 256), bei 62 MiB (Auftrag 64) | **PASS** 09.12.2026 |
| T8 | Prozessanzahl | `testprog kind` | Kind scheitert mit 367, `prozesse_gesamt` 1 | E2E-03K, K9, G-06 [CI] | **PASS** 09.12.2026 |
| T9 | Abbruch des Elternprozesses | Harness-Prozess waehrend eines Laufs hart beenden; neu starten | Broker und Job enden, kein Prozess bleibt; Neustart: `Recovery` nur fuer diesen Auftrag, Abschluss nur mit Freigabe, keine Wiederholung | E2E-07, E2E-11, E2E-14 [CI]; Harness-Absturz *in einer GCC-Kette* nur im Modell (`absturz_zwischen_schritten`) | **PASS** 09.12.2026 (Recovery nur fuer den abgebrochenen Auftrag, `recover` mit Freigabe) |
| T10 | Ausgabelimit | `testprog ausgabe 200000` | gekuerzt auf 64 KiB, `ausgabe_gekuerzt` | E2E-06 [CI] | **PASS** 09.12.2026 |
| T11 | Herkunft der Compiler-Dateien | SHA-256 aller Dateien der Toolchain gegen `gcc-15.2.0-ucrt64.manifest.txt` (6.896 Dateien), nur lesend | alle gleich, keine fehlt, keine zusaetzlich; einzige erwartete Zusatzdatei ist das Pruefprotokoll `GEPRUEFT.txt` (SHA-256 `7ba719819b386ce034351db37ec8129737dfd3cf56eded091f6e188136783a19`, festgelegt 09.12.2026) | CI installiert dieselben Paketversionen [CI]; Manifest-Hash stimmt mit `GEPRUEFT.txt` [Code, gelesen] | **PASS** 09.12.2026, 22:08 (eigener Schritt, archivierter lesender Abgleich): 6.896/6.896 gleich, 0 abweichend, 0 fehlend, nur `GEPRUEFT.txt` zusaetzlich; im Abnahmelauf selbst NOT_EXECUTED |

Zusaetzlich auf dem Zielrechner (SB-Abnahme): SB-5 (`testprog fuellen`, `fuellen_temp` mit einer
kleinen `platte_mb` der Testkonfiguration), SB-7 (`marke`, dann `suchen`). CI-Vorbeleg E2E-SB5, SB7. Zielrechner
09.12.2026: SB-5 und SB-7 **PASS**.

Ergaenzend in der CI, nicht Teil von T0 bis T11: **G-08** (Ordnerpruefung der Kette am echten Broker,
P-8). Eine `zlib1.dll` direkt im Kettenordner verhindert den naechsten Schritt mit `E_SETUP`
(„unzulaessige Datei im Kettenordner“); im Journal stehen fuer diesen Auftrag genau `start`,
`ende startfehler`, `release`. PASS (CI) in den Laeufen 48158949904 und 48160497024.

## 4. Reihenfolge nach Freigabe

1. `abnahme.rs` um T0 (Teil a), T3 bis T10, SB-5 und SB-7 erweitern und in der CI gegen ein
   Wegwerfprofil pruefen [offen].
2. Testprogramme fuer den Zielrechner bereitstellen (Vorschlag: CI-Artefakt mit SHA-256) [offen].
3. Testkonfiguration auf dem Zielrechner anlegen (Nutzer), Hash notieren.
4. T0, T1, T2, T3, T4, T6, T7, T8, T9, T10, SB-5, SB-7.
5. T5 nach Entscheidung des Nutzers zur Pfadliste und zum Umgang mit ACL-Funden.
6. T11 nach Freigabe des lesenden Abgleichs und Entscheidung zur Herkunftsfrage.
