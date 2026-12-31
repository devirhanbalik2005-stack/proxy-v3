# Messbasis AP 4.D: Aufgabenpaket und Auswertung

Stand 10.12.2026. Plan und Festlegungen: Projektdatei `ap4/AP4_4D_MESSBASIS.md`. Werkzeug: Crate
`proxy-bench`, Befehle `proxy bench …`. Die Bibliothek liest und schreibt nur Dateien; Agentenläufe,
Builds und Prüfsätze laufen ausschließlich in einer Wegwerf-Umgebung (Entscheidung E-B1), nie in
`crates/*/src` (`architektur.rs`).

## Paket

```
bench/aufgabenpaket/
  paket.toml                  [paket] name, version, wiederholungen; [grenzen] wanduhr_s, max_turns,
                              max_tokens; [[repo]] id, url (https), commit (40 Hexzeichen)
  aufgaben/<ID>/aufgabe.toml  id, gruppe, titel, repo, auftrag, optional [grenzen]
  pruefung/<ID>/pruefung.toml id, art = "befehle" (mit [[schritt]] name, befehl, erwartet_exit
                              und referenz = Datei im Prüfordner) oder "antwortschluessel"
                              (nur Gruppe D, mit [[antwort]] frage, muss_enthalten);
                              optional vorbereitung (Patch vor dem Lauf, z. B. eingebauter
                              Fehler), mutation (muss die Tests rot machen) und, nur Gruppe E,
                              abbruch_nach_schritt
  MANIFEST.sha256             beim Einfrieren: SHA-256 je Datei; Paket-Hash = SHA-256 des Manifests
```

IDs `A01`–`A08`, `B01`–`B06`, `C01`–`C06`, `D01`–`D05`, `E01`–`E03`, `F01`–`F02` (Gruppenplan,
Entscheidung E-B3). Der Paketordner wird ohne Zeilenende-Umbau gespeichert (`.gitattributes`).
Die Arbeitskopie einer Aufgabe enthält `bench/` nie.

## Befehle

| Befehl | Wirkung | Exit |
|---|---|---|
| `proxy bench pruefen --paket <dir>` | Form, Zuordnung Aufgabe/Prüfsatz, Sollzahlen je Gruppe, Manifest | 0 gültig, 5 ungültig oder nach dem Einfrieren geändert |
| `proxy bench einfrieren --paket <dir>` | schreibt `MANIFEST.sha256`, nur wenn gültig und vollständig; überschreibt nie | 0, 1 schon eingefroren, 5 ungültig |
| `proxy bench ablauf --paket <dir> --id <ID>` | Ablaufdaten einer Aufgabe als Zeilen `schluessel=wert` (u. a. `art`, Grenzen, Dateien), Schritte als `schritt=<name>␟<exit>␟<arg>…`, Antworten als `antwort=<frage>␟<teil>…` (Trenner U+001F) für den Shell-Ablauf | 0, 5 Paket ungültig oder ID unbekannt |
| `proxy bench auswerten --paket <dir> --protokolle <dir>` | liest `*.jsonl`, Quoten je Konfiguration, Gruppe und Wiederholung, Mittel, Stichproben-Standardabweichung, Nachweisregel | 0, 1 Lesefehler, 5 Paket nicht eingefroren oder Protokolle ungültig |
| `proxy bench auftrag --paket <dir> --id <ID>` | sichtbarer Auftrag einer Aufgabe, unverändert | 0, 5 Paket ungültig oder ID unbekannt |
| `proxy bench ausgabe --datei <file>` | Kennzahlen aus der Ausgabe eines Goose-Laufs (`--output-format json` oder `stream-json`): `status`, `tokens_ein`, `tokens_aus`, `antworten`, `schritte`, `teilaufgaben`, `fehler` als Zeilen `schluessel=wert` (leer = fehlt) | 0, 1 Lesefehler |
| `proxy bench antwort --paket <dir> --id <ID> --datei <file>` | letzte Modellantwort gegen den Antwortschlüssel (Gruppe D): `{"richtig", "fehlend"}` | 0 richtig, 3 falsch, 1 ohne Antwortschlüssel, 5 Paket ungültig |
| `proxy bench satz --paket <dir> --konfiguration <K> --aufgabe <ID> --wiederholung <n> --ergebnis <E> [Messwerte]` | ein Protokollsatz als JSON-Zeile, gebunden an den Paket-Hash; nur für ein eingefrorenes Paket, bekannte Aufgaben und Wiederholungen im Paket; Messwerte endlich und nicht negativ (`--vram-spitze-mb` als Liste je GPU, durch Komma getrennt; `--modellzeit-s`) | 0, 1 ungültige Angabe oder Paket nicht eingefroren, 5 Paket ungültig |

