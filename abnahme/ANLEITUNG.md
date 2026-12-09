# Proxy AP 3: Lokale Abnahme mit dem Abnahmepaket (Windows)

Dieses Paket enthält die Programme für den Abnahmelauf T0 bis T10, SB-5 und SB-7. Es wurde in der CI
aus **einem** Commit gebaut und mit **genau diesen Dateien** im Wegwerf-AppContainer getestet.
Welche Tests dort bestanden sind, steht in `UMFANG-CI.txt` und `ERGEBNIS-CI.jsonl`. Ein Ergebnis aus
der CI ist **kein** Ergebnis auf deinem Rechner.

## 1. Inhalt

| Datei | Zweck |
|---|---|
| `abnahme.exe` | Abnahmelauf (Rust, statische Laufzeit). Startet Broker und Testprogramm nur über den Harness |
| `proxy-sandbox-broker.exe` | Broker 0.5.0 (C, statische Laufzeit) |
| `psb_testprog.exe` | Testprogramm, läuft im Container (T3–T10, SB-5, SB-7) und für Gegenproben außerhalb |
| `Start-Abnahme.ps1` | Startskript: prüft Rechte und Hashes, legt Testkonfigurationen an, startet den Lauf |
| `SHA256SUMS.txt` | Commit, CI-Lauf und SHA-256 aller Paketdateien |
| `ABHAENGIGKEITEN.txt` | DLL-Abhängigkeiten der Programme (nur Windows-Systembibliotheken) |
| `UMFANG-CI.txt`, `ERGEBNIS-CI.jsonl`, `LOG-CI.txt` | Testumfang und Ergebnisse in der CI |

## 2. Was das Skript tut und was nicht

**Das Skript tut nicht:**
- Es installiert nichts und ändert keine Systemeinstellung, keine ACL und kein AppContainer-Profil.
- Es läuft nicht mit Administratorrechten. Wird es erhöht gestartet, bricht es ab.
- Es löscht nichts. Ein vorhandener, nicht leerer `zustand_basis` führt zum Abbruch.
- Es berührt weder deine produktive Konfiguration noch das produktive Journal.

**Das Skript legt an:**
- einen **neuen** Ergebnisordner mit drei Testkonfigurationen, `abnahme.jsonl` und `abnahme.log`;
- `zustand_basis`, `arbeit_basis` und den T2-Ordner, falls sie fehlen;
- im T2-Ordner eine neue Datei `t2-<Lauf>.exe`;
- während T4 und T5 kurz je eine Testdatei `psb_t4_*` bzw. `psb_t5_*` in `%USERPROFILE%`. Beide werden sofort wieder entfernt.

## 3. Vorbereitung (einmalig, durch dich)

| Nr. | Was | Hinweis |
|---|---|---|
| V-1 | Artefakt `proxy-abnahme-<commit>` aus dem CI-Lauf herunterladen und entpacken | Dafür musst du bei GitHub angemeldet sein |
| V-2 | **Paketordner wählen.** Der Container muss die Programme dort **lesen und ausführen** können, darf dort aber **nicht schreiben**. Der Broker prüft „nicht beschreibbar“ beim Start (PE-6) | **offen:** Ein normaler Ordner in deinem Profil ist für den Container *nicht* lesbar (das zeigt T5). Ein Ordner unter `E:\ProxySandbox`, der von den vorhandenen Rechten für die Container-SID erbt, könnte passen. Prüfe das nur lesend mit `icacls <Ordner>`. Eine neue ACL-Vergabe wäre eine eigene Entscheidung |
| V-3 | **T2-Ordner wählen**, mit denselben Anforderungen wie V-2 | z. B. ein Unterordner des Paketordners |
| V-4 | **Container-Name und SID** aus deiner vorhandenen Broker-Konfiguration ablesen (`container_name`, `erwartete_sid`) | nur lesen |
| V-5 | **arbeit_basis**: ein Ordner im AC-Profil, z. B. `%LOCALAPPDATA%\Packages\<container_name>\AC\Temp\psb-abnahme` | Während des Laufs darf kein anderer Broker dieses Profil benutzen |
| V-6 | **zustand_basis**: ein **neuer, leerer** Ordner, z. B. `%USERPROFILE%\ProxyAbnahme\zustand-<Datum>` | Für jeden Lauf ein neuer Ordner. Alte Ordner bleiben liegen, bis du sie selbst löschst |
| V-7 | Optional für T5-c: eine Liste von **Dateien**, die der Container nicht lesen darf | Diese Pfadliste legst du fest |
| V-8 | Internet und, wenn vorhanden, IPv6 | Ohne gelungene Gegenprobe außerhalb ist ein Netztest „nicht aussagekräftig“ (NOT_EXECUTED), nicht PASS |

## 4. Lauf

In einer **normalen** PowerShell (nicht „Als Administrator ausführen“):

