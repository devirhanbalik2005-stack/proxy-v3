# Policy Engine

`crates/proxy-policy` entscheidet für jede vorgeschlagene Aktion `allow`,
`require_approval` oder `deny`. Sie führt nichts selbst aus.

## Auswertung

1. **Aktion prüfen und normalisieren.** Ungültige oder mehrdeutige Angaben
   (Pfad, Werkzeugname, Netzwerkziel, Task-Zustand, unpassende Felder für die
   Kategorie) ergeben sofort `deny` mit Begründung.
2. **Feste Invarianten** (keine Regel kann sie aufheben):
   - Ein Agent (`Principal::Agent`) erhält nie eine `admin`-Aktion.
   - Ein Pfad, in dem irgendeine Komponente ein Symlink, eine Junction oder ein
     anderer Reparse Point ist, wird abgelehnt.
   - Eine Datei mit mehr als einem Hardlink wird abgelehnt.
   - Schlägt die Dateisystemprüfung fehl, wird abgelehnt.
3. **Regeln abgleichen.** Alle passenden Regeln werden gesammelt; es gilt
   `deny` > `require_approval` > `allow`. Passt keine Regel: `deny`.

Mit `Engine::evaluate_and_record` wird jede Entscheidung als Ereignis
`policy.decision` (Aktion und Entscheidung) in den Event Store geschrieben.

## Regelformat (TOML, Version 1)

```toml
version = 1

[[rule]]
id = "proj-write"                 # eindeutig, [A-Za-z0-9-_.]
effect = "allow"                  # allow | require_approval | deny
categories = ["write"]            # read write execute network mcp process admin
description = "optional"
paths = ['E:\work\proj']          # nur read/write; Präfix je Komponente
task_states = ["RUNNING"]         # Zustände aus TASK_STATES.md
principals = ["agent", "user"]    # user, system, agent, user:<name>, agent:<name>
projects = ["proj"]               # exakter Vergleich
tools = ["cargo"]                 # execute/mcp/process; bei MCP "server/werkzeug"
hosts = ["localhost:11434"]       # nur network; host:port bzw. [v6]:port
```

- Unbekannte Felder, eine andere `version`, leere Listen, doppelte IDs und
  ungültige Werte führen dazu, dass die ganze Datei abgelehnt wird.
- Alle angegebenen Bedingungen müssen zutreffen (UND); innerhalb einer Liste
  genügt ein Treffer (ODER). Eine fehlende Bedingung schränkt nicht ein. Fordert
  eine Regel eine Bedingung (z. B. `task_states`), passt sie nicht auf eine
  Aktion ohne diese Angabe.

## Pfade

Die Pfadsyntax (Windows oder Posix) wird beim Laden festgelegt; Standard ist
die des Betriebssystems. Abgelehnt werden unter Windows: leere und relative
Pfade, `\\?\`, `\\.\`, `\??\`, UNC, laufwerksrelative Pfade (`E:datei`),
Wurzel ohne Laufwerk (`\datei`), jedes `..`, `:` in Komponenten (Alternate Data
Streams), reservierte Gerätenamen (auch mit Endung, z. B. `nul.txt`), Punkt
oder Leerzeichen am Komponentenende, 8.3-Kurznamen (`PROGRA~1`), Steuerzeichen
und `<>"|?*`. Unter Posix: relative Pfade, jedes `..`, Steuerzeichen.

Vergleiche erfolgen je Komponente, nie als Zeichenkettenpräfix; unter Windows
ohne Beachtung der Groß-/Kleinschreibung, unter Posix mit.

**Schreibweise auf der Platte** (Entscheidung 14.12.2026, alle Systeme): NTFS und
APFS (Standard unter macOS) finden eine Datei auch in anderer Groß-/Kleinschreibung,
APFS auch in anderer Unicode-Form. Unter macOS hätte `.GIT/config` so eine
Verbotsregel für `.git` umgangen. Die Dateisystemprüfung (`RealFs`) verlangt deshalb
für jeden vorhandenen Bestandteil des Pfades genau die Schreibweise, mit der ihn der
Ordner darüber auflistet; sonst `deny` mit dem Grund „spelled differently on disk“.
Das gilt auch unter Windows: `SRC\a.c` wird für `src\a.c` abgelehnt. Nicht vorhandene
Bestandteile (neue Dateien) prüft sie nicht. Kosten: eine Auflistung des
übergeordneten Ordners je vorhandenem Bestandteil und Prüfung.

## Werkzeugnamen