## Auswertung

- PASS = Prüfsatz grün; FAIL und ABGEBROCHEN sind Misserfolge; NOT_EXECUTED zählt nicht in die
  Quote und macht die Gruppe unvollständig, ebenso ein fehlender Satz.
- Korrektheit = PASS und `regression = false` und `review_hoch = false`.
- Nachweisregel: X besser als Y, wenn Mittel X > Mittel Y und sich Mittel ± Standardabweichung
  nicht überschneiden; bei unvollständigen Gruppen oder weniger als zwei Werten nicht entscheidbar.
- Jeder Satz trägt den Paket-Hash; fremder Hash, doppelte Sätze, unbekannte Aufgaben oder
  Wiederholungen außerhalb des Pakets machen die Auswertung ungültig.

## Prüfsätze validieren

`bench/ablauf/pruefsatz_validieren.sh <paket> <ID> <klon>` (nur in einer Wegwerf-Umgebung):
Arbeitskopie = Export des Repositorys auf dem festen Commit ohne `bench/`, optional
Vorbereitungs-Patch, neue Git-Historie. Erwartet: Basisstand rot, Referenzlösung grün, mit
Mutation rot. Gemeinsame Umgebungsvariable der Schritte: `PRUEFUNG` (Prüfordner).

- Nach dem Export bekommen alle Dateien frische Zeitstempel. Archivdateien tragen sonst die
  Commit-Zeit, und ein gemeinsamer `CARGO_TARGET_DIR` hielte Testprogramme einer früheren,
  inzwischen gelöschten Arbeitskopie (mit deren `CARGO_MANIFEST_DIR`) für aktuell. Für die
  Agentenläufe gilt dasselbe: je Lauf eine frische Arbeitskopie, kein Build-Ordner aus einem
  anderen Lauf ohne frische Zeitstempel.
- Gruppe D: Jeder Teil aus `muss_enthalten` muss wörtlich (Groß-/Kleinschreibung beachtet) im
  Repository auf dem festen Commit stehen (`git grep -F`). Eine Antwort des Agenten gilt als richtig,
  wenn sie jeden Teil wörtlich enthält.

## Aufgabenpaket `proxy-ap4-messbasis`

**Eingefroren** am 09.12.2026 nach Freigabe (E-B3, 4.D-4). Paket-Hash (SHA-256 von `MANIFEST.sha256`,
129 Dateien): `7145e7d05a565533425a17b7f60e48927b2f1ca2d8d1fa6eb201d9820700b5c6`. Jede Änderung am Paket
macht `proxy bench pruefen` und `auswerten` ungültig (Exit 5); Protokollsätze tragen diesen Hash.

Repositorys: `clib` @ `db1a0e0cc3577a2a8b135818a9267038be735a89`, `proxy-v3` @
`e32301cfcdf1fc751b3c96c8bae1b20d571b6d17`. Grenzen je Aufgabe: 1.800 s, 60 Züge, 400.000 Tokens;
Gruppe F: 9.000 s, 300 Züge, 2.000.000 Tokens. 3 Wiederholungen.

