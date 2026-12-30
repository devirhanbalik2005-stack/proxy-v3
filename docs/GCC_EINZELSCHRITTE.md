# GCC-Einzelschritt-Controller (Grundlage ADR-012; Broker-Kette AP 3, Controller AP 4)

Stand: 08.12.2026, Branch `claude/gcc-einzelschritte` @ f0001d5; umgesetzt und in der CI belegt
(Lauf 48160497024, 8/8 Jobs, mit P-1/P-2 (ADR-015), P-3, P-5, P-8/G-08 und dem Abnahmelauf
`abnahme.rs`; GCC 15.2.0-8 wie auf dem Zielrechner). Belegarten wie im Projekt: [Code], [CI],
[Modell], [Annahme], [offen]. Nicht ausgefuehrte Tests sind als **NICHT AUSGEFUEHRT** markiert.

## 1. Ziel und Rahmen

ADR-012 sperrt Kindprozesse fuer alles, was der Broker startet (`CHILD_PROCESS_RESTRICTED`,
`DETACHED_PROCESS`). Der GCC-Treiber (`gcc`, `g++`) startet `cc1`/`cc1plus`, `as` und `collect2`/`ld`
als Kinder und kann deshalb unter der Richtlinie nichts bauen. Der Controller zerlegt einen Bauauftrag
in Einzelschritte und startet **jeden Schritt einzeln ueber den Broker**, jeweils als eigenen Auftrag
(eigene `job_id`, Journalzeile `start`, AppContainer, Job Object, Kind-Richtlinie).

Nicht Teil dieser Arbeit: Aenderungen an produktiven Sandbox-Konfigurationen, Migration des
produktiven Journals, Ausfuehrung auf dem Windows-Rechner des Nutzers, Lizenzentscheidungen.

## 2. Bestandsaufnahme: Was die Broker-Schnittstelle bis 0.4.0 nicht kann

Untersucht: `psb_broker.c`, `psb_win.c`, `sb_kern.c`, `harness.rs`, `abgleich.rs`,
`messphase/messung.py` (M7b). Ergebnis: **Mit der Schnittstelle 0.4.0 ist eine GCC-Kette nicht sicher
moeglich.** Fehlende Schnittstellen, jeweils mit Beleg:

| Nr. | Luecke | Beleg | Folge fuer GCC |
|---|---|---|---|
| S1 | Kein Arbeitsordner ueber Auftraege hinweg | [Code] `B_Starten` legt je Auftrag `arbeit_basis\lauf_<job_id>` neu an; `psb_win_aufraeumen` leert vor jedem Start und nach jedem Ende `arbeit_basis` und `<AC>\Temp` | `a.s` aus `cc1` ist beim Start von `as` geloescht |
| S2 | Keine Eingabedateien | [Code] keine Operation, die Dateien in den Laufordner bringt | Quellen erreichen `cc1` nicht |
| S3 | Keine Ausgabedateien | [Code] einzige Ausgabe ist stdout+stderr (64 KiB) | `.o`/`.exe` kommen nicht heraus |
| S4 | `argv` hoechstens 24 Eintraege, Befehlszeile 8192 Zeichen | [Code] `PSB_MAX_ARGV 24`, `SB_MAX_ARGUMENTE 24`, `SB_ZEILE_ZEICHEN 8192` | `ld` braucht mit MinGW-w64 ca. 40–60 Argumente mit langen Pfaden [Annahme, aus M7b-Protokollen abgeleitet] |
| S5 | Zwischendateien des Treibers liegen in `%TEMP%` | [Code] Umgebung `TEMP=<AC>\Temp`; `gcc -c` erzeugt `ccXXXX.s` dort; M7b setzte `TEMP` auf den Projektordner | `<AC>\Temp` wird zwischen zwei Schritten geleert |
| S6 | `gcc -###` braucht vorhandene Eingabedateien | [Annahme, GCC-Verhalten] | Der Link-Schritt laesst sich erst ermitteln, wenn die `.o` existieren |
| S7 | Harness: Absturz zwischen zwei Schritten bleibt unbemerkt | [Code] `abgleich::aufraeumen` setzt nur Aufgaben mit offenem *Auftrag* auf `RECOVERY_REQUIRED` | Eine halbe Kette stuende nach Neustart weiter in `RUNNING` |

