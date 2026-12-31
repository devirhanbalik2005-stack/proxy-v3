# Migration eines psb/1-Journals nach psb/2

Hinweis: psb/3 (ADR-048) benutzt dasselbe Journalformat wie psb/2. Ein psb/2-Journal braucht keine Migration.

Stand: AP 3, F5. **Dieses Verfahren wurde nur mit Testdaten in der CI und im Modell ausgefuehrt.**
Eine Migration des produktiven Journals auf dem Zielrechner ist **NICHT AUSGEFUEHRT** und braucht die
ausdrueckliche Bestaetigung des Nutzers.

## 1. Ausgangslage

- Ein psb/1-Journal (`jobs.log`) beginnt mit einer Zeile `oeffnen` und hat keine `broker_id`.
- Ein psb/2-Broker erkennt es beim Start und geht in den Integritaetsmodus mit `grund` `journal_v1`.
  Er schreibt nichts, startet nichts und bietet nur `journal_lesen` und `journal_anlegen` an.
- Es gibt keinen automatischen Weg aus diesem Zustand. Die Migration ist eine Genesis "neu beginnen"
  mit einer menschlichen Freigabe.

## 2. Was die Migration tut

1. Der Broker liefert den Befund (`zustand=integritaet`, `grund=journal_v1`, Position des alten
   Journals, `ort` des Zustandsordners) und dessen `befund_sha256`.
2. Das Harness legt eine Freigabe an der System-Aufgabe `sandbox-broker` an
   (`art=journal_genesis`, `aktion=neu_beginnen`, Befund-Hash, Nonce, Position, Gueltigkeit).
3. Ein Mensch erteilt die Freigabe.
4. `journal_anlegen` mit `approval_id`, `nonce`, `befund_sha256`:
   - `jobs.log` wird nach `jobs.archiv.<Zeit>.log` **umbenannt** (Inhalt unveraendert, nichts geloescht).
   - Eine neue Genesis-Zeile mit neuer `broker_id`, `vorgaenger_n` und `vorgaenger_sha256` (Ende des
     alten Journals) wird in `jobs.log.neu` geschrieben, auf die Platte gebracht und ohne Ersetzen nach
     `jobs.log` umbenannt.
5. Das Harness gleicht das neue Journal ab, verbraucht die Freigabe und setzt den ersten Anker in
   derselben Transaktion.
6. Die `job_id` des alten Journals bleiben fuer den Broker gesperrt, solange das Archiv im
   Zustandsordner liegt (`E_DUPLICATE`).

## 3. Belege

| Test | Art | Ergebnis |
|---|---|---|
| `abgleich::tests` F5 (v1-Journal, Archiv unveraendert, `vorgaenger_n` 1) | [Code] Modell | bestanden (lokal, CI `test`) |
| `test_psb_win` W-05 (Oeffnen ohne Anlegen, Genesis, Archiv, Sperre) | [CI] Windows | bestanden |
| `e2e` E2E-00 (psb/1-Testjournal → `journal_v1` → Migration mit Freigabe; Archiv inhaltsgleich) | [CI] echter Broker | bestanden (CI zu becf5e5 und spaeter) |
| Migration des produktiven Journals | Zielrechner | **NICHT AUSGEFUEHRT** |

## 4. Sicheres Verfahren auf dem Zielrechner (vorbereitet, nicht ausgefuehrt)

Voraussetzungen:

- Ausdrueckliche Bestaetigung des Nutzers fuer diesen Schritt.
- [offen] Es gibt noch **keinen Bedienweg** (CLI-Befehl) fuer Befund anzeigen, Freigabe erteilen und
  `journal_anlegen`. Die Funktionen existieren als Bibliothek (`proxy_sandbox::abgleich`) und sind nur
  aus Tests aufrufbar. Ein Befehl `proxy sandbox ...` ist Voraussetzung fuer AP 4.
- Broker und Harness auf demselben Commit; kein laufender Broker (Sperre `broker.lock`).

Ablauf:

1. **Kopie anlegen:** Zustandsordner vollstaendig kopieren (Journal und Archive) und SHA-256 von
   `jobs.log` notieren. Die Kopie liegt ausserhalb des Zustandsordners.
2. **Trockenlauf auf der Kopie:** Broker mit einer Konfiguration starten, deren `zustand_basis` auf die
   Kopie zeigt. Erwartet: Integritaet `journal_v1`. Migration durchfuehren, pruefen:
   - Archiv hat denselben SHA-256 wie das notierte `jobs.log`.
   - Neues `jobs.log` hat genau eine Genesis-Zeile, `vorgaenger_n` = Zeilenzahl des alten Journals.
   - Abgleich danach `bereit`, Anker = Journal-Ende.
3. **Befund vergleichen:** Befund des Trockenlaufs mit dem Befund am Original vergleichen; `ort`
   unterscheidet sich (anderer Ordner), alle anderen Felder muessen gleich sein.
4. **Migration am Original:** nur nach erneuter Bestaetigung; dieselben Pruefungen wie in Schritt 2.
5. **Rueckweg:** Das alte Journal ist nicht veraendert, nur umbenannt. Zurueck zu psb/1 hiesse alten
   Broker-Stand, Archiv zurueckbenennen, neues Journal entfernen. Das ist eine eigene, freizugebende
   Handlung und wird nicht automatisiert.

## 5. Risiken

- Ein Absturz zwischen Genesis und erstem Anker (G2) fuehrt beim naechsten Start in den
  Integritaetsmodus; es braucht dann eine neue Freigabe. Kein Datenverlust (Archiv bleibt).
- Wer den Zustandsordner schreiben kann, kann das Archiv entfernen; dann sind die alten `job_id` nicht
  mehr gesperrt. Die ACL-Pruefung des Zustandsordners (PE-5) liest nur, sie setzt nichts.