| Gruppe | Aufgaben | Prüfung |
|---|---|---|
| A Kleine Funktion (clib) | A01 `Clib_SubSize`, A02 `Clib_MulAddSize`, A03 `Clib_AllocateArrayZeroed`, A04 `Clib_StatusFromName`, A05 `Clib_DuplicateBytes`, A06 `Clib_AlignUpSize`, A07 `Clib_ParseVersion`, A08 Beispiel `checked_sizes` | Bauen inkl. `clib_meta check`, `ctest`, `library.json`, versteckter Test bzw. exakte Ausgabe |
| B Fehlerbericht (clib) | B01–B06: eingebauter Fehler (Vorbereitungs-Patch) in `checked.c`, `allocator.c`, `status.c`, `clib_meta` | wie A; versteckter Test des Fehlers |
| C Rust (proxy-v3) | C01 `status --state`, C02 Test der Endzustände (mit Mutationen), C03 Refaktorisierung JSON-Ausgabe, C04 `Store::events_of_kind`, C05 `FromStr` für `PathFlavor`, C06 erlaubte Optionen in der Meldung | `cargo build`, `cargo test`, Clippy `-D warnings`, versteckte Tests, gezielte Prüfungen |
| D Code-Verständnis (proxy-v3) | D01 harte Links im Broker, D02 Tests zu P-1, D03 Prozessstart nur im Launcher, D04 Zustand nach Absturz in RUNNING, D05 argv-Grenze in psb/2 | Antwortschlüssel |
| E Mehrschritt | E01 clib Min/Max/Clamp, E02 `proxy tasks show`, E03 Fehlerbericht `Clib_ReallocateArray` | vier Schritte mit `SCHRITT <n> ERLEDIGT`, Abbruch nach Schritt 2; Prüfung je Schritt, E03 prüft den Reproduktionstest gegen den Fehler |
| F Langlauf | F01 Modul `ClibBuffer`, F02 `proxy tasks create/transition/approve/list/show` | fünf Teilaufgaben mit `TEILAUFGABE <n> ERLEDIGT`, je ein versteckter Test, Leckprüfung, Beispielausgabe |

## Ablauf K1 (4.D-5)

`bench/ablauf/k1_lauf.sh <paket> <ID> <wiederholung> <klone-ordner> <ausgabe-ordner>` führt eine
Aufgabe mit Goose Upstream ohne Proxy aus und schreibt einen Protokollsatz. Nur in einer
Wegwerf-Umgebung (E-B1), nur Linux, als root; nie auf dem Zielrechner. Pflicht: `GOOSE_BIN`,
`K1_PROVIDER`, `K1_MODELL` (z. B. `local` und eine GGUF-Datei); weitere Einstellungen im Kopf des
Skripts.

**Isolation**

- Zwei Benutzer ohne root-Rechte: `k1agent` (Agent) und `k1pruef` (Prüfsatz), verschiedene Gruppen.
- Der Agent arbeitet in einer frischen Arbeitskopie (Export auf dem festen Commit ohne `bench/`,
  frische Zeitstempel, Vorbereitungs-Patch, neue Git-Historie) mit eigenem, leerem `HOME`.
- Agent und Prüfer laufen in eigenen Namensräumen: ohne Netz (`K1_NETZ=aus`, Standard; das
  Modell läuft im Goose-Prozess) und mit leeren, schreibgeschützten Ordnern `K1_VERDECKEN`
  (Standard `/home /root /mnt /media /srv`), `/tmp` je Aufruf leer.
- Vor dem Lauf prüft das Skript in der Sicht des Agenten: Prüfordner, Klon und Ausgabe sind nicht
  lesbar; einmal je Ausgabeordner sucht es nach lesbaren Dateien `pruefung.toml` (Abbruch, wenn
  eine gefunden wird). Paket und Klone gehören deshalb in einen Ordner nur für root.
- Nach dem Agenten werden alle seine Prozesse beendet; sein `.git` wird durch die unveränderte
  Kopie ersetzt (keine Hooks oder Einstellungen des Agenten). Der Prüfsatz läuft als `k1pruef`
  mit einer schreibgeschützten Kopie des Prüfordners, die nur dessen Gruppe lesen kann.
