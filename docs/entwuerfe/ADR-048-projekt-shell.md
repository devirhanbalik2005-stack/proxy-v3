# ENTWURF ADR-048: Projekt-Shell mit Kindprozessen im Container

> **Nicht in Kraft.** Dieser Text gilt erst, wenn der Nutzer ihn freigibt. Bis dahin gelten ADR-012 und ADR-018
> unverändert, und kein Code beruft sich auf ADR-048. Mit der Freigabe kommt er nach `docs/DECISIONS.md`; ADR-012 und
> ADR-018 behalten ihren Text und bekommen je einen Verweis. Die Freigabe des Textes ist keine Freigabe der Umsetzung.

- **Status:** Entwurf vom 31.12.2026. Beauftragt mit der Karte „ADR-Entwurf schreiben“ (31.12.2026, 02:19 UTC).
- **Ändert bei Freigabe:** ADR-012 (Kindprozesse gesperrt) nur für das neue Profil `shell`; ADR-018 (jedes Werkzeug `shell`
  gesperrt) nur für das Werkzeug von Proxy; ADR-016 (eine Garantietabelle) um eine Tabelle je Profil.
- **Kontext:** cmake, make, ctest und cargo starten Kindprozesse und laufen deshalb heute nicht im Container. Proxy bildet
  einen Teil davon nach (ADR-015, ADR-046, ADR-047), kann aber keine Bauskripte, keine eigenen Makros und keine Tests in Rust
  ausführen. In der Messung K1 rief Goose mit eigener Shell in 2.428 Aufrufen 402-mal cargo oder rustc und 389-mal cmake, ctest
  oder make auf. In den Aufgabengruppen A, B, C und E kamen alle 30 bestandenen Läufe mit eigenem Bauen oder Testen zustande. Das
  ist ein Zusammenhang, kein Beweis, dass eine Shell die Erfolgsquote des Proxy hebt.

## Entscheidung

1. **Zwei Profile im Broker.** `nachweis` verhält sich wie heute: Kindprozesse gesperrt, Allowlist, GCC und rustc in
   Einzelschritten. `shell` erlaubt Kindprozesse. Beide laufen im AppContainer ohne Fähigkeiten und im Job Object, ohne Netz.
   Das Profil steht als Pflichtfeld in jedem Startauftrag (psb/3, psb/2 wird abgelehnt). Ein unbekanntes Profil wird
   abgelehnt, es gibt keine Vorgabe und keinen Wechsel im Lauf.
2. **Shell nur mit eigener Konfiguration.** Das Profil hat eigene Grenzen für Zeit, CPU, Speicher, Prozesse, Platte und
   Ausgabe. Es startet genau ein Programm, `cmd.exe` aus dem Systemordner, mit einer Skriptdatei von Proxy. Fehlt der
   Abschnitt in der Konfiguration, gibt es keine Shell. Die Verbotsliste gilt für `nachweis` unverändert.
   `kinder_erlaubt_nur_test` bleibt ein Testfeld und wird nicht umgewidmet.
3. **Eine Freigabe je Auftrag.** Der Mensch gibt die Shell einmal frei. Die Freigabe ist gebunden an Auftrag, Projektordner,
   alle Grenzen und die Toolchain. Ändert sich eines davon, verfällt sie. Einzelne Kommandos fragen nicht nach. Jeder
   Aufruf steht mit Kommando, Exitcode, Dauer und Hash der Ausgabe im Event Store.
4. **Nur in einer Arbeitskopie.** Shell und Dateiwerkzeuge arbeiten in derselben Kopie, nie im Projekt. Sie liegt außerhalb
   des Event Store in einem eigenen Ordner und bleibt für die Dauer des Auftrags bestehen. `arbeit_basis` eignet sich dafür
   nicht, weil der Broker diesen Ordner vor jedem Start leert. Bauausgaben liegen getrennt von den Quellen. `.git` wird wie
   bisher nicht kopiert. Ins Projekt gelangen Dateien nur über die vorhandene Übernahme (ADR-025, ADR-037, ADR-038).
5. **Alles, was die Shell hinterlässt, ist fremd.** Ein Skript kann in der Kopie Links, Abzweigungen und Dateien anlegen.
   Dateiwerkzeuge und Übernahme prüfen deshalb jeden Pfad unmittelbar vor dem Zugriff, und zwar erst, wenn alle Prozesse des
   Laufs beendet sind.
6. **Ein Werkzeug `shell` von Proxy.** Es hat die Felder `command` und `timeout_secs`. Die Shell von Goose bleibt immer
   gesperrt, ebenso `execute_javascript` und die übrigen Sperren aus ADR-018.
7. **Was als Nachweis zählt.** Kommandos des Modells zählen nie. Prüfpläne für C und C++ behalten ihren Nachweis über
   `nachweis`. Für cmake und cargo gibt es ein festes Prüfkommando, das der Mensch mit dem Auftrag freigibt und Proxy in einer
   frischen Kopie im Profil `shell` startet. Ein solcher Auftrag endet höchstens mit `COMPLETED_WITH_WARNINGS`, und der Bericht
   nennt den schwächeren Nachweis und jede geänderte Test- oder Baudatei.