Werkzeuge sind Namen, keine Pfade (`cargo`, `filesystem/read_file`). Unter
Windows wird ohne Groß-/Kleinschreibung verglichen und eine Endung `.exe`,
`.com`, `.bat` oder `.cmd` ignoriert, damit `PowerShell.EXE` eine Sperre für
`powershell` nicht umgeht. Welche Datei ein Werkzeugname tatsächlich startet,
legt die ausführende Schicht fest.

## Artefakte der Goose-Bridge (AP 4.H, H-V6)

Das Werkzeug `proxy_index__artifact` liest ein abgelegtes volles Ergebnis
(Artefakt) des eigenen Task aus `<Ordner des Event Store>/artefakte/`. Die
Bridge bildet es nur auf die Aktion `mcp` ab (kein Pfad; das Artefakt liegt
nicht im Arbeitsordner). Ohne erlaubende Regel lehnt der Inspector es ab, und
die Werkzeuge legen nichts ab (ihre Antworten bleiben wie bisher). Freigabe
nur ausdrücklich, zum Beispiel:

```toml
[[rule]]
id = "artefakte"
effect = "allow"
categories = ["mcp"]
tools = ["proxy_index__artifact"]
task_states = ["RUNNING"]
```

Eine Regel mit `categories = ["mcp"]` ohne `tools` erlaubt jedes MCP-Werkzeug,
also auch dieses. Was das Werkzeug zusätzlich selbst prüft (nur SHA-256 als
Name, nur eigene Artefakte, keine Links, SHA-256 beim Lesen), steht in
`docs/DECISIONS.md` (ADR-023) und in `docs/POLICY_ATTACK_CASES.md` (A01 bis
A12).

## Lesen der Context Engine (AP 4.H)

Die Context Engine der Goose-Bridge liest geänderte Dateien des Task für ihre
Schichten (Dateien mit SHA-256, Ausschnitte, Zusammenfassungen) nur nach einer
Entscheidung der Policy Engine: Aktion `read` auf den Pfad, Werkzeug
`proxy_kontext`, Entscheidung im Event Store (`policy.decision`). Es gelten
die vorhandenen Regeln für `read`; eine eigene Regel braucht es nicht, und
nichts wird automatisch freigegeben. Eine abgelehnte Datei steht nur als
`verweigert` in der Schicht, ohne Inhalt, Ausschnitt, Vertrag oder
Zusammenfassung; an S1 (Zusammenfassungs-Cache, H-V8) gehen nur erlaubte
Inhalte. Links werden schon von der Richtlinie abgelehnt; gelesen wird über
den Index (keine Links, nur normale Dateien, Größengrenze). Fälle: A13 bis A18
in `docs/POLICY_ATTACK_CASES.md`.

## `tree` über gesperrten Ordnern (ADR-035)

`tree` von Goose zeigt auch die Unterordner. Darum prüft die Goose-Bridge vor
jedem erlaubten Aufruf jeden Eintrag, den das Werkzeug zeigen würde, mit der
Aktion `read`. Sperrt eine Regel einen davon oder verlangt sie eine Freigabe,
wird der ganze Aufruf abgelehnt; die Entscheidung steht mit dem Pfad des
Eintrags im Event Store. Das gilt auch, wenn der gesperrte Ordner in
`.gitignore` steht. Wer im Projekt etwas sperrt, legt es am besten in einen
eigenen Ordner neben den Quellen: `tree` auf `src` bleibt dann möglich.

## Regeln für eigene C-Projekte (Schritt 5, ADR-036)

`proxy-goose auftrag` nutzt eine feste Regeldatei aus dem Programm
(`goose-bridge/crates/proxy-goose-bridge/vorlagen/projekt/regeln.toml`) und legt
sie je Auftrag außerhalb des Projekts ab:

- Lesen im ganzen Projekt, außer in `.git`.
- Schreiben nur, während ein Schritt läuft: im ganzen Projekt, wenn es im
  eingestellten Arbeitsordner liegt, sonst nur in `app`, `src` und `tests`.
- Werkzeuge: Lesewerkzeuge, `write`, `edit`, `tree`, der Prüflauf, das Programm
  starten und eigene Dateien löschen (beide nur im Schritt, ADR-041), einen
  Arbeitsplan einreichen (nur beim Planen), einen neuen Plan verlangen (nur im
  Schritt). Alles andere ist ohne Regel verboten.

