# Architektur (AP 1)

```
            proxy-cli  (proxy status | proxy policy check)
               │
   ┌───────────┴────────────┐
   ▼                        ▼
proxy-policy  ──uses──►  proxy-tasks
   │  (Principal,           │
   │   TaskState)           │
   └──────────┬─────────────┘
              ▼
         proxy-store  (SQLite, WAL, Hash-Kette)
```

Abhängigkeiten zeigen nur nach unten. Es gibt genau eine Definition von
`Principal` und `TaskState` (in `proxy-tasks`); die Policy Engine verwendet
sie, statt eigene Typen einzuführen.

## proxy-store

- Eine SQLite-Datei, geöffnet mit `journal_mode=WAL`, `synchronous=FULL`,
  `foreign_keys=ON`, höchstens 10 s Warten auf die Sperre (ADR-035). Ein Store, der nicht in WAL wechseln
  kann, wird abgelehnt (`NotWal`).
- Tabelle `events(seq, ts_ms, task_id, kind, payload, prev_hash, hash)`.
  Trigger verbieten `UPDATE` und `DELETE`; die Tabelle ist append-only.
- `hash = SHA-256("proxy-event-v1\n" seq "\n" ts_ms "\n" + längenpräfixierte
  Felder task_id, kind, payload, prev_hash)`. Das erste Ereignis verweist auf
  64 Nullen. Längenpräfixe verhindern Mehrdeutigkeit durch Trennzeichen.
- Payloads werden als kanonisches JSON (sortierte Schlüssel, ohne Leerraum)
  gespeichert; `verify_chain` prüft Lückenlosigkeit, Verkettung, kanonische
  Form und jeden Hash.
- Schreibzugriffe laufen in `BEGIN IMMEDIATE`-Transaktionen. Komponenten
  schreiben ihre Projektionstabellen in **derselben** Transaktion wie das
  Ereignis; ein Absturz hinterlässt entweder beides oder nichts.
- `Store::open_read_only` (AP 4.K-a, ADR-028) liest einen festen Stand, auch
  neben einem Schreiber; es legt nichts an, migriert nicht und meldet ein
  älteres oder neueres Schema.
- Komponenten-Migrationen (`component_versions`) laufen genau einmal, in
  einer Transaktion je Migration.

Abgesichert durch den Kill-Test: ein Kindprozess schreibt Ereignisse und
Projektion, wird nach mindestens 1.000 Schreibvorgängen hart beendet, danach
müssen `PRAGMA integrity_check`, die Hash-Kette und der Abgleich Projektion ↔
Ereignisse bestehen.

## proxy-tasks

15 Zustände, Übergangstabelle und Wächter: siehe [TASK_STATES.md](TASK_STATES.md).
Alle Änderungen sind Ereignisse; `tasks`, `task_deps` und `approvals` sind
Projektionen, die sich aus den Ereignissen neu aufbauen lassen. Das Modul
`unchecked` (AP 4.K-a, ADR-028) lässt eine Aufgabe ohne Prüfplan nur mit der
Freigabe genau ihres Auftrags starten und nie ungeprüft abschließen.

## proxy-policy

Siehe [POLICY.md](POLICY.md). Die Engine entscheidet nur; sie führt nichts
aus. Durchgesetzt wird später durch Sandbox bzw. Broker. Ein LLM schlägt
Aktionen vor, entscheidet aber nie selbst über Berechtigungen.

## proxy-cli

`proxy status --db <datei>` prüft eine bestehende Datenbank (Integrität,
Hash-Kette, Projektion) und listet Tasks; eine fehlende Datei wird nicht
angelegt. `proxy policy check` wertet eine Aktion (JSON) gegen eine
Regeldatei aus. Exit-Codes: 0 ok/allow, 1 Fehler, 2 Freigabe nötig, 3 deny,
4 Store inkonsistent.

## proxy-context (AP 4.H, ADR-023)