8. **`NUL` nur für diesen Container.** Ein getrenntes Einrichtungsprogramm, das der Nutzer selbst mit Administratorrechten
   startet, gibt das Gerät `NUL` für genau die SID des Containers frei. Der Broker ändert keine Rechte. Er prüft beim Start,
   ob `NUL` im Container aufgeht. Sonst bleibt die Shell aus, und Proxy nennt den Grund.
9. **Kein Git im Container.** Proxy zeigt Änderungen gegen den Ausgangsstand selbst. Git läuft auch nicht außerhalb, weil
   Einstellungen im Projekt dort ungeschützt Programme starten könnten.

## Was sich an den Garantien ändert

| Garantie | `nachweis` | `shell` |
|---|---|---|
| G-01, G-03 bis G-05 Netz | verlangt | verlangt |
| G-06, G-07 Schreiben außerhalb, Links | verlangt | verlangt |
| G-10 bis G-12, G-14, G-15, G-17, G-18 Grenzen | verlangt | verlangt |
| G-23 Abbruch bei Verbindungsverlust | verlangt | verlangt |
| G-16 Kindprozesse gesperrt | verlangt | **entfällt** |
| G-21 Programm-Allowlist | verlangt | **entfällt**, außer für das Startprogramm |
| G-22 Prüfung des Kettenordners | verlangt bei Ketten | **entfällt** |

G-02, G-09, G-13, G-20 und G-24 bis G-26 bleiben `NOT_SUPPORTED`. G-24 wiegt im Profil `shell` schwerer: Dort laufen selbst
gebaute Programme mit Absicht. `ENFORCED` für `shell` verlangt eigene Belege; die Belege von `nachweis` gelten dafür nicht.

## Belege

CI, windows-2025, Kern des Brokers unverändert mit dem Testfeld für Kindprozesse: Läufe 52841338586 (`37badf1`) und
52862869275 (`5163509`), Testcode in `shellprobe/`.

- **Läuft** mit `NUL` nur für die eigene SID: cmake mit MinGW Makefiles, gcc und ctest; cargo (gnu und msvc) mit Bauskript, eigenem
  Makro und Tests; die Bibliothekstests und Angriffsfälle von `proxy-policy` mit SQLite. Ein zweiter Container bekommt `NUL` nicht.
- **Angriffe** nach der Freigabe von `NUL`: alle Pflichtfälle scheitern im Container. Dazu gehören Netz, Lesen und Schreiben
  außerhalb, Toolchain, fremder Prozess, Pipe des Brokers, Lösen aus dem Job, WMI, Aufgabenplanung, Autostart und Rechte von `NUL`.
- **Grenzen:** Zeit, Prozesse, Speicher und Platte gelten auch für Kinder.
- **Läuft nicht:** Git, clippy, ninja, cmake mit MSVC, Windows PowerShell 5.1.

**Nicht belegt:** Verhalten auf dem Zielrechner; ob die Freigabe von `NUL` einen Neustart übersteht; IPv6 ins Internet (der
CI-Rechner hat keines); Links und Abzweigungen, die ein Skript in der Kopie anlegt; Nutzen mit einem Modell.

## Folgen

- **Schwächer:** Im Container laufen beliebige Programme, auch vom Modell geschriebene, und sie dürfen weitere starten. Ein
  Fehler in Windows selbst wäre leichter erreichbar. Die Grenze ist dann allein der Container mit dem Job Object.
- **Gefälschter Erfolg** bleibt möglich, wenn das Modell Tests ändert. Der Bericht macht es sichtbar und verhindert es nicht.
- **Prozessgrenze:** Sie wirkte in allen vier Messläufen, aber in zweien fehlte die Meldung des Kerns. Kein Teil von Proxy darf aus
  der fehlenden Meldung schließen, dass die Grenze nicht erreicht wurde.
- **Eigene Nachbauten:** An der Rust-Einzelschrittkette (ADR-046, ADR-047) entsteht nichts Neues. Ob sie entfällt, wird erst
  nach der Vergleichsmessung entschieden.

## Verworfen

- **Kindersperre lockern statt eines zweiten Profils:** Der heutige Nachweis würde schwächer.
- **Allowlist für Kindprozesse:** Bauskripte und eigene Programme haben keine festen Namen, und die Torwache aus ADR-012 erkannte
  Fluchten nicht zuverlässig.
- **Rückfrage je Kommando:** Bei Dutzenden Aufrufen je Auftrag würde ohne Prüfung zugestimmt.
- **`NUL` für alle AppContainer freigeben:** breiter als nötig, die enge Freigabe reicht.
- **Eingeschränktes Token wie bei Codex:** nicht gemessen. Es bleibt der Ausweichweg, falls der Container auf dem Zielrechner
  nicht trägt.

## Bedingungen für die Umsetzung

Jeder Schritt braucht eine eigene Freigabe.

1. **Broker:** Alle heutigen Tests bestehen unverändert. Die Angriffe aus `shellprobe/` laufen als Tests gegen den echten Broker.
   Neue Brokerversion und Garantietabelle je Profil.
2. **Anbindung:** neue Angriffstests für Punkt 5, dazu je ein vollständiger Auftrag mit cmake und mit cargo in der CI.
3. **Zielrechner:** Einrichtung von `NUL` und dieselben Angriffe auf dem Rechner des Nutzers.
4. **Rücknahme:** Gelingt ein Angriff oder laufen cmake und cargo auf dem Zielrechner nicht, bleibt das Profil `shell` aus.
   `nachweis` funktioniert ohne es weiter.