Umgehungen, die **nicht** umgesetzt werden, weil sie unsicher sind:

* Das Harness schreibt/liest direkt im Arbeitsordner: der Ordner liegt im Bereich, den der Container
  beschreiben darf. Ein frueherer Schritt kann dort Junctions, Symlinks oder harte Links anlegen;
  das Harness wuerde ihnen ohne Pruefung folgen (Schreiben ausserhalb, Lesen fremder Dateien).
* Der Treiber mit erlaubten Kindern: in ADR-012 verworfen (`-wrapper`, Plugins).
* `TEMP` auf den Arbeitsordner setzen und das Aufraeumen abschalten: schwaecht SB-7 (Reste frueherer
  Laeufe) fuer alle Auftraege.

## 3. Architektur

```
Harness (Rust, ausserhalb)                         Broker (C, psb/2, 0.5.0)                 AppContainer
---------------------------------------------      -------------------------------------    --------------
gcc::kette_ausfuehren                              Kette (hoechstens eine)
  pruefen (Optionen, Namen, Allowlist)
  TaskManager: kette_begonnen + RUNNING   ------>  kette_oeffnen ---------> arbeit_basis\kette_<id>
  Dateien bereitstellen                   ------>  datei_schreiben (nur vor Schritt 1)
  Schritt 0  gcc -### -S ...              ------>  start(kette_id) -> Journal start -> gcc (-###)
  Schritte   cc1/cc1plus je Quelle        ------>  start(kette_id) ...              -> cc1 ...
  Schritt    gcc -### -c *.s              ------>  start(kette_id)                  -> gcc (-###)
  Schritte   as je Quelle                 ------>  start(kette_id)                  -> as
  [Programm] gcc -### *.o -o prog         ------>  start(kette_id)                  -> gcc (-###)
             ld (statt collect2)          ------>  start(kette_id)                  -> ld
  Ergebnis einsammeln                     <------  datei_lesen (sicher, mit SHA-256)
  TaskManager: kette_beendet + VALIDATING ------>  kette_schliessen -> Ordner loeschen
```

* Jeder Schritt ist ein vollstaendiger Broker-Auftrag: Journal `start` vor dem Prozess, `ende`,
  `release`; Kind-Richtlinie, Grenzen, SB-5/SB-6 wie bisher. Der Controller startet nichts selbst.
* Die Kette selbst schreibt **keine** Journalzeile (Journalformat unveraendert, keine Migration).
  Ihr Ablauf steht im Event Store des Task-Managers.
* Der Container sieht nur den Kettenordner als Arbeitsordner (`cwd`), `<AC>\Temp` wird weiter vor und
  nach jedem Schritt geleert.

## 4. Broker-Schnittstelle (psb/2, additiv, Broker 0.5.0)

Seit Broker 0.6.0 gibt es daneben eine Kette fuer `rustc` mit eigenen Regeln (`PROTOCOL.md` 8b, ADR-046). Fuer
die Kette dieses Dokuments aendert sich dadurch nichts; `rustc` startet darin nicht.

Alle neuen Operationen sind nur im Modus `bereit` erlaubt (sonst wie bisher `E_MODUS`,
`E_INTEGRITAET`, `E_RECOVERY`). Eine Kette ist an den Broker-Prozess gebunden, nicht an das Journal.

### 4.1 Zustaende