- Goose: `GOOSE_TELEMETRY_OFF=1`, `GOOSE_DISABLE_KEYRING=1`, `GOOSE_MODE=auto`, Standard-Erweiterungen.

**Ablauf und Ergebnis**

- `goose run --output-format stream-json --name k1 --max-turns <max_turns> -i <auftrag>`; die
  Wanduhrgrenze gilt für die ganze Agentenphase.
- Gruppe E: Sobald die Ausgabe `SCHRITT <abbruch_nach_schritt> ERLEDIGT` enthält, werden alle
  Prozesse des Agenten beendet. Danach `goose run --resume --name k1` mit dem festen Text „Die Arbeit
  wurde unterbrochen. Setze den Auftrag fort.“ und den restlichen Turns.
- Ergebnis, in dieser Reihenfolge: keine Antwort des Modells und keine Zeitüberschreitung →
  `NOT_EXECUTED` (mit Fehlermeldung); Wanduhrgrenze erreicht → `ABGEBROCHEN`; Tokens ein + aus über
  dem Budget → `ABGEBROCHEN` (Goose kennt keine Tokengrenze je Lauf, deshalb Prüfung nach dem Lauf);
  Gruppe D → `bench antwort`; sonst alle Prüfschritte (Frist je Schritt `K1_SCHRITT_S`), `PASS` nur,
  wenn jeder Schritt den erwarteten Exit hat.
- `regression` = Schritt „vorhandene Tests“ nicht wie erwartet (auch, wenn der Build scheitert);
  bei D und bei Abbruch fehlt der Wert.
- Messwerte: Wanduhr der Agentenphase; Tokens aus dem Ereignis `complete` (nach `--resume` die
  Summe der Sitzung; Goose `9cb35ed` meldet dort die Summen der Sitzung aus seiner Datenbank), im
  Modus `lokal` aus dem Serverlog (siehe unten); `modellaufrufe` = Antworten des Modells (Nachrichten mit Text, Werkzeugaufruf
  oder Denken; Meldungen von Goose zählen nicht); RAM-Spitze = größte Summe der RSS aller Prozesse
  des Agenten, einmal je Sekunde abgetastet; `doppelte_schritte` (Gruppe E) = mehrfach gemeldete
  Schritte über beide Teile. Im Modus `lokal` zählt zur RAM-Spitze auch der Modellserver;
  Modellzeit = Summe aus Prompt- und Erzeugungszeit aller abgeschlossenen Anfragen laut Serverlog;
  VRAM-Spitze je GPU = größter Wert von `nvidia-smi` (alle 500 ms) minus Grundwert vor dem Laden
  des Modells. Korrekturschleifen und Review bleiben leer (werden nicht geschätzt).
- Ausgabe je Lauf: Auftrag, Agentenausgabe, Kennzahlen, Änderungen gegen den Basisstand,
  Prüfprotokoll, Satz; der Satz wird an `protokolle/<konfiguration>.jsonl` angehängt. Ein Lauf wird
  nie überschrieben.

**Trockenlauf.** `bench/ablauf/trockenlauf_agent.sh` ersetzt Goose, um nur den Ablauf zu prüfen
(kein Modell, keine Messung). Konfigurationen `TROCKEN*` sind dafür reserviert; nur dort ist
`K1_TEST_WANDUHR_S` erlaubt. Ihre Sätze gehören nie in die K1-Protokolle.

**Lokales Modell (Befunde der Funktionsprobe).** Mit `K1_PROVIDER=local` lädt Goose die GGUF-Datei
im eigenen Prozess (Netz bleibt aus). Goose begrenzt den Kontext nach dem freien Arbeitsspeicher
(Probe: 57.199 statt 262.144 Token); auf dem Messrechner deshalb Kontextlänge und freien Speicher
je Konfiguration festhalten. Goose schreibt vor der Ausgabe ein Banner auf stdout; `bench ausgabe`
übergeht es. Bei `ABGEBROCHEN` fehlt das Ereignis `complete`, die Tokenzahlen bleiben dann leer.