Context Engine als reine Logik (D-H2): `zusammenstellen(eingabe, budget)`
baut aus fertigen Daten eine Nachricht für das Modell mit den Schichten
`auftrag`, `plan` (nur im Schritt-Zug, AP 4.I), `wissen` (nur mit gültigen
Memory-Einträgen, AP 4.J-b), `dateien`, `ausschnitte`, `vertraege` und
`diagnosen`, in dieser festen Reihenfolge. `Budget::fuer_kontext` nimmt
10 % des Kontexts des Profils (etwa drei Zeichen je Token, höchstens 48.000
Zeichen) und teilt es nach festen Anteilen auf die Schichten auf (Annahmen,
Abstimmung erst mit einer Messung); ein Kontext unter 7.170 Token ist ein
Fehler.
Leere Schichten entfallen, eine zu große wird deterministisch gekürzt
(erste Zeilen, Vermerk) und verdrängt keine andere. Jede Inhaltszeile
beginnt mit `| ` und zeigt Steuer- und Formatzeichen sichtbar
(`proxy_index::text`); jede Kopfzeile trägt den SHA-256 ihres Inhalts.
Das Crate liest weder Dateien noch den Event Store und greift nicht aufs
Netz zu (Architekturtest `context_engine_ohne_datei_netz_und_store`); die
Bridge (`proxy-goose-bridge::kontext`) trägt die Daten zusammen.

Zusammenfassungen großer Dateien (`Zusammenfassung`, H-V8) stehen in der
Schicht `ausschnitte` nach den Ausschnitten, als ungeprüfter Text des
genannten Modells gekennzeichnet und eingerückt als Daten.

Einbindung (Goose-Bridge, eigener Workspace, ADR-018 und ADR-023): Die
Operation `proxy_kontext` (Patch P-B, keine Änderung an Goose) liest die
geänderten Dateien eines Task nur nach einer Entscheidung der Policy Engine
(`read`, festgehalten im Event Store), ruft `zusammenstellen` und hängt das
Ergebnis zu Beginn eines Zuges und nach jeder Verdichtung als Nachricht nur
für das Modell ans Ende des Gesprächs. Ereignisse schreibt sie nur über
`TaskManager::record_goose`; `proxy-store`, `proxy-tasks` und `proxy-policy`
bleiben unverändert. Artefakte und Zusammenfassungen liegen im Ordner des
Event Store (`artefakte/`), nicht im Arbeitsordner. Einzelheiten:
`goose-bridge/README.md`, Abschnitt „Context Engine“.

## proxy-plan (AP 4.I, ADR-024)

Arbeitsplan als reine Logik (D-I4): `pruefen` prüft eine Einreichung (Modell
im PLAN-Zug oder Mensch) im Format 1 und sammelt alle Fehler mit Ort;
`Plan::sha256` ist der SHA-256 der kanonischen Form (`proxy_store::canonical_json`,
dieselbe Form wie Ereignisse und Prüfplan); `fortschreiben` bildet eine neue
Version, in der erledigte Schritte unverändert bleiben; `naechster` wählt den
nächsten Schritt nur aus Plan und Stand aus dem Event Store; `unterschied`
zeigt Änderungen zwischen Versionen; `schicht` liefert den Inhalt der
Plan-Schicht der Context Engine. Ein Plan gewährt keine Rechte (keine Felder
für Befehle, Werkzeuge, Rechte, Modelle). Das Crate liest keine Dateien,
schreibt nicht in den Event Store und greift nicht aufs Netz zu
(Architekturtest `planformat_ohne_datei_netz_und_store`). Bindung und Freigabe
im Event Store liegen in `proxy-tasks` (Modul `work_plan`, I-V3): eine Freigabe
je Planversion, Ziehungen für Workflow und Schritt-Tasks, Abschlusswächter
(`docs/TASK_STATES.md`, Abschnitt „Freigabe je Arbeitsplan“).

