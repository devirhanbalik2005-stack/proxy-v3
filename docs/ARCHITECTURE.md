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
  `foreign_keys=ON`, `busy_timeout=10s`. Ein Store, der nicht in WAL wechseln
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
- Komponenten-Migrationen (`component_versions`) laufen genau einmal, in
  einer Transaktion je Migration.

Abgesichert durch den Kill-Test: ein Kindprozess schreibt Ereignisse und
Projektion, wird nach mindestens 1.000 Schreibvorgängen hart beendet, danach
müssen `PRAGMA integrity_check`, die Hash-Kette und der Abgleich Projektion ↔
Ereignisse bestehen.

## proxy-tasks

15 Zustände, Übergangstabelle und Wächter: siehe [TASK_STATES.md](TASK_STATES.md).
Alle Änderungen sind Ereignisse; `tasks`, `task_deps` und `approvals` sind
Projektionen, die sich aus den Ereignissen neu aufbauen lassen.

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