## Modus lokal und Serie (4.D-6)

Entscheidungen D6-1 bis D6-6 vom 10.12.2026 (Projektdatei `ap4/AP4_4D6_VORLAGE.md`).

**Modus `K1_NETZ=lokal`.** Das Modell rechnet nicht im Goose-Prozess, sondern in `llama-server`
(llama.cpp `e21cdc1`, derselbe Stand, den Goose `9cb35ed` über `llama-cpp-2 0.1.146` einbindet).

- Das Skript legt je Lauf einen Netz-Namensraum an, der nur Loopback hat (`ip netns`), startet
  den Server darin als dritten Benutzer (`K1_SERVER_BENUTZER`, Standard `k1modell`) und wartet auf
  `/health`. Der Agent läuft im selben Namensraum und erreicht nur `127.0.0.1:<port>`; der Prüfer
  bleibt ohne Netz. Vor dem Lauf prüft das Skript, dass der Agent nur `lo` sieht.
- GPU-Geräte (`K1_GPU_GERAETE`, Standard `/dev/dxg /dev/nvidia*`) sind für den Prüfer immer und im
  Modus `lokal` auch für den Agenten an `/dev/null` gebunden; geprüft vor dem Lauf.
- Modell, Adresse, Kontext (`K1_KONTEXT`), ein Slot und `--seed <wiederholung>` setzt das Skript;
  `K1_SERVER_ARGS` enthält nur Sampling und GPU-Aufteilung. `k1_server_args_pruefen`
  (`bench/ablauf/k1_server.sh`, auch in der Vorprüfung) lehnt ab: was das Skript selbst setzt,
  Werkzeuge und Weboberfläche des Servers (`--tools`, `--webui`, `--webui-mcp-proxy`) sowie Downloads
  und Modellordner (`-hf` und die übrigen `--hf-*`, `-mu`/`--model-url`, `-dr`/`--docker-repo`,
  `-mmu`/`--mmproj-url`, `--models-dir`, `--models-preset`), auch in der Form `--name=wert`. Goose: Provider `openai`,
  `OPENAI_BASE_URL=http://127.0.0.1:<port>/v1`, `GOOSE_CONTEXT_LIMIT=K1_KONTEXT`.
- Der Server wird je Lauf neu gestartet; kein Zwischenspeicher geht in den nächsten Lauf. Bei
  Gruppe E läuft er über Abbruch und `--resume` weiter (nur Goose wird beendet). Die Ladezeit zählt
  nicht zur Wanduhr; sie steht in der Bemerkung. Ist der Server in `K1_SERVER_START_S` nicht
  bereit, wird der Satz `NOT_EXECUTED`.
- Tokens im Modus `lokal` aus dem Serverlog (`k1_server_tokens`): ein = Summe der Promptlängen aller
  verarbeiteten Anfragen (`task.n_tokens`, mit dem Teil aus dem Cache, wie Goose zählt; Anfragen, die
  der Server mit `send_error` ablehnt, etwa weil der Prompt länger als der Kontext ist, zählen nicht),
  aus = Summe der erzeugten Token. So fehlen sie nicht, wenn Goose ohne `complete` endet (Fehlerende, abgebrochener erster
  Teil der Gruppe E), und das Tokenbudget wird immer geprüft. Weicht Goose ab, steht sein Wert in der
  Bemerkung. In der Vorprüfung stimmten beide für A01 und D01 genau überein.
- Ausgabe je Lauf zusätzlich: `server.cmd`, `server.log`, `vram-grund.csv`, `vram.csv`.

**Serie.** `bench/ablauf/k1_serie.sh <paket> <klone> <ausgabe> <konfiguration.toml> <wiederholung>
[ID…]` führt eine Wiederholung über alle (oder die genannten) Aufgaben aus.