| Kette | erlaubt | Uebergang |
|---|---|---|
| keine | `kette_oeffnen`, `start` ohne `kette_id` | `kette_oeffnen` -> bereitstellen |
| bereitstellen | `datei_schreiben`, `datei_lesen`, `start` mit `kette_id`, `kette_schliessen` | erster `start` -> schritte |
| schritte | `start` mit `kette_id`, `datei_lesen`, `kette_schliessen` | `kette_schliessen` -> keine |
| verwaist (neue Verbindung) | nichts mit der alten `kette_id` (`E_STATE`) | naechster `start`/`kette_oeffnen` verwirft sie zuerst |

* `start` ohne `kette_id` bei offener Kette, `start` mit fremder `kette_id`: `E_STATE`.
* `datei_schreiben` nach dem ersten Schritt: `E_STATE`. Begruendung: vor dem ersten Schritt hat noch
  kein Containerprozess den Ordner beruehrt, es gibt nichts, dem ein Schreibvorgang folgen koennte.
* `datei_lesen`, `datei_schreiben`, `kette_schliessen` nur bei freiem Slot (`BUSY`): waehrend eines
  Schritts aendert sich der Ordner.

### 4.2 Operationen

```json
kette_oeffnen    "args":{"kette_id":"<UUID v4>"}                         "result":{"kette_id":"...","phase":"bereitstellen"}
datei_schreiben  "args":{"kette_id":"...","name":"src/a.c","offset":0,"daten_b64":"..."}
                                                                          "result":{"kette_id":"...","name":"...","groesse":1234}
datei_lesen      "args":{"kette_id":"...","name":"a.o","offset":0,"laenge":32768}
                 "result":{"kette_id":"...","name":"a.o","offset":0,"daten_b64":"...","groesse":5678,"sha256":"<64 Hex>"}
kette_schliessen "args":{"kette_id":"..."}                               "result":{"kette_id":"...","phase":"geschlossen"}
start            wie bisher, zusaetzlich optional "kette_id":"..."
```

* `kette_id`: gleiches Format wie `job_id`; je Broker-Prozess nie zweimal (`E_DUPLICATE`).
* `name`: 1..4 Segmente `[A-Za-z0-9_][A-Za-z0-9._+-]{0,63}`, getrennt durch `/`, insgesamt hoechstens
  128 Bytes; kein Segment `.`/`..`, kein Segment endet auf `.`, keine Geraetenamen (`CON`, `NUL`,
  `AUX`, `PRN`, `COM1-9`, `LPT1-9`, auch mit Endung), kein `:`. `datei_lesen` nur ein Segment.
* `datei_schreiben`: nur Anhaengen. `offset` 0 legt die Datei neu an (`CREATE_NEW`, vorhandene Datei:
  `E_STATE`), sonst muss `offset` gleich der aktuellen Groesse sein (`E_STATE`). Stueck hoechstens
  32768 Bytes. Je Kette hoechstens 256 Dateien und 64 MiB (`E_LIMIT`). Fehlende Unterordner legt der
  Broker an.
* `datei_lesen`: Stueck 1..32768 Bytes, `offset` <= `groesse` (sonst `E_LIMIT`), Datei hoechstens
  64 MiB. `sha256` ueber die ganze Datei; der Client prueft, dass alle Stuecke dieselbe Groesse und
  denselben Hash melden und der Hash der zusammengesetzten Bytes gleich ist.
* Fehlercodes: `E_PATH` (Name ungueltig, Datei fehlt, Reparse Point, harter Link, kein normaler
  Datei-Typ, Pfad ausserhalb), `E_SETUP` (Ordner nicht anlegbar/loeschbar), `E_STATE`, `E_LIMIT`,
  `BUSY`. Keiner trennt.

### 4.3 Grenzen

* `argv`: 0..128 Eintraege (`PSB_MAX_ARGV`, `SB_MAX_ARGUMENTE`), weiter je 4096 Bytes; die Anfrage
  bleibt auf 64 KiB begrenzt. Befehlszeile bis 32767 Zeichen (Grenze von `CreateProcessW`).
* Plattengrenze SB-5 zaehlt den Kettenordner (Eingaben eingeschlossen) plus `<AC>\Temp`.