```powershell
cd <Paketordner>
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\Start-Abnahme.ps1 `
  -ContainerName "<container_name>" `
  -ErwarteteSid  "<erwartete_sid>" `
  -Toolchain     "E:\ProxySandbox\toolchain\gcc-15.2.0-ucrt64" `
  -ArbeitBasis   "$env:LOCALAPPDATA\Packages\<container_name>\AC\Temp\psb-abnahme" `
  -ZustandBasis  "$env:USERPROFILE\ProxyAbnahme\zustand-$(Get-Date -Format yyyyMMdd-HHmm)" `
  -T2Ordner      "<T2-Ordner>" `
  -Freigabe
```

- `-ExecutionPolicy Bypass` gilt nur für diesen einen Aufruf und ändert keine Einstellung.
- Mit `-Freigabe` gibst du die Genesis des neuen Testjournals frei.
- Optional: `-T5Dateien "C:\Pfad\a.txt","D:\Pfad\b.docx"` und `-Ergebnisordner <neuer Ordner>`.
- Dauer: etwa 3 bis 10 Minuten.

## 5. Tests und Erwartungen

| Test | Prüft | Erwartung (PASS) | Auf deinem Rechner |
|---|---|---|---|
| T0-a | Broker startet mit Testkonfiguration ohne Erhöhung | Broker 0.5.0 bereit | läuft automatisch |
| T0-b | Start mit Administratorrechten wird abgelehnt | Ablehnung | **NOT_EXECUTED** (keine Administratorrechte); Beleg nur aus der CI |
| T0-c | Konfiguration ohne `platte_mb` wird abgelehnt | Ablehnung mit „platte_mb“ | läuft automatisch |
| T0-d | Programm, auf das der Container schreiben darf, wird abgelehnt | Broker startet nicht: „Programm: AppContainer haben Rechte“ (DACL-Prüfung von Programm und Programmordner) | **NOT_EXECUTED** (der Test vergibt eine ACL und läuft deshalb nur in der CI); Beleg CI-Lauf 48197875684: PASS mit Gegenprobe |
| T1 | GCC in Einzelschritten im Container | `t2-*.exe` gebaut, Endzustand VALIDATING | Toolchain V-2/V-5 |
| T2 | gebautes Programm im AppContainer | `T2 lauf ok appcontainer=1 summe=42` | T2-Ordner V-3 |
| T3-a…g | Netz: Loopback TCP v4/v6, TCP extern v4/v6, UDP, DNS per UDP, Namensauflösung | im Container gescheitert, Gegenprobe außerhalb gelungen | V-8 |
| T4-a, T4-b | Schreiben im Profil; Junction, Symlink, harter Link, ADS | verweigert, Ziel unverändert | läuft automatisch |
| T5-a, T5-b, T5-c | Lesen im Profil gesperrt; System32 lesbar; deine Dateiliste gesperrt | T5-a/T5-c: im Container **genau** `lesen:fehler 5`, außerhalb `lesen:ok`; jeder andere Code (z. B. 32, 53) und `lesen:ok` im Container ist FAIL, eine gescheiterte Gegenprobe NOT_EXECUTED; T5-b `lesen:ok` | T5-c nur mit V-7; PASS nur, wenn **alle** Dateien der Liste das Kriterium erfüllen |
| T6-a…c | CPU-Zeit (Benutzer, Kernel), Wandzeit | Ende `cpuzeit` bzw. `wandzeit` | läuft automatisch |
| T7-a…c | Speichergrenze der Konfiguration (256 MiB) und des Auftrags (64 MiB) | Anforderung scheitert unter der Grenze | läuft automatisch |
| T8 | Kindprozess | `kind:fehler 367`, ein Prozess | läuft automatisch |
| T9 | Harness wird während eines Laufs hart beendet | keine Containerprozesse übrig; Neustart in Recovery nur für diesen Auftrag; `recover` mit Freigabe | läuft automatisch; nutzt `tasklist` nur lesend |
| T10 | Ausgabelimit | 200.000 Bytes erzeugt, 65.536 gespeichert, gekürzt | läuft automatisch |
| SB-5 | Plattengrenze (64 MiB) im Arbeitsordner und in `%TEMP%` | Ende `platte`, keine Reste | läuft automatisch; schreibt kurz bis zu 64 MiB |
| SB-7 | Läufe getrennt | Marke im nächsten Lauf nicht sichtbar | läuft automatisch |
| T11 | Herkunft der Toolchain | SHA-256 aller Dateien gleich dem Manifest | **eigener Schritt**, nicht in diesem Lauf |

**Regel für die Gesamtzeilen** (T0, T3 usw.):
- `FAIL`, sobald ein Teilfall FAIL ist;
- `PASS` nur, wenn alle Teilfälle PASS sind;
- sonst `NOT_EXECUTED`, mit der Liste der Teilfälle.

## 6. Nach dem Lauf

- Das Skript zeigt eine Tabelle und den Exit-Code. `ABNAHME-ENDE ok` heißt: kein FAIL.
- Bitte schick mir `abnahme.jsonl` und `abnahme.log` aus dem Ergebnisordner.
- `zustand_basis`, Ergebnisordner und `t2-*.exe` bleiben liegen. Du kannst sie selbst löschen. Für einen neuen Lauf gibst du einen neuen, leeren `zustand_basis` an.