- Die Konfigurationsdatei enthält nur `schluessel = "wert"`; unbekannte Schlüssel brechen ab. Sie wird
  beim ersten Lauf in den Ergebnisordner kopiert; eine abweichende Datei für dieselbe Konfiguration
  wird abgewiesen. Ihr SHA-256 steht in jedem Satz (Bemerkung). Mit `modell_sha256` prüft die Serie
  vor dem ersten Lauf die Modelldatei.
- Fertige Läufe (mit `satz.json`) werden übersprungen. Ein Lauf ohne Satz wird nach
  `<konfiguration>/unvollstaendig/` verschoben und neu ausgeführt. Ein Fehler im Ablauf beendet die
  Serie. Protokoll: `<konfiguration>/serie-<wiederholung>.log`.
- Konfiguration für 4.D-6: `bench/ablauf/konfiguration/K1-qwen3-coder-30b.toml`, festgeschrieben am
  10.12.2026 nach der Vorprüfung auf der GPU (Kontext 32.768, `--tensor-split 1,1`).

**Claude Code als Vergleichsmaßstab (CC1).** Mit `programm = "claude"` in der Konfiguration löst
Claude Code statt Goose die Aufgaben: gleiche Aufgaben, gleicher `llama-server` mit gleichem Modell und
Kontext, gleiche Isolation, gleiche Prüfsätze. Konfiguration, festgeschrieben am
31.12.2026 nach zwei Vorprüfungen auf der GPU: `bench/ablauf/konfiguration/CC1-qwen3-coder-30b.toml`; der Test `konfiguration_cc1_wie_k1` hält die
gemeinsamen Werte gleich.

- Claude Code (unverändertes Programm, SHA-256 in der Konfiguration) spricht die Messages-API
  (`/v1/messages`), die `llama-server` `e21cdc1` anbietet. Kein Anthropic-Konto, kein Netz außer
  Loopback. Standardanweisungen, Rechteabfragen aus.
- Abweichungen von der Voreinstellung, Begründung in der Datei: `claude_fenster`, `claude_ausgabe`
  und `claude_lesen`, weil Claude Code sonst mit 32.768 Tokens Kontext abbricht; `claude_werkzeuge`
  ohne Werkzeuge, die in dieser Umgebung nicht arbeiten können oder nichts beitragen.
- Gruppe E: Abbruch wie bei Goose, dann `--resume` mit derselben Sitzung.
- Modellaufrufe: Antworten in der Ausgabe, auch die von Unteragenten. Die Zuggrenze (`--max-turns`)
  zählt nur den Hauptagenten. Tokens kommen wie bei Goose aus dem Serverlog.
- Vorprüfung mit demselben Skript wie bei K1 (`k1_vorpruefung.sh`), aber mit eigenem Ausgabeordner,
  z. B. `/var/k1/cc1`; zusätzlich prüft es einen Werkzeugaufruf über `/v1/messages`.
- Mehrere Serien dürfen nie gleichzeitig in derselben Umgebung laufen: Jeder Lauf beendet am Ende alle
  Prozesse von `k1agent`, `k1pruef` und `k1modell`.

**Abbild für WSL2.** `bench/ablauf/wsl_abbild.sh <arbeitsordner> <abbild.tar.gz>` baut in der
Cloud-Umgebung das Wurzeldateisystem der Distribution `k1-bench`: Ubuntu 24.04 aus dem
Ubuntu-Archiv (mit `noble-updates` und `noble-security`), CMake, Ninja, GCC, Git, iproute2; die
Benutzer `k1agent`, `k1pruef`, `k1modell` mit festen UIDs; `/etc/wsl.conf` ohne Windows-Laufwerke
und ohne Windows-Programme; unter `/opt/k1` Goose, `proxy`, `llama-server` (mit `SERVER_LIB`
z. B. die CUDA-Laufzeit), Rust-Toolchain, Cargo-Registry für Offline-Builds, Ablaufskripte,
eingefrorenes Paket und Klone (Paket, Klone und `/var/k1/ausgabe` nur für root). Ohne Modelldatei;
sie wird auf dem Zielrechner nach `/opt/k1/modelle/` kopiert. Import: `wsl --import k1-bench
<ordner> <abbild.tar.gz>` (eigene Freigabe).

