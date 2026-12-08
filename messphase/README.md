# CI-Messphase S-1 und S-3

Freigegeben am 08.12.2026 als reine Mess- und Testphase **nur in der CI**. Nichts hier ist
Produktionscode; Broker, `proxy-sandbox`, Protokoll und Konfiguration bleiben unverändert.
Der Workflow `.github/workflows/messphase.yml` läuft getrennt vom normalen CI.

| Datei | Zweck |
|---|---|
| `src/mess.c` | Messprogramm: startet Prozesse im Job, optional AppContainer, Child-Process-Policy, ACG, Debug-Torwache, Job-Überwachung; schreibt JSON-Berichte. Läuft nur mit `MESS_CI=1`. |
| `src/kind.c` | Hilfsprogramm im AppContainer (Marker, Zeitstempel, Kindstarts, W^X-Versuche, RWX-Probe). |
| `src/mdll.c` | Test-DLL für den W^X-Ladeversuch. |
| `messung.py` | Führt M1 bis M8 aus und wertet aus. |
| `projekte/` | C-, C++- und SQLite-Projekt für die Toolchain-Messung (SQLite-Quelle aus `libsqlite3-sys`, gepinnt durch `Cargo.lock`). |
| `s3/crashmodell.py` | Prüfmodell der Schreib- und Absturzreihenfolge für den Journal-Anker (S3-1). Modell, kein Test des Brokers. |

GCC 15.2.0 kommt aus dem MSYS2-Paketarchiv (`pacman -U`, Signaturprüfung durch pacman) und wird für
den AppContainer nach `C:\Program Files\proxy-mess-ucrt64` kopiert. Es wird keine ACL des Runners
geändert; die Messordner mit eigener DACL entstehen neu im Wegwerfprofil bzw. in `RUNNER_TEMP`.