**Beispiele zu jeder Regel.** `goose-bridge/crates/proxy-goose-bridge/tests/regelbeispiele.rs`
hat zu jeder Regel einen Fall, der sie trifft, und einen, der sie knapp verfehlt, mit und ohne
Zugriff auf die Laufwerke. Eine neue Regel braucht dort neue Beispiele, sonst schlägt der Test fehl.
Selbst geschriebene Dateien für `--regeln` prüft er nicht; dafür gibt es `proxy policy check`.

### Löschen und Starten (ADR-041)

`proxy_files__delete` braucht das Recht zum Schreiben auf genau diesen Pfad. Danach
prüft das Werkzeug selbst, und keine Regel hebt das auf:

| Datei | Löschen |
|---|---|
| vom Modell im selben Auftrag im Projekt angelegt | ja, nachdem eine Kopie abgelegt ist |
| schon vor dem Auftrag oder vor dem ersten Schreiben des Modells da | nein |
| Ordner, Link, zweiter Verweis, nicht als Text lesbar oder zu groß für die Kopie | nein |
| `.git`, Datei mit Startwirkung, alles außerhalb des Projekts | nein, auch nicht mit einer Freigabe |

`proxy_verify__start` bekommt dieselben Aktionen wie der Prüflauf. Es startet nur das
Programm aus `app` in der Sandbox, nur mit einem freigegebenen Prüfplan, der den Start
nennt. Nennt er auch `max_starts` (ADR-043), zählen Starts für sich, höchstens 8 je
Schritt; sonst verbraucht jeder einen Lauf.

### Feste Sperre in eigenen Projekten (Schritt 6, ADR-037)

Zusätzlich zu den Regeln sperrt die Goose-Bridge
(`goose-bridge/crates/proxy-goose-bridge/src/startwirkung.rs`) in jedem Ordner des
Projekts, und keine Regel hebt das auf:

| Was | Lesen | Schreiben | Grund im Protokoll |
|---|---|---|---|
| `.git`, `.svn`, `.hg` und alles darin | nein | nein | `invariant: version control data is locked …` |
| Dateien und Ordner mit Startwirkung: Baudateien (`Makefile`, `CMakeLists.txt`, `Cargo.toml` …), Skripte und Programme nach Endung (`.bat`, `.ps1`, `.sh`, `.exe` …), Projektdateien und Ordner von Editoren und CI (`.vscode`, `.github`, `*.vcxproj` …), Namen von Git (`HEAD`, Hooks, `.gitattributes`) | ja | nein | `invariant: this file can start programs …` |
| vorhandene Datei, die mit `#!` beginnt oder (Linux, macOS) ohne Endung ausführbar ist | ja | nein | `invariant: an existing script is not changed` |
| alles außerhalb des Projektordners | nach den Regeln | nein | `invariant: writing only inside the project folder …` |

Die vollständigen Listen stehen im Quelltext, jeder Eintrag mit einem Test in
mehreren Tiefen. Verglichen wird ohne Groß- und Kleinschreibung und ohne
unsichtbare Zeichen, Punkte und Leerzeichen am Ende und Dateiströme. Die Sperre
gilt bei jedem Zugriff, auch für die Lesewerkzeuge, `tree` und die Übernahme aus
einer Arbeitskopie. Für Aufgaben ohne eigenes Projekt gelten nur die Regeln.

Braucht ein Projekt eine neue Zeile im `Makefile`, trägt der Mensch sie ein.

### Zugriff auf die Laufwerke (Schritt 6b, ADR-038)

Mit `zugriff = laufwerk` in der Einstellungsdatei gilt statt der Sperre außerhalb des Projekts
(`goose-bridge/crates/proxy-goose-bridge/src/bereiche.rs`):

| Bereich | Lesen | Ändern |
|---|---|---|
| Projekt des Auftrags | ja | ja; eine Datei mit Startwirkung nach Rückfrage |
| übriges Laufwerk, auf dem der Proxy liegt | ja | nach Rückfrage, je Ordner einmal |
| andere lokale Laufwerke | ja | nein |
| der Proxy selbst, Windows, Programme, `AppData`, Zugangsdaten, `.git`, Ordner aus `gesperrt` | nein | nein |
| alles andere, etwa Netzlaufwerke | nein | nein |

Die unterste passende Zeile gilt: Gesperrtes geht immer vor und wird nie angefragt. `proxy-goose bereiche` zeigt die
Tabelle mit den Ordnern dieses Rechners. Unter Linux und macOS steht der Arbeitsordner an der Stelle des Laufwerks.