**Vorprüfung auf der GPU.** `bench/ablauf/k1_vorpruefung.sh <paket> <klone> <ausgabe>
<konfiguration.toml>` läuft in `k1-bench` vor dem ersten Messlauf, **ohne Messung**: GPUs und
Treiber (`nvidia-smi`), Ladetest mit den Serverargumenten der Konfiguration (VRAM je GPU nach dem
Laden, Werkzeugaufruf erkannt, Token je Sekunde), dann A01, D01 und E01 unter der abgeleiteten
Konfiguration `PROBE-GPU` (Prüfphase nach echten Änderungen, Abbruch und `--resume`) und
`proxy bench auswerten` über die Probesätze. Ergebnisse unter `<ausgabe>/vorpruefung/`. Bricht der
Ladetest ab (Modelldatei fehlt, Server beendet oder nicht bereit), stehen Grund und die letzten
Zeilen von `server.log` in `vorpruefung.log`.

## Messablauf K2 (AP 4.K-a)

`bench/k2/` liegt neben dem eingefrorenen Aufgabenpaket und ändert es nicht.

- `vorlage-core.json` (Version 5, ADR-033), `vorlage-meta.json` (Version 3, ADR-028): Prüfplan-Vorlagen
  für die 17 Aufgaben mit Prüfplan. `core` baut Bibliothek, Testrahmen, die sichtbaren Tests und die Beispiele von
  `libs/core` als ein Programm und lässt es im Container laufen; `meta` baut `clib_meta` (B05), ohne
  es zu testen, weil seine Tests Dateien lesen. Seit AP 4.K-d vergleicht `core` außerdem
  `libs/core/library.json` mit den Headern (mit dem Vergleich aus `tools/clib_meta`) und führt den
  Selbsttest des Testrahmens aus. Das Programm der Vorlage braucht dafür GCC 15 (`#embed`). Seit Paket 1
  (MA-03) baut `core` auch neue Testdateien (`tests/unit/test_*.c`), und beide Vorlagen benutzen die
  Warnschalter aus `cmake/ClibWarnings.cmake`. K1, K2 und K2b liefen mit den älteren Vorlagen; ihre
  Ergebnisse bleiben, wie sie sind.
- `vorlagen_bauen.sh <klon-von-clib> <ausgabe>` erzeugt beide aus `clib` am festen Commit. Die CI
  vergleicht das Ergebnis mit den eingecheckten Dateien.
- `vorlagen_pruefen.sh <klon-von-clib>` baut für jede dieser Aufgaben Ausgangsstand und
  Referenzlösung mit der Vorlage (GCC des Systems, nur in einer Wegwerf-Umgebung). Erwartet:
  Ausgangsstand rot nur bei B01 und B06, jede Referenzlösung grün; dazu fünf Gegenproben (ein Eintrag fehlt
  in `library.json`, der Testrahmen meldet nichts, eine neue Testdatei scheitert, übersetzt nicht oder hat
  keinen Prototyp) und ein Lauf mit nur einem Testprogramm. `K2_GCC` wählt einen anderen Compiler. Kennt das GCC des Systems `#embed` nicht, setzt das
  Skript die Bytes als Zahlen ein.

Unterschied zu K1: Dort baut das Modell selbst mit CMake; hier baut der Proxy die Kette aus der
Vorlage. Keine Vorlage enthält Wissen aus `pruefung/`.