### 4.4 Sicherheit im Windows-Backend

* `kette_oeffnen`: zuerst vollstaendiges Aufraeumen wie vor jedem Start (SB-7, fail closed), dann
  `CreateDirectoryW` (neu) und ein Handle auf den Ordner **ohne** `FILE_SHARE_DELETE`, gehalten bis
  `kette_schliessen`: kein Containerprozess kann den Ordner loeschen, umbenennen oder durch eine
  Junction ersetzen.
* Aufraeumen bei offener Kette: `<AC>\Temp` wird weiter geleert; in `arbeit_basis` bleibt nur der
  Ordner der offenen Kette. Andere `kette_*`-Ordner (Reste nach Absturz) werden wie `lauf_*` geloescht
  (ohne Reparse Points zu folgen).
* `datei_schreiben`: jede Zwischenebene wird mit `FILE_FLAG_OPEN_REPARSE_POINT` geoeffnet und muss ein
  Ordner ohne Reparse Point sein; die Datei mit `CREATE_NEW` bzw. `OPEN_EXISTING` + Anhaengen; danach
  `GetFinalPathNameByHandleW` muss im Kettenordner liegen.
* `datei_lesen`: Oeffnen mit `FILE_FLAG_OPEN_REPARSE_POINT`, nur Lesen teilen; abgelehnt werden
  Reparse Points, `nNumberOfLinks != 1`, Nicht-Dateien, Groesse ueber 64 MiB und ein kanonischer Pfad
  ausserhalb des Kettenordners.
* `kette_schliessen`: Handle schliessen, dann `sb_baum_leeren` (folgt keinen Reparse Points).
* Zwischen zwei Schritten laeuft kein Containerprozess (Job mit `KILL_ON_JOB_CLOSE`, Slot frei).
* **DLL-Suchpfad (P-1, Abschlusspruefung AP 3):** `cc1`/`cc1plus` liegen nicht in `bin\` und finden
  ihre DLLs ueber `PATH`; Windows durchsucht das aktuelle Verzeichnis (Kettenordner) davor. Deshalb:
  Eingaben nur mit Endungen von Quellen und Headern (Broker `psb_eingabename_gueltig`, Harness
  `eingabename_gueltig`), und vor jedem Schritt `psb_win_kette_pruefen`: nur Ordner und Dateien mit
  diesen Endungen sowie `.s`/`.o`, kein Reparse Point, sonst `E_SETUP`. Beleg vor der Behebung: CI-Lauf
  48099625761, `cc1` endete mit `0xC000012F` bei einer Eingabe `zlib1.dll`.

## 5. Controller im Harness (`proxy-sandbox::gcc`)

### 5.1 Auftrag und Vorpruefung (vor jedem Zustandswechsel)

`GccAuftrag { sprache: C | Cxx, dateien: [(name, bytes)], quellen: [name], optionen: [..],
link_optionen: [..], ziel: Objekte | Programm(name), grenzen, max_dauer_schritt, max_dauer_kette,
gcc_version }`.
`Programm(name)` muss auf `.exe` enden; `gcc_version` (z. B. `15.2.0`) wird gegen die Sonde geprueft.
`max_dauer_kette: Option<Duration>` ist die Gesamtfrist der Kette (P-5, siehe 5.2 Punkt 6).

* Dateien: nur Quellen und Header (`.c .h .cc .cpp .cxx .hh .hpp .hxx .inc`, P-1).
* Quellen: `.c` (C) bzw. `.cpp`/`.cc`/`.cxx` (C++); Stammnamen eindeutig (Ausgaben `stamm.s`,
  `stamm.o` im Kettenordner); Namen nach 4.2.
* Optionen (Allowlist; alles andere wird abgelehnt): `-O0..3`, `-Os`, `-Og`, `-Oz`, `-g`, `-g0..3`,
  `-Wall`, `-Wextra`, `-Werror`, `-Wpedantic`, `-W<name>`/`-Wno-<name>` (`[a-z0-9-]`, nicht `-Wl,`
  `-Wa,` `-Wp,`), `-pedantic`, `-pedantic-errors`, `-std=<[a-z0-9+]>`, `-D<NAME>[=<wert>]`,
  `-U<NAME>`, `-I<rel. Name>`, eine feste Liste `-f...` (`-fno-exceptions`, `-fno-rtti`,
  `-fwrapv`, `-fno-strict-aliasing`, `-fno-omit-frame-pointer`, `-ffunction-sections`,
  `-fdata-sections`), fuer das Linken `-l<name>`, `-static`, `-s`.
* Ausdruecklich abgelehnt (Beispiele): `-fplugin*`, `-wrapper`, `-specs=`, `-B`, `@datei`, `-flto*`,
  `-pipe`, `-save-temps`, `-x`, `-o`, `-c`, `-S`, `-E`, `-Wl,`, `-Wa,`, `-Xlinker`, `-Xassembler`,
  `--param`, `-imacros`, `-include`, absolute Pfade.
* Broker muss `gcc` bzw. `gxx` (fuer `g++`), `cc1` bzw. `cc1plus`, `as` und `ld` in der Allowlist
  haben (aus `hello`).

### 5.2 Ablauf

1. Aufgabe muss `READY` sein, mit Freigabe; Anker = Position des Brokers (wie bisher). Wurde diese
   Freigabe schon fuer eine Kette verwendet: abgelehnt (keine Wiederholung).
2. Eine Transaktion: `sandbox.kette_begonnen` (kette_id, approval_id, Sprache, Optionen, Ziel,
   SHA-256 je Datei) + Uebergang `RUNNING`.
3. `kette_oeffnen`, `datei_schreiben` aller Dateien (Ereignis `sandbox.kette_bereitgestellt`).
4. Phasen; jede Phase beginnt mit einer Sonde `gcc -### <Phase>` als Broker-Auftrag:
   * `-S <quellen> <optionen>` -> je Quelle ein `cc1`/`cc1plus`-Schritt mit `-o <stamm>.s`
   * `-c <stamm>.s ...` -> je Quelle ein `as`-Schritt mit `-o <stamm>.o`
   * nur `Programm`: `<stamm>.o ... -o <prog> <link-optionen>` -> `collect2` wird zu `ld`, `-plugin`,
     `-plugin-opt*` entfallen