Ablauf (I-V6, Goose-Bridge `src/ablauf.rs`, Befehl `proxy-goose schritt`):
Ein Aufruf führt höchstens einen Zug eines Schritts aus. Beim ersten Aufruf
startet der Workflow-Task mit Ziehung 0 (`AWAITING_APPROVAL` → `READY` →
`RUNNING`); `proxy_plan::naechster` wählt aus Plan und Stand im Event Store
den nächsten Schritt. Ein neuer Schritt bekommt einen Kind-Task
`<workflow>.schritt-<id>` mit den Abhängigkeiten des Plans, wird aus der
Arbeitsplan-Freigabe gezogen, läuft in einer eigenen, mit ihm verknüpften
Goose-Sitzung (Rolle aus dem Plan) und baut mit dem Prüfplan des Workflow;
die Prüf-Tasks bleiben Kinder des Workflow-Task. Ein Schritt in `RUNNING`
wird mit derselben Sitzung fortgesetzt, ohne neue Ziehung. Den Schritt
schließt nur der Proxy ab, nach einem bestandenen Stop-Gate mit einem
Prüflauf, der nach dem Beginn des Schritts gezogen wurde (Nachweise
`schritt` und `pruefplan`); nach dem letzten Schritt folgt der Workflow
(Nachweis `arbeitsplan`). Die Plan-Schicht zeigt in jeder Anfrage des
Schritt-Zugs „step k of n“, den Schritt und die erledigten Schritte mit der
Kurzform ihres Nachweises, auch nach einer Verdichtung. Ohne gültigen
Prüfplan des Workflow für den Arbeitsordner gibt es keinen Zug; ein
gescheiterter Schritt hält den Workflow an (`BLOCKED`, ein Mensch
entscheidet). Einzelheiten: ADR-024 und `goose-bridge/README.md`, Abschnitt
„Arbeitsplan schrittweise ausführen“.

Planänderung (I-V7, `src/planaenderung.rs`): Ein Mensch (`arbeitsplan neu`)
oder das Modell im Schritt-Zug (`proxy_plan__request_replan`) hält die
Ausführung an: Freigabe zurückgezogen, offene Schritt-Tasks abgebrochen,
Workflow zurück nach `PLANNING`. Die neue Version schreibt
`proxy_plan::fortschreiben` fort (erledigte Schritte bleiben erledigt) und
braucht eine neue Freigabe.

Abbruch und Fortsetzen (I-V8): `schritt` entscheidet nur aus dem Event Store
und prüft vorher, dass die Projektion der Tasks den Ereignissen entspricht.
Ein abgebrochener Aufruf wird fortgesetzt, ohne einen Schritt zweimal zu
ziehen oder abzuschließen; abgeschlossen wird nur nach dem Stop-Gate des
eigenen Zuges.