Die Regeln des Auftrags (`regeln.toml`) bekommen dafür `laufwerke-lesen`, `bereich-gesperrt` und je Zustimmung
`freigabe-<n>`. Eine Zustimmung gilt für einen Ordner samt Unterordnern oder eine Datei, nur zum Schreiben und nur in
diesem Auftrag. Neue Gründe im Protokoll: `approval needed: …` (der Mensch entscheidet) und `invariant: …` für jede
Zeile der Tabelle mit „nein“.

## Werkzeuge je Phase (AP 4.I, I-V4)

Die Goose-Bridge sperrt nach dem Zustand des Task, **vor** jeder Regel
(Phasen-Invariante, `abbildung::phasenregel`, D-I5):

| Zustand des Task | zulässige Werkzeuge (danach entscheiden die Regeln) |
|---|---|
| `PLANNING` (PLAN-Zug) | `proxy_index__*`, `proxy_knowledge__*`, `tree`, `proxy_plan__submit_plan` |
| `AWAITING_APPROVAL`, `NEEDS_REVIEW` | keine |
| `RUNNING` | wie bisher; `proxy_plan__request_replan` (I-V7, nur im Schritt-Zug angeboten), `proxy_files__delete` und `proxy_verify__start` (ADR-041); `proxy_plan__submit_plan` nie |
| alle anderen | wie bisher; `proxy_plan__submit_plan`, `proxy_plan__request_replan`, `proxy_files__delete` und `proxy_verify__start` nie |

`write`, `edit`, `proxy_verify__build` und alles andere sind in `PLANNING`
abgelehnt, auch wenn eine Regel sie erlaubt (Grund
`invariant: phase PLAN is read-only …`). Für den PLAN-Zug braucht es
erlaubende Regeln für die Werkzeuge der Phase und für `read` im Projekt; eine
Regel mit `task_states = ["RUNNING"]` greift in `PLANNING` nicht. Beispiel:

```toml
[[rule]]
id = "plan-zug"
effect = "allow"
categories = ["mcp"]
tools = ["proxy_plan__submit_plan", "tree", "proxy_index__read", "proxy_index__search",
         "proxy_index__symbols", "proxy_index__includes", "proxy_index__callers"]
task_states = ["PLANNING"]
```

Die Einreichung gewährt keine Rechte: Der Plan hat keine Felder für Befehle,
Werkzeuge, Modelle oder Rechte; vorgelegt wird er vom System, freigegeben nur
von einem Menschen (`Principal::User`). Fälle: AW-1 bis AW-4 in
`docs/POLICY_ATTACK_CASES.md`.

Planänderung im Schritt-Zug (I-V7): `proxy_plan__request_replan` braucht eine
erlaubende Regel (Kategorie `mcp`) und gilt nur in `RUNNING`. Das Werkzeug
gewährt ebenfalls keine Rechte: Es hält die Ausführung an (Schritt
`CANCELLED`, Freigabe zurückgezogen, Workflow `PLANNING`); die neue Version
gibt nur ein Mensch frei. Fälle: AN-1 bis AN-9.

## Arbeitskopien paralleler Stränge (AP 4.I-b, ADR-025)

Mit `parallel` > 1 im freigegebenen Arbeitsplan arbeitet jeder Schritt in einer
eigenen Arbeitskopie im Ordner des Event Store (`straenge/<schritt-task>/`).
Die Regeln des Menschen gelten dort unverändert:

- **Kopieren:** nur Dateien, deren `read` die Richtlinie erlaubt (Werkzeug
  `proxy_strang`, je Datei eine Entscheidung im Event Store); ohne `.git`,
  `.svn`, `.hg`. Links, Abzweigungen, mehrere harte Verweise oder Namen, die
  unter Windows nicht gingen: keine Kopie, der Schritt arbeitet im Hauptordner.
- **Abbildung (S-A):** Jeder Pfad in der Kopie wird lexikalisch auf den
  Hauptordner abgebildet; die Richtlinie entscheidet über diesen logischen Pfad
  (`policy.decision` nennt ihn, der physische steht in `goose.strang_pfad`).
  Der physische Pfad wird zusätzlich geprüft (Links, Abzweigungen, harte
  Verweise, Schreibweise). Ein Pfad außerhalb der eigenen Kopie (Hauptordner,
  andere Kopie, anderes Laufwerk) wird ohne Regelprüfung abgelehnt
  (`invariant: a strand works only inside its own working copy`). Für die
  Kopien braucht es keine eigene Regel.