5. Pruefung der Sondenausgabe (fail closed): Ausgabe der **Sonde** nicht gekuerzt (P-3); Zeile `gcc version 15.2.0`
   vorhanden; nur Zeilen, die mit ` "` beginnen, sind Schritte (Zerlegung wie `gcc_zeile_zerlegen`);
   Programm je Phase genau wie erwartet (`cc1`/`cc1plus`, `as`, `collect2`/`ld`; `lto*`, `cpp` u. a.
   abgelehnt); Anzahl Schritte = Anzahl Quellen (Link: 1); `-o` genau die erwartete Datei; kein
   `-fplugin`, `-plugin`, `-wrapper`, `@`; kein Argument mit `\Temp\`/`/Temp/` (Zwischendateien
   ausserhalb des Kettenordners); hoechstens 128 Argumente.
6. Jeder Schritt (Sonde wie Werkzeug): `sandbox.angefordert` (mit `kette_id`, `schritt`, `rolle`) ->
   `start` mit `kette_id` -> `gestartet` + Anker -> `wait` -> `output` -> `release` -> `beendet` +
   Anker. Exit-Code != 0 oder `ende` != `normal`: Kette scheitert.
   * **Gesamtfrist (P-5):** Ist `max_dauer_kette` gesetzt, wird vor jedem Schritt (nach der
     Abbruchpruefung P-2) die Restzeit berechnet. Ist sie aufgebraucht, startet kein Schritt mehr; die
     Kette scheitert mit „Gesamtfrist der Kette vor Schritt <n> (<rolle>) abgelaufen“. Sonst bekommt der
     Schritt hoechstens `min(max_dauer_schritt, Restzeit)` als Wandzeit.
   * **Gekuerzte Ausgabe (P-3):** Nur bei der Sonde ist eine gekuerzte Ausgabe (> 64 KiB) ein Fehler
     (fail closed, die Schritte werden aus ihr abgeleitet). Bei `cc1`/`cc1plus`/`as`/`ld` wird die
     Kuerzung als Ereignis `sandbox.kette_ausgabe` mit `{kette_id, schritt, gekuerzt: true,
     ausgabe_auszug}` festgehalten, und die Kette laeuft weiter (z. B. viele Warnungen).
7. Ergebnis: `datei_lesen` je Ziel (`.o` bzw. Programm), SHA-256 geprueft; `kette_schliessen`;
   eine Transaktion `sandbox.kette_beendet` (Erfolg, Dateien mit SHA-256) + `VALIDATING`.

### 5.3 Fehlerbehandlung (nie automatische Wiederholung)

| Lage | Ereignis | Aufgabe danach |
|---|---|---|
| Vorpruefung scheitert | keins | unveraendert (`READY`) |
| Gesamtfrist `max_dauer_kette` vor einem Schritt abgelaufen (P-5) | `kette_beendet{erfolg:false, grund}`, kein weiterer Start | `FAILED` |
| Unzulaessige Datei im Kettenordner vor einem Schritt (P-1/P-8) | `start` scheitert mit `E_SETUP`; Journal `start`, `ende startfehler`, `release` | `FAILED` |
| Schritt endet mit Exit != 0, Grenze, `platte`, `cpuzeit` | `beendet`, `kette_beendet{erfolg:false}` | `FAILED` |
| Sonde liefert unerwartete Schritte/Argumente | `kette_beendet{erfolg:false, grund}` | `FAILED` |
| `kette_oeffnen`/`datei_*` lehnt ab (`E_PATH`, `E_LIMIT`, `E_SETUP`, `E_STATE`) | `kette_beendet` | `FAILED` |
| `BUSY`, `E_RECOVERY`, `E_MODUS`, `E_INTEGRITAET` bei einem Schritt | `abgelehnt` + Anker, `kette_beendet` | `BLOCKED` |
| Abbruch durch den Nutzer | `abbruch_angefordert`, `beendet`, `kette_beendet` | `CANCELLED` |
| Broker verloren, Frist, Protokollfehler, Hash falsch | `broker_verloren` | `RECOVERY_REQUIRED` |
| Harness stirbt mitten in der Kette | beim naechsten `verbinden`: `kette_abgebrochen` | `RECOVERY_REQUIRED` |
| Journalzeile passt nicht | `integritaet` | `RECOVERY_REQUIRED` |

Nach jedem Fehler versucht der Controller `kette_schliessen` (best effort, ohne Einfluss auf den
Endzustand). Jeder neue Versuch braucht `READY` und damit eine neue menschliche Freigabe.

## 6. Tests

| Ebene | Test | Ort |
|---|---|---|
| C, Linux/Windows | P-10 Kette: Zustaende, Namen, Anhaengen, BUSY, verwaist, argv 128 | `broker/tests/test_psb.c` |
| C, Windows | W-08 Kette: sicheres Schreiben/Lesen, Junction, harter Link, Symlink, Umbenennen gesperrt, Aufraeumen mit `behalten` | `broker/tests/test_psb_win.c` |
| Rust, Modell | 16 Tests: Zerlegung, Optionen, Auftragspruefung, Sonden-Pruefung, C-Programm (8 Auftraege), C++-Objekte, Uebersetzungsfehler, verbotene Option, manipulierte Sonde, Broker verloren, Abbruch, abgelehnter Start, Absturz des Harness zwischen zwei Schritten, DLL als Eingabe (P-1), `gekuerzte_ausgabe_nur_bei_der_sonde_fatal` (P-3), `gesamtfrist_beendet_die_kette` (P-5) | `crates/proxy-sandbox/src/gcc.rs` |
| E2E, CI | G-00 Genesis/Allowlist, G-01 C (3 Dateien, `-lm`, 10 Auftraege, Ausgabe = Referenzbau ausserhalb), G-02 C++17 statisch (8 Auftraege, Ausgabe = Referenz), G-03 nur Objekte, G-04 Uebersetzungsfehler (keine weiteren Starts, kein Neuversuch), G-05 verbotene Optionen (nichts startet), G-06 Gegenprobe: Treiber `gcc -c` im Container scheitert, `prozesse_gesamt` 1, G-07 DLL/EXE als Eingabe abgelehnt (P-1), **G-08** Ordnerpruefung am echten Broker (P-8): der Test legt `zlib1.dll` direkt in `kette_<id>` (nur mit `PSB_GCC_ARBEIT`, Wegwerfprofil); der naechste `cc1`-Start scheitert mit `E_SETUP` „Kettenordner: unzulaessige Datei im Kettenordner: zlib1.dll“, das Journal hat fuer den Auftrag genau `start`, `ende startfehler`, `release` (Regel „zuerst das Journal“) | `crates/proxy-sandbox/tests/e2e_gcc.rs`, CI-Job `gcc-einzelschritte` |
| Abnahme, CI und Zielrechner | `abnahme.rs` (B-3): T1 Bau in Einzelschritten ueber `gcc_kette_ausfuehren`, T2 das gebaute Programm ueber die Allowlist im AppContainer (`im_sandbox_ausfuehren`), ohne Journal-Manipulation; siehe `docs/ABNAHME_T0_T11.md` | `crates/proxy-sandbox/tests/abnahme.rs`, CI-Schritt „Abnahmelauf B-3“ |

CI-Ergebnisse zu f0001d5 (Lauf 48160497024): G-00 bis G-08 PASS mit GCC 15.2.0-8 / binutils 2.45.1-1
(gepinnt, Versionen nach der Installation geprueft); Abnahme T1 PASS (6 Einzelschritte, `t2.exe`
138.860 Bytes), T2 PASS (`T2 lauf ok appcontainer=1 summe=42`). Verlauf: G-08 war im ersten Lauf
(48155458365) FAIL, weil die Testerwartung „keine Journalzeile `start`“ falsch war; behoben in 2c48b62.
Der Abnahmelauf war in 48159315067 FAIL, weil das Aufraeumen von `<AC>\Temp` durch den vorherigen
Broker seinen Arbeitsordner geloescht hatte; behoben in f0001d5.

Bestehende Tests (E2E-00..14, SB1-7, P-01..09, Rust-Modelltests) muessen unveraendert bestehen.

## 7. Grenzen und offene Punkte

* Code in Plugins/DLLs der Toolchain laeuft im jeweiligen Schritt mit (ADR-012); die Toolchain gilt als
  vertrauenswuerdig, sie liegt ausserhalb des Container-Schreibbereichs (PE-6).
* LTO und `-pipe` bleiben unmoeglich.
* In G-01/G-02 fuehrt die CI das gebaute Programm ausserhalb der Sandbox aus (Vergleich mit dem
  Referenzbau). Im Container laeuft ein gebautes Programm nur, wenn es in einen fuer den Container nicht
  beschreibbaren Ordner kopiert und ausdruecklich in die Allowlist der Konfiguration eingetragen wird
  (Abnahme T2); der Controller selbst traegt nichts ein.
* Toolchain der CI: seit 3c1474f gepinnt auf die Pakete des Zielrechners (gcc 15.2.0-8, binutils
  2.45.1-1, crt/headers/winpthreads 13.0.0.r391); vorher lief die CI mit dem jeweils neuesten Paket
  (15.2.0-14 / binutils 2.47-5).
* Restricted Token zusaetzlich: weiter Kandidat (ADR-012), nicht Teil dieser Arbeit.