Parallele Stränge (AP 4.I-b, ADR-025): Das Planfeld `parallel` (K, 1 bis 4)
gehört zum Hash des Plans; `proxy_plan::bereite` liefert die Schritte, die
beginnen können, und `proxy-tasks` begrenzt die aktiven Schritt-Tasks auf K
(Z-8'). In der Goose-Bridge legt der Workspace Manager (`src/strang.rs`) je
Strang eine Arbeitskopie im Ordner des Event Store an, bildet Pfade der Kopie
für die Richtlinie auf den Hauptordner ab (S-A) und übernimmt nach dem eigenen
Prüflauf als schneller Vorlauf (S-B), sonst Auffrischen oder Konflikt. Der
Koordinator (`ablauf::runde`, `proxy-goose schritt` bei K > 1) führt eine
Runde mit bis zu K gleichzeitigen Zügen in einer Laufzeit aus; Prüf- und
Lesedienst sind je Sitzung angemeldet, alle Züge teilen einen Brokerzugang
(Prüfläufe nacheinander). Kern, Richtlinie, Event Store, Sandbox, Broker und
Goose-Patches bleiben unverändert; der Abbruch der übrigen Züge bei einer
Planänderung geht über das Abbruchsignal von Goose (`reply` mit
`CancellationToken`).

## Memory mit Nachweis (AP 4.J-b, ADR-027)

`proxy_knowledge::gedaechtnis` enthält Format 1 der Einträge, ihre Regeln, den
Eintrags-Hash und die Vorlage des Systemeintrags als reine Logik
(Architekturtest `memory_format_ist_reine_logik`). Die Goose-Bridge
(`src/gedaechtnis.rs`) legt Einträge als Ereignis `goose.wissen` am System-Task
`projektwissen` und ihren Text als Artefakt ab, prüft bei jedem Abruf GW-1 bis
GW-6 und liefert die Titel für die Schicht `wissen` und den Text für das
Werkzeug `proxy_knowledge__memory`. Geschrieben wird nur beim Abschluss eines
Workflow (`src/ablauf.rs`) oder durch einen Menschen (`src/cli/wissen.rs`). Es
gibt keine eigene Tabelle und keine Änderung an `proxy-store`, `proxy-tasks`
oder `proxy-policy`.

## Geführter Auftrag (Schritt 5, ADR-036)

`proxy-goose auftrag` (`src/cli/auftrag.rs` der Goose-Bridge) führt einen Menschen durch einen Auftrag: Er zeigt,
fragt und ruft die vorhandenen Befehle über dieselbe Verteilung auf wie die Befehlszeile. Er hat keine eigene
Logik für Pläne, Freigaben oder Läufe und keinen eigenen Zustand; den nächsten Schritt liest er aus dem Event
Store. `src/projekt.rs` enthält Vorlage, Prüfplan und Regeln eines C-Projekts, `src/einstellungen.rs` die Pfade des
Benutzers, `src/bericht.rs` den Bericht (nur lesend). Neue Ereignisart `goose.projekt` am Auftrag: Ordner, Name und
die Dateien zu Beginn. Kern, Event Store und Richtlinie bleiben unverändert.

Schritt 6 (ADR-037) ergänzt zwei Module. `src/startwirkung.rs` enthält die feste Sperre eigener Projekte und mit
`entscheiden` die einzige Stelle der Anbindung, die die Regeln fragt: Inspector, Lesewerkzeuge, `tree`, Hinweise und die
Übernahme aus Arbeitskopien gehen alle dort durch. `src/einsicht.rs` schreibt den letzten Abschnitt des Berichts aus
einer `proxy_diagnostics::auswertung::Auswertung`; aus demselben Objekt entsteht der ausführliche Bericht unter
`auftraege/<Auftrag>/diagnose/<Nr.>/`. Neue Ereignisarten: `goose.rueckfrage`, `goose.textaufruf`,
`goose.wiederholter_fehler`.

Schritt 6b (ADR-038) ergänzt `src/bereiche.rs`: Es bestimmt beim Start das eigene Laufwerk und die gesperrten Ordner,
hält sie als `goose.bereiche` am Auftrag fest und urteilt über jeden Zugriff. Gefragt wird es nur von
`startwirkung::entscheiden`. Die Zustimmung des Menschen liegt im Kern (`proxy-tasks::write_access`, Ereignis
`schreibzugriff.angefragt`, Gegenstand `schreibzugriff:<sha256>`). Der Ablauf bleibt der des Auftrags:

```
Modell ruft write ──► Inspector: Regeln, dann Bereiche ──► erlaubt / abgelehnt
                                     │ der Mensch entscheidet
                                     ▼
            Anfrage im Event Store, Aufruf abgelehnt, Zug endet (Schritt bleibt RUNNING)
                                     ▼
       proxy-goose auftrag fragt ──► ja: Regel in regeln.toml ──► derselbe Schritt, nächster Zug
```

Neue Ereignisarten sind außerdem `goose.rueckfragen_grenze` und das Feld `zugriff` an `goose.projekt`.

ADR-041 ändert den Anfang des Ablaufs und ergänzt drei Module:

```
Auftrag ──► Plan mit einem Schritt (vom Proxy) ──► eine Frage für Arbeitsplan und Prüfplan ──► Schritt
                                                          ▲                                      │ nicht fertig
                                                          └── Modell teilt den Rest auf ◄── `neu` ┘
```

`src/planform.rs` bringt einen Plan des Modells in Form, bevor `proxy_plan` ihn prüft: Kennungen, erledigte Schritte,
Vorgaben. `src/dateien.rs` ist die Erweiterung `proxy_files` mit `delete`. `src/start.rs` erzeugt für
`proxy_verify__start` eine Quelle mit Argumenten und Eingabe als Daten und lässt sie als einzelnes Testprogramm (MA-03)
laufen; das Programm ruft `vorlagen/projekt/start.h` auf, eine Beigabe des freigegebenen Prüfplans. Broker und
`proxy-sandbox` kennen den Start nicht. Neue Ereignisarten: `goose.datei_geloescht`, `goose.programm_start`.

ADR-043 schließt den Kreis nach einem Halt und am Ende:

```
Schritt ──► nur noch bekannte Ergebnisse (3 in Folge) ──► Stop-Gate ◄── Modell will enden
   ▲                                                         │ bestanden, letzter offener Schritt
   ├──────────── einmal: Auftrag und Ausgaben vergleichen ◄──┤
   │                                                         ├──► fertig
   └── `ja` ◄── derselbe Auftrag als ein Schritt ◄── `weiter` ◄── nicht verifiziert
```

`src/abgleich.rs` stellt die Frage am Ende, `src/ohne_lauf.rs` zählt den Leerlauf (Grenze seit ADR-044: 3).
Programmstarts haben mit `max_starts` im Prüfplan eine eigene Zählung in `proxy-tasks`; der Broker sieht weiter nur
GCC-Ketten und Prüflinge.

## proxy-diagnostics (AP 4.L, ADR-032)

Beobachtet Aufgaben und macht sie nachträglich untersuchbar. Kein zweiter Task Manager: Zustände,
Freigaben und Nachweise stehen weiter nur in `proxy-tasks` und im Event Store.

```
 proxy-goose (zug, schritt, planen)              proxy-ressourcen (C11, eigener Prozess)
   │ Bridge: Messpunkte in spur.rs                 │ CPU, RAM, GPU in festen Abständen
   │ Goose: tracing-Meldungen, nur gelesen         │
   ▼                                               ▼
 Spur je Prozess (JSONL)     Event Store      Messreihe (JSONL)     Serverlog
   └──────────────┬───────────────┴────────────────┴───────────────────┘
                  ▼
        proxy-diagnostics::auswertung   (nur lesend, aus `proxy diagnose auswerten`)
                  ▼
        trace.json, ereignisse.csv, ressourcen.csv, bericht.html
```

- **Aufnahme:** `Spur` nimmt Einträge entgegen und schreibt jede Zeile sofort. Ihre Methoden geben nie
  einen Fehler zurück; eine Aufgabe kann an ihr nicht scheitern. Trace-ID = SHA-256 aus dem Hash des
  ersten Ereignisses im Event Store und der Aufgabe, also auch nach einem Neustart dieselbe.
- **Zeiten:** Dauern aus der monotonen Uhr, UTC nur zum Einordnen. Fehlt ein Anfang oder Ende, fehlt
  auch die Dauer (`n. v.`).
- **Auswertung:** Jeder Vorgang steht einmal, auch wenn Spur und Event Store ihn beide kennen. Was der
  Event Store kennt und die Spur nicht, ist eine Lücke im Bericht. Befunde trennen die gemessene
  Tatsache von möglichen Ursachen; jede Schwelle steht mit ihrer Grundlage in `schwellen.toml`.
- **Datenschutz:** In Spur, Tabellen und Bericht stehen nur Kennungen, Zahlen, Pfade im Arbeitsordner
  und Hashes. Texte gibt es nur mit `--spur-inhalte ja` und getrennt davon.
- **Regeln im Code:** `crates/proxy-sandbox/tests/architektur.rs` (`diagnose_beobachtet_nur`,
  `messpunkte_der_bridge_aendern_nichts`, `messprogramm_liest_nur`).