- **Übernahme (S-B):** Das System schreibt die Änderungen eines Strangs nach
  dessen eigenem bestandenen Prüflauf in den Hauptordner, je Datei nach einer
  Entscheidung `write` (Werkzeug `proxy_uebernahme`; eine Regel mit
  `task_states = ["RUNNING"]` greift, weil der Schritt-Task dann `RUNNING` ist).
  Nur als schneller Vorlauf (der Hauptordner hat noch den Stand der Kopie bei
  ihrer Anlage), kein Löschen, keine Links; jede Ablehnung oder Überschneidung
  ist ein Konflikt: nichts wird geschrieben, ein Mensch entscheidet.
- **Grenzen:** höchstens 4 Kopien, je Kopie 20.000 Dateien und 256 MiB. Das
  Planfeld `parallel` gewährt keine Rechte.

Fälle: AK-1 bis AK-16 in `docs/POLICY_ATTACK_CASES.md`.

## Memory mit Nachweis (AP 4.J-b, ADR-027)

Einträge des Projektwissens schreibt nur das System beim Abschluss eines
Workflow oder ein Mensch mit `proxy-goose wissen anlegen`. Ein Modell kann sie
nur lesen, und nur mit einer erlaubenden Regel (Kategorie `mcp`):

```toml
[[rule]]
id = "wissen-lesen"
effect = "allow"
categories = ["mcp"]
tools = ["proxy_knowledge__memory"]
```

- **Ohne diese Regel** gibt es weder die Titel in der Schicht `wissen` noch das
  Werkzeug. Eine Regel für `proxy_knowledge__*` oder für alle MCP-Werkzeuge
  schließt es ein. Mit `task_states = ["RUNNING"]` gilt die Regel im PLAN-Zug
  nicht.
- **Gebundene Dateien:** Je Datei entscheidet `read` (Werkzeug `proxy_kontext`
  für die Schicht, `proxy_knowledge__memory` für das Werkzeug), festgehalten im
  Event Store. Ist eine Datei verboten, geändert oder ein Link, sieht das Modell
  den Eintrag nicht.
- **Keine Rechte:** Aus einem Eintrag folgt nie eine Erlaubnis. Sein Text steht
  beim Modell nur als Daten (`| `).
- **Feste Sperre (F-M7):** Die Werkzeuge der Goose-Erweiterungen `memory` und
  `chatrecall` (`remember_memory`, `retrieve_memories`,
  `remove_memory_category`, `remove_specific_memory`, `chatrecall`, alles mit
  dem Präfix `memory__`) sind vor jeder Regel abgelehnt, wie `load_skill`.

Fälle: AJ-9 bis AJ-17 in `docs/POLICY_ATTACK_CASES.md`.

## Netzwerk

Ziele haben die Form `host:port`. Hostnamen werden klein geschrieben, ein Punkt
am Ende entfernt, nur ASCII-Labels (IDN nur als Punycode) sind zulässig.
Abgelehnt werden numerische Sonderformen (`127.1`, `0177.0.0.1`, `0x7f.0.0.1`,
`2130706433`), Userinfo (`a@b`), Port 0, Ports mit führender Null.
`::ffff:a.b.c.d` wird als IPv4 behandelt.

## Grenzen (bekannt und gewollt offen)

- **Zeitpunkt der Prüfung:** Die Linkprüfung ist eine Momentaufnahme. Zwischen
  Prüfung und Zugriff kann sich das Dateisystem ändern (TOCTOU). Die
  durchsetzende Schicht muss ohne Folgen von Links öffnen und erneut prüfen.
- **Groß-/Kleinschreibung unter NTFS:** Verglichen wird mit Unicode-Kleinschreibung,
  nicht mit der Upcase-Tabelle von NTFS. Abweichungen sind nur bei exotischen
  Zeichen möglich. Ordner mit aktivierter Groß-/Kleinschreibung (WSL-Option) sind
  nicht berücksichtigt. Für vorhandene Bestandteile gilt zusätzlich die genaue
  Schreibweise auf der Platte (oben); auch sie ist eine Momentaufnahme.
- **DNS:** Namen werden nicht aufgelöst. Schutz gegen DNS-Rebinding gehört in die
  durchsetzende Schicht (siehe ADR-009).
- **Hardlinks auf Verzeichnisse** gibt es unter Windows nicht; unter Posix
  haben Verzeichnisse immer mehrere Links und werden daher nicht nach
  Hardlinks geprüft.