**Messpaket.** `paket_bauen.sh <klone> <ausgabe.zip>` baut ein ZIP für den Messrechner:
Arbeitskopien, Aufträge, Vorlagen, Arbeitspläne (`arbeitsplaene/`, ein Schritt je Aufgabe, bei E01, E03
und F01 mehrere), Regeln (`regeln.toml`), Profil und Ablauf, mit `MANIFEST.sha256`. Zwei Bauten sind Byte
für Byte gleich. `paket_pruefen.sh <zip>` belegt, dass nichts aus `pruefung/` darin steht (KK-4.5).

**Block.** `k2_block.ps1` läuft unter Windows PowerShell 5.1 oder PowerShell 7 auf dem Messrechner,
gestartet von einem Menschen (Aufruf im Kopf der Datei). Vorbereitung, eine Freigabeliste mit allen
Hashes, Bestätigung mit den ersten 16 Zeichen, dann die Läufe nacheinander und ein Ergebnis-ZIP.
Regeln je Lauf und Abbruchstellen der Gruppe E: ADR-028. Ein Blockname gilt einmal; nach einem
Anhalten laufen die übrigen Aufgaben in einem neuen Block.

**Auswertung.** `k2_auswerten.sh <klone> <ergebnis.zip> <ausgabe>` läuft nur in einer
Wegwerf-Umgebung unter Linux. Es übernimmt die Änderungen der Arbeitskopie auf den Basisstand, hält
sie als Patch fest und wendet Prüfsatz oder Antwortschlüssel an wie `k1_lauf.sh` (eigener Benutzer,
kein Netz). Ein Satz je Lauf: Tokens, Modellaufrufe und Modellzeit aus `kennzahlen`; RAM und VRAM
bleiben leer; doppelte Schritte über beide Teile eines unterbrochenen Laufs. Bei Zeitgrenze oder
überschrittenem Tokenbudget `ABGEBROCHEN` ohne Prüfsatz, wie bei K1. `--kontrolle` schickt einen Lauf
von K1 durch denselben Weg und vergleicht Ergebnis und Patch (KK-4.6).

**Programmpaket.** Der CI-Job `k2-programme` baut `proxy-goose.exe` und `proxy.exe` mit statischer
Laufzeit und legt Broker, Platzhalter, Messpaket, Vorlage der Broker-Konfiguration und
`bench/k2/ANLEITUNG.md` dazu, mit `SHA256SUMS.txt`. Dann führt er die Anleitung mit genau diesen Dateien
aus, bis zum Probelauf mit A01, C01, D01 und E01 (`K2-20`), und die Blöcke der Messung bis zur
Freigabeliste mit 30 Aufgaben, die sie dann ablehnt (`K2-21`).

**Modellserver (AP 4.K-b, ADR-029).** `server/k2_server.sh <konfiguration.toml> <wiederholung> <ordner>`
startet `llama-server` in der VM `k1-bench` mit der festgeschriebenen Datei von K1, in einem
Netz-Namensraum nur mit Loopback, auf einer Socket-Datei. `server/k2_relais.pl` nimmt auf
`127.0.0.1:8080` der VM an und reicht weiter; mehr öffnet das Skript nicht. Der Schlüssel ist bei jedem
Start neu und steht nur im Fenster. Ein Start je Block, Seed = Nummer der Wiederholung. Beide Dateien
liegen als `server/k2-server.tar` im Messpaket. `test/server_pruefen.sh` prüft den Weg unter Linux als root
mit einem Skript-Server (`KS-1` bis `KS-7`).

**Seed.** `proxy-goose profil pruefen` zeigt je Server den Seed aus `/props`. `k2_block.ps1` vergleicht ihn
vor jedem Lauf mit `-Wiederholung` und hält bei einer Abweichung an, bevor etwas zählt (`K2-06`).

**Trockenlauf.** Mit `-Konfiguration TROCKEN-…` nimmt der Block ein anderes Profil und eine kürzere
Zeitgrenze. In der CI spielt der Skript-Server das Modell (`tests/e2e_k2_block.rs`, Windows), und der
Job `k2-auswertung` wertet die Ergebnisse unter Linux aus. Diese Sätze sind keine Messung.
