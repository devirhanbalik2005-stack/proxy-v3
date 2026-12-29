# Task-Zustände

Der Task-Manager (`crates/proxy-tasks`) kennt 15 Zustände. Die einzige Quelle
der Wahrheit für erlaubte Übergänge ist `TaskState::allowed_targets` in
`crates/proxy-tasks/src/state.rs`. Die Tabelle unten wird daraus erzeugt; der
Test `doc_table_matches_transition_table` schlägt fehl, wenn sie veraltet ist.
Neu erzeugen: `PROXY_REGEN_DOCS=1 cargo test -p proxy-tasks --test tasks doc_table`.

## Übergänge

<!-- transitions:begin -->
| Von | Erlaubte Ziele | Endzustand |
|---|---|---|
| CREATED | ANALYZING, BLOCKED, CANCELLED | nein |
| ANALYZING | PLANNING, NEEDS_REVIEW, BLOCKED, FAILED, CANCELLED | nein |
| PLANNING | AWAITING_APPROVAL, NEEDS_REVIEW, BLOCKED, FAILED, CANCELLED | nein |
| AWAITING_APPROVAL | READY, PLANNING, BLOCKED, CANCELLED | nein |
| READY | RUNNING, BLOCKED, CANCELLED | nein |
| RUNNING | VALIDATING, BLOCKED, FAILED, CANCELLED, RECOVERY_REQUIRED | nein |
| VALIDATING | COMPLETED, COMPLETED_WITH_WARNINGS, NOT_VERIFIED, NEEDS_REVIEW, RUNNING, FAILED, CANCELLED, RECOVERY_REQUIRED | nein |
| COMPLETED | – | ja |
| COMPLETED_WITH_WARNINGS | – | ja |
| BLOCKED | ANALYZING, PLANNING, READY, FAILED, CANCELLED | nein |
| NEEDS_REVIEW | PLANNING, READY, VALIDATING, FAILED, CANCELLED | nein |
| FAILED | – | ja |
| NOT_VERIFIED | VALIDATING, NEEDS_REVIEW, CANCELLED | nein |
| CANCELLED | – | ja |
| RECOVERY_REQUIRED | READY, VALIDATING, NEEDS_REVIEW, FAILED, CANCELLED | nein |
<!-- transitions:end -->

`CREATED` ist nur Startzustand; kein Übergang führt dorthin zurück.

## Wächter (Guards)

Zusätzlich zur Tabelle prüft `TaskManager::transition`:

| Übergang | Bedingung |
|---|---|
| → `COMPLETED` | Mindestens ein Nachweis; jeder mit Prüfname und Referenz; alle `PASSED`; keine Warnungen |
| → `COMPLETED_WITH_WARNINGS` | Wie oben, aber mindestens eine nicht leere Warnung |
| → `COMPLETED*` mit `FAILED`-Nachweis | Abgelehnt (`FAILED` oder `NEEDS_REVIEW` verwenden) |
| → `COMPLETED*` mit `NOT_EXECUTED`/`NOT_SUPPORTED` | Abgelehnt (`NOT_VERIFIED` verwenden) |
| → `RUNNING` | Alle Abhängigkeiten sind `COMPLETED` oder `COMPLETED_WITH_WARNINGS` |
| → `READY` (aus jedem Zustand) | Eine Freigabe desselben Tasks im Status `GRANTED`; sie wird im selben Schritt `CONSUMED`. Gilt auch für `BLOCKED`, `NEEDS_REVIEW` und `RECOVERY_REQUIRED` → `READY`, damit ein Umweg die Freigabe nicht umgeht. Eine Prüfplan-Freigabe (`pruefplan:<sha256>`) ist hier nie zulässig (A-9) |
| → `READY` eines Prüf-Task durch eine Ziehung | Nur `draw_check_run`, Wächter W-1 bis W-7 (Abschnitt „Freigabe je Prüfplan“) |
| → `COMPLETED*` eines Task mit vorgelegtem Prüfplan | Für jedes Rezept des zuletzt vorgelegten Plans ein Nachweis `pruefplan` (`PASSED`) mit Referenz `<Prüf-Task>:<Dateistand>`: der Prüf-Task ist ein Kind, `COMPLETED*`, aus diesem Plan gezogen und mit Nachweisen `dateistand` (derselbe Wert) und `rezept` abgeschlossen (F-E4, A-11) |
| → `READY` eines Workflow mit Arbeitsplan oder eines Schritt-Task | Nur `draw_workflow_start` (S-1 bis S-4) oder `draw_step` (Z-1 bis Z-9), Abschnitt „Freigabe je Arbeitsplan“; gewöhnliche Freigaben und Arbeitsplan-Freigaben über `transition` sind abgelehnt (Z-10) |
| → `COMPLETED*` eines Schritt-Task oder eines Workflow mit Arbeitsplan | AB-1 (Nachweis `schritt`) und AB-2 (Nachweis `arbeitsplan`, alle Schritte erfolgreich) |
| → `READY` mit einer Freigabe `ohne-pruefplan:<sha256>` | Nur eine Aufgabe ohne Eltern-Task, Arbeitsplan und Prüfplan, auch noch beim Verbrauch der Freigabe (AK-9), Abschnitt „Aufgabe ohne Prüfplan“ |
| → `COMPLETED*` einer so gestarteten Aufgabe | Abgelehnt, solange kein später vorgelegter Prüfplan bestanden ist; mit Prüfplan gilt die Zeile zu `pruefplan` (AK-8) |

Nur `VALIDATING` führt in einen abgeschlossenen Zustand. `NOT_VERIFIED`,
`FAILED`, `BLOCKED` und `NEEDS_REVIEW` erreichen `COMPLETED` nie direkt.

## Freigaben

Status: `PENDING` → `GRANTED` | `DENIED`; `PENDING`/`GRANTED` → `CANCELLED`;
`GRANTED` → `CONSUMED` (nur durch einen Übergang nach `READY`, bei einer
Prüfplan-Freigabe durch die letzte Ziehung, bei einer Arbeitsplan-Freigabe durch den Abschluss
des Workflow).

Nur `Principal::User` darf eine Freigabe entscheiden. Agenten (LLM-Rollen) und
das System selbst werden mit `NotAuthorized` abgewiesen, auch ein Agent, der
sich `user` nennt. Eine verbrauchte, abgelehnte oder zurückgezogene Freigabe
kann nicht wiederverwendet werden.

## Freigabe je Prüfplan (AP 4.E-1, ADR-019)

Freigegeben am 11.12.2026 (F-E1 bis F-E4). Code: `crates/proxy-tasks/src/check_plan.rs`,
`crates/proxy-sandbox/src/pruefplan.rs`, `gcc.rs`.

1. Das System legt für einen Task einen Prüfplan vor (`present_check_plan`, nur
   `Principal::System`): Ereignis `pruefplan.vorgelegt` mit Plan und SHA-256 und im selben
   Schritt eine Freigabe mit dem Gegenstand `pruefplan:<sha256>`. Der Hash muss der SHA-256 der
   kanonischen Form des Plans sein (`check_plan_sha256`). Der Plan nennt
   `max_laeufe` (1 bis 8; für einen Task mit vorgelegtem Arbeitsplan 1 bis 8 je Schritt, zusammen
   höchstens 32, AP 4.K-d V5) und `gueltig_bis_ms` (höchstens 24 Stunden nach dem Vorlegen) und
   mindestens ein Rezept. Andere Wege zu so einem Gegenstand (`request_approval`) sind gesperrt.
2. Ein Mensch erteilt die Freigabe wie jede andere. Sie ist ein Kontingent von `max_laeufe`
   Prüfläufen; zurückziehen geht jederzeit (`cancel_approval`).
3. Je Prüflauf legt das System einen Kind-Task an (Prüf-Task) und führt ihn mit
   `draw_check_run` nach `READY` (Ziehung, Ereignis `approval.drawn` mit `k`). Die letzte Ziehung
   verbraucht die Freigabe (`approval.consumed`).
   Für einen Schritt eines Arbeitsplans nennt die Ziehung den Schritt-Task (`draw_check_run_for`,
   Felder `schritt_task` und `schritt_k`); erlaubt die Freigabe mehr als 8 Läufe, ist das Pflicht (W-9).
   Nennt der Plan `max_starts` (ADR-043, gleiche Grenzen wie `max_laeufe`, nur mit einem Testschritt), zieht
   `draw_program_start` Programmstarts mit denselben Wächtern, aber eigener Zählung (`start: true`,
   `max_laeufe` nennt dann `max_starts`). Diese Ziehung verbraucht weder Prüflauf noch Freigabe und ist nie
   ein Nachweis.
4. Eine Ziehung trägt genau eine GCC-Kette eines Rezepts des Plans; Einzelläufe
   (`im_sandbox_ausfuehren`) sind damit nicht zulässig.
5. `proxy_sandbox::prueflauf` (Werkzeug `build` und Stop-Gate) prüft Rezept, Auftrag und
   Broker, bevor es zieht, und nennt den Prüf-Task `<task>.pruef-<n>`. Scheitert die Ziehung, geht
   der Prüf-Task mit Grund nach `CANCELLED`. Nach einer bestandenen Kette geht er von `VALIDATING`
   nach `COMPLETED` mit den Nachweisen `build` (Kette), `dateistand` und `rezept`; nach einer
   gescheiterten Kette steht er in `FAILED` (oder `CANCELLED` bei Abbruch).
6. Stop-Gate (V-5, `proxy-goose-bridge::stopgate`): am Zugende eines Task in `RUNNING` mit
   vorgelegtem Plan endet der Zug nur, wenn jedes Rezept zum aktuellen Dateistand einen
   bestandenen Prüflauf hat (der Task bleibt `RUNNING` und schließt mit dem Nachweis `pruefplan`
   ab). Ist kein Lauf mehr möglich (Kontingent verbraucht, Plan nicht freigegeben oder
   abgelaufen, kein Broker, dieselben Fehler nach der Lagemeldung, zu oft ohne Ziehung
   angehalten), führt das System den Task über `VALIDATING` nach `NOT_VERIFIED`, mit Nachweis
   `pruefplan` (`FAILED` mit `<prüf-task>:<dateistand>` oder `NOT_EXECUTED` mit dem Plan-Hash).
   Seit AP 4.K-d (V3, ADR-030): Hat das Modell bis zum bestandenen Prüflauf keine Datei geändert, kommt
   einmal eine Rückfrage (`NACHFRAGE`), beim zweiten Mal endet der Task mit `NOT_VERIFIED`. Geänderte
   Dateien, die kein Rezept liest, stehen als `warnungen` im `PASS`; der Abschluss ist dann
   `COMPLETED_WITH_WARNINGS`.
   ADR-043: Nennt der Plan `max_starts` und ist es der letzte offene Schritt, fragt das Gate nach bestandener
   Prüfung einmal nach dem Vergleich mit dem Auftrag (`ABGLEICH`); der Zug geht weiter, die Nachweise bleiben.
   Ruft das Modell dreimal in Folge nur bekannte Ergebnisse ab (ADR-044, vorher sechsmal), prüft das Gate, als hätte
   es den Zug beendet.
7. Context Engine (AP 4.H, H-V5, `proxy-goose-bridge::kontext`): Folgen drei Verdichtungen
   eines Task in `RUNNING` aufeinander, ohne dass sich dazwischen der Dateistand oder die letzte
   Entscheidung des Stop-Gate geändert hat, führt das System den Task mit derselben Funktion wie
   das Stop-Gate über `VALIDATING` nach `NOT_VERIFIED` (Ereignis `goose.stop_gate` mit Grund
   `kontext_erschoepft`, Nachweis `kontext` `NOT_EXECUTED` mit den Folgenummern der Ereignisse
   `goose.verdichtung`); der Zug endet. Ist der Task nicht mehr `RUNNING`, geschieht nichts.

| Nr. | Wächter der Ziehung (alle in einer Transaktion) |
|---|---|
| W-1 | Nur `Principal::System` |
| W-2 | Die Freigabe gehört dem Eltern-Task und ist `GRANTED`, laut Projektion **und** laut Ereignissen |
| W-3 | Gegenstand `pruefplan:<sha256>` mit dem Hash des zuletzt vorgelegten Plans des Eltern-Task |
| W-4 | Bisherige Ziehungen derselben Art (aus den Ereignissen gezählt) < `max_laeufe`, bei Programmstarts < `max_starts` (ohne das Feld 0, ADR-043) |
| W-5 | Jetzt < `gueltig_bis_ms` |
| W-6 | Eltern-Task ist `RUNNING` oder `VALIDATING` |
| W-7 | Prüf-Task vom System angelegt, ohne Abhängigkeiten, nur `CREATED` → `ANALYZING` → `PLANNING` → `AWAITING_APPROVAL`, keine frühere Ziehung |
| W-8 | Beim Lauf (`gcc_kette_ausfuehren`): der gezogene Plan ist noch der zuletzt vorgelegte, sein Hash stimmt, Broker-Version, Konfigurations-Hash und Version der Garantietabelle wie im Plan, der Auftrag ist ein Lauf eines Rezepts, bei einem Programmstart nur mit einem einzelnen Testprogramm (ADR-043); sonst kein Schritt |
| W-9 | AP 4.K-d, V5: Eine Ziehung für einen Schritt gehört zu einem Schritt-Task dieses Workflow und dessen bisherige Ziehungen derselben Art sind weniger als 8; ohne Schritt nur, wenn `max_laeufe` (bei Programmstarts `max_starts`) höchstens 8 ist |

`sandbox.kette_begonnen` hält bei einer Ziehung zusätzlich `pruefplan` fest: Freigabe-ID, `k`,
`max_laeufe`, Plan-Hash, Rezept und Dateistand (SHA-256 über Namen und SHA-256 der Dateien).

## Testlauf aus einer Ziehung (AP 4.E-b, ADR-019)

Spezifikation freigegeben am 11.12.2026, 17:42 (F-B1 A, F-B2, F-B3, F-B4). Code:
`crates/proxy-tasks/src/check_plan.rs` (`draw_test_run`), `crates/proxy-sandbox/src/prueflauf.rs`,
`pruefling.rs`, `harness.rs` (`pruefling_starten`).

1. Ein Rezept mit Ziel `programm` darf in einem Plan der Version 2 bis 5 (Version 3: Abbildung und
   Beigaben, AP 4.K-a, ADR-028; Version 4: einzelne Dateien, AP 4.K-d, ADR-030; Version 5: eigene
   Testprogramme, Paket 1, ADR-033) einen Testschritt tragen
   (Argumente aus dem Plan, Wandzeit 1 bis 300 s). Nach bestandener Kette legt `prueflauf` das
   gelinkte Programm unter dem Pfad des Allowlist-Eintrags `programm.pruefling` ab, liest es zurück
   und vergleicht den SHA-256 mit dem der Kette (Ereignis `sandbox.pruefling_abgelegt` am
   Prüf-Task).
2. Das System legt den Test-Task `<prüf-task>.test` als Kind des Prüf-Task an und führt ihn mit
   `draw_test_run` nach `READY` (Ereignis `approval.test_drawn`, Freigabe des Plans, kein weiteres
   Kontingent).
3. Unmittelbar vor dem Start prüft der Harness die Datei noch einmal gegen den Hash der Testziehung
   (WT-5) und startet nur `pruefling` (`pruefling_starten`, Garantien WT-7). Das Ergebnis steht in
   `sandbox.test_ausgabe` am Prüf-Task. Bestanden nur mit Ende `normal` und Exit 0: Test-Task
   `COMPLETED` mit Nachweis `test`, Prüf-Task `COMPLETED` mit `build`, `dateistand`, `rezept` und
   `test` (= Test-Task). Sonst `FAILED` (der Test-Task `CANCELLED`, wenn er nicht gestartet wurde).
4. Abschlusswächter F-E4: Bei einem Rezept mit Testschritt zählt ein Prüflauf nur mit dem Nachweis
   `test`, der einen bestandenen Testlauf derselben Ziehung, desselben Rezepts und desselben Plans
   nennt.
5. Ein Einzellauf (`im_sandbox_ausfuehren`) startet `pruefling` nie, auch nicht mit einer eigenen
   Freigabe, und läuft nie über eine Ziehung oder Testziehung.

| Nr. | Wächter der Testziehung (alle in einer Transaktion) |
|---|---|
| WT-1 | Nur `Principal::System` |
| WT-2 | Eltern-Task ist ein gezogener Prüf-Task in `VALIDATING` (seine Kette hat bestanden); Test-Task frisch wie bei W-7 |
| WT-3 | Plan seit der Ziehung unverändert; das Rezept hat dort einen Testschritt |
| WT-3/WT-5 | `sandbox.pruefling_abgelegt` des Prüf-Task nennt diesen Plan, diese Ziehung `k`, dieses Rezept und einen SHA-256; er steht in der Testziehung |
| WT-4 | Höchstens ein Testlauf je Ziehung (aus den Ereignissen) |
| WT-6 | Freigabe laut Ereignissen erteilt, nicht zurückgezogen, Plan nicht abgelaufen; Haupt-Task `RUNNING` oder `VALIDATING` (auch nach der letzten Ziehung) |
| WT-5 (Harness) | Unmittelbar vor `start`: Datei am Pfad hat den SHA-256 der Testziehung |
| WT-7 (Harness) | Mindestgarantien und G-19, G-08 `ENFORCED` |

## Freigabe je Arbeitsplan (AP 4.I, ADR-024)

Spezifikation `ap4/AP4_4I_SPEZIFIKATION_ARBEITSPLAN.md` (I-V1) freigegeben am 15.12.2026, 23:46
(F-I1 bis F-I6). Code: `crates/proxy-tasks/src/work_plan.rs`, Format und Prüfung in
`crates/proxy-plan`.

1. Das System legt für einen Workflow-Task (oberste Ebene, Zustand `PLANNING`) einen Arbeitsplan
   vor (`present_work_plan`, nur `Principal::System`): Der Plan wird mit `proxy_plan::pruefen`
   (erste Version) oder `proxy_plan::lesen` geprüft, der Hash muss der SHA-256 der vollständigen
   kanonischen Form sein. Ereignis `arbeitsplan.vorgelegt` (SHA-256, Version, Vorgänger, Plan,
   Auslöser), im selben Schritt eine Freigabe mit dem Gegenstand `arbeitsplan:<sha256>` und der
   Übergang nach `AWAITING_APPROVAL`. `request_approval` mit diesem Gegenstand ist gesperrt.
2. Ein Mensch erteilt die Freigabe wie jede andere (`decide`, nur `Principal::User`); sie hat
   kein Ablaufdatum (F-I2) und kann jederzeit zurückgezogen werden (`cancel_approval`).
3. Start-Ziehung (`draw_workflow_start`): der Workflow geht mit der erteilten Freigabe von
   `AWAITING_APPROVAL` nach `READY`; die Freigabe bleibt `GRANTED`.
4. Je Schritt legt das System den Kind-Task `<workflow>.schritt-<id>` mit den Abhängigkeiten des
   Plans an und führt ihn mit `draw_step` nach `READY` (Ereignis `approval.plan_drawn` mit
   Schritt und `k`). Es ist höchstens ein Schritt zugleich aktiv (F-I3).
5. Ein Schritt-Task schließt nur mit dem Nachweis `schritt` ab, der einen bestandenen Prüf-Task
   des Workflow nennt, der nach dem Beginn des Schritts (`RUNNING`) gezogen wurde (AB-1). Der
   Workflow schließt nur mit dem Nachweis `arbeitsplan` (= Hash des zuletzt vorgelegten Plans) ab,
   wenn jeder Schritt dieses Plans erfolgreich abgeschlossen oder als erledigt vermerkt ist (AB-2);
   dieser Abschluss verbraucht die Freigabe (`approval.consumed`). Der Prüfplan-Wächter (F-E4)
   gilt für den Workflow weiter.
6. Planänderung (F-I6): neue Version `n + 1` mit dem Hash der vorigen als Vorgänger, erst wenn die
   alte Freigabe zurückgezogen und kein Schritt-Task mehr offen ist; erfolgreich abgeschlossene
   Schritte bleiben unverändert und als `erledigt` vermerkt, Ids anderer Schritt-Tasks werden nicht
   wieder verwendet (F-I5: Wiederholung = neuer Schritt mit neuer Id). Jede Version braucht eine
   eigene Freigabe.
7. PLAN-Zug (I-V4, `proxy-goose planen`): Das System führt den Workflow-Task nach `PLANNING`;
   das Modell liest nur und reicht den Plan mit `proxy_plan__submit_plan` ein, die Bridge legt ihn
   als System vor. Nach mehr als 3 ungültigen Einreichungen in einem Zug geht der Task von
   `PLANNING` nach `NEEDS_REVIEW`. Ein Workflow-Task mit Arbeitsplan bekommt keinen
   Ausführungszug.
8. Eine Ziehung aus einem Arbeitsplan trägt keinen Sandbox-Lauf: `ready_approval` liefert für
   solche Tasks nichts, Builds und Tests laufen nur über Prüf-Tasks (Prüfplan, ADR-019).
9. Befehle für den Menschen (I-V5, `proxy-goose aufgabe` und `arbeitsplan`): `aufgabe anlegen`
   legt den Workflow-Task (`Principal::User`) und seinen Auftrag (`goose.auftrag`) in einer
   Transaktion an; `arbeitsplan vorlegen` legt einen vom Menschen geschriebenen Plan vor (das
   System führt den Task dazu aus `CREATED`/`ANALYZING` nach `PLANNING`, dann wie Punkt 1).
   `arbeitsplan freigeben` entscheidet nur mit Name und Hash des zuletzt vorgelegten Plans, nur
   in `AWAITING_APPROVAL`. Nach `arbeitsplan ablehnen` (`DENIED`) oder `zurueckziehen`
   (`CANCELLED`) führt das System einen wartenden Workflow `AWAITING_APPROVAL` → `PLANNING`
   zurück und hält Art und Grund als `goose.arbeitsplan_ruecknahme` fest (eine Transaktion);
   ein laufender Workflow behält seinen Zustand.
10. Schrittweise Ausführung (I-V6, `proxy-goose schritt --task <workflow>`), höchstens ein Zug
    je Aufruf: Workflow `AWAITING_APPROVAL` → `READY` (Start-Ziehung) → `RUNNING` in einer
    Transaktion; der nächste Schritt nach `proxy_plan::naechster`; Schritt-Task anlegen, dann in
    einer Transaktion `CREATED` → `ANALYZING` → `PLANNING` → `AWAITING_APPROVAL` → `READY`
    (`draw_step`) → `RUNNING`; ein Schritt in `RUNNING` wird ohne neue Ziehung fortgesetzt. Nach
    `PASS` des Stop-Gate (Prüfplan des Workflow, Lauf nach dem Beginn des Schritts) schließt das
    System den Schritt ab: `RUNNING` → `VALIDATING` → `COMPLETED` (oder mit Abweichung von den
    `dateien` des Schritts `COMPLETED_WITH_WARNINGS`, Ereignis `goose.schritt_abweichung`). Nach
    dem letzten Schritt: Workflow `RUNNING` → `VALIDATING` → `COMPLETED` (mit Warnungen der
    Schritte `COMPLETED_WITH_WARNINGS`). Endet ein Schritt `NOT_VERIFIED`, `FAILED` oder
    `CANCELLED`, geht der Workflow `RUNNING` → `BLOCKED`; ein Mensch entscheidet. Ohne gültigen
    Prüfplan des Workflow für den Arbeitsordner gibt es keinen Zug und keine Änderung.
11. Planänderung (I-V7, `proxy-goose arbeitsplan neu --grund` oder `proxy_plan__request_replan`
    im Schritt-Zug): Freigabe des zuletzt vorgelegten Plans → `CANCELLED`; dann in einer
    Transaktion jeder offene Schritt-Task → `CANCELLED`, Workflow `RUNNING`/`READY` → `BLOCKED` →
    `PLANNING` (aus `BLOCKED` und `NEEDS_REVIEW` direkt → `PLANNING`) und Ereignis
    `goose.planaenderung`. Danach wie Punkt 6 und 7: neue Version mit Vorgänger, erledigte Schritte
    vermerkt, neue Freigabe, neue Start-Ziehung.
12. Abbruch und Fortsetzen (I-V8): `schritt` prüft zuerst, dass die Projektion der Tasks und
    Freigaben den Ereignissen entspricht (sonst kein Zug, keine Änderung). Ein abgebrochener
    Aufruf hinterlässt einen der Zustände aus Punkt 10, die der nächste Aufruf fortsetzt: einen
    angelegten Schritt-Task (wird gezogen), einen Schritt in `RUNNING` (Zug ohne Ziehung, auch nach
    einem bestandenen Gate; abgeschlossen wird nur nach dem Gate des eigenen Zuges) oder
    erledigte Schritte bei offenem Workflow (Abschluss ohne Zug). Kein Schritt wird zweimal
    gezogen oder abgeschlossen.
13. Parallele Stränge (AP 4.I-b, I-V11 bis I-V13, ADR-025): Ein Plan mit `parallel` = K (1 bis
    4, im Hash des Plans, den der Mensch freigibt) lässt bis zu K gezogene, nicht finale
    Schritt-Tasks zugleich zu (Z-8'); ohne das Feld gilt K = 1 und alles wie in Punkt 10 bis 12.
    Mit K > 1 führt `proxy-goose schritt` je Aufruf eine Runde aus: laufende Schritt-Tasks
    (`READY`, `RUNNING`) bekommen ihren Zug ohne neue Ziehung, freie Plätze werden mit Schritten
    gefüllt, deren Abhängigkeiten erledigt sind (Planreihenfolge, Slots und Kontextgröße der
    Modellserver). Jeder Strang arbeitet in einer Arbeitskopie im Ordner des Event Store; nach
    seinem eigenen `PASS` übernimmt das System die Änderungen in den Hauptordner (nur als schneller
    Vorlauf, sonst Auffrischen der Kopie und ein neuer Prüflauf), danach schließt der Schritt wie
    in Punkt 10 ab. Überschneiden sich Änderungen: Konflikt, Schritt-Task `RUNNING` → `BLOCKED`
    und Workflow `RUNNING` → `BLOCKED`, ein Mensch entscheidet. Endet ein Strang `NOT_VERIFIED`,
    `FAILED` oder im Konflikt, wird nichts mehr gezogen; die anderen Stränge der Runde enden
    regulär, danach geht der Workflow `RUNNING` → `BLOCKED`. Eine Planänderung aus einem Strang
    bricht die anderen Züge der Runde ab (Punkt 11). Solange eine begonnene Übernahme nicht beendet
    ist, beginnt kein Zug und wird kein anderer Strang übernommen.

| Nr. | Wächter (alle in einer Transaktion) |
|---|---|
| V-1 | Vorlegen nur durch `Principal::System` |
| V-2 | Workflow in `PLANNING` und ohne Eltern-Task (kein Schritt- oder Prüf-Task) |
| V-3 | Plan gültig (`proxy_plan`), für diesen Task, Hash = SHA-256 der vollständigen kanonischen Form |
| V-4 | Erste Version 1 ohne Vorgänger; sonst Version des letzten Plans + 1 mit seinem Hash als Vorgänger |
| V-5 | Die Freigabe der vorigen Version ist nicht mehr offen oder erteilt |
| V-6 | Kein Schritt-Task offen; jeder erfolgreich abgeschlossene Schritt-Task steht unverändert und vermerkt im Plan; ein Vermerk `erledigt` nennt einen erfolgreich abgeschlossenen Schritt-Task; Ids anderer Schritt-Tasks sind gesperrt |
| S-1 | Start-Ziehung nur durch `Principal::System` |
| S-2, S-3 | Workflow in `AWAITING_APPROVAL`; Freigabe des Workflow, `GRANTED` laut Projektion **und** Ereignissen, Gegenstand = Hash des zuletzt vorgelegten Plans |
| S-4 | Höchstens eine Start-Ziehung je Freigabe |
| Z-1 | Schritt-Ziehung nur durch `Principal::System` |
| Z-2 | Schritt-Task vom System als Kind des Workflow angelegt, nur `CREATED` → `ANALYZING` → `PLANNING` → `AWAITING_APPROVAL`, keine frühere Ziehung |
| Z-3, Z-4 | Freigabe des Workflow erteilt (Projektion und Ereignisse) mit dem Gegenstand des zuletzt vorgelegten Plans |
| Z-5 | Name `<workflow>.schritt-<id>`, der Schritt steht im Plan und ist nicht als erledigt vermerkt |
| Z-6 | Abhängigkeiten des Task = Abhängigkeiten des Schritts im Plan |
| Z-7 | Workflow in `RUNNING` |
| Z-8' | Weniger als K andere gezogene Schritt-Tasks des Workflow sind noch nicht abgeschlossen (K = `parallel` des zuletzt vorgelegten Plans, ohne Feld 1; bei K = 1 wörtlich Z-8: kein anderer gezogener Schritt-Task ist noch nicht abgeschlossen; AP 4.I-b, I-V12) |
| Z-9 | Derselbe Schritt wurde aus dieser Freigabe noch nicht gezogen (aus den Ereignissen) |
| Z-10 | Eine Arbeitsplan-Freigabe geht nie über `transition` nach `READY` oder über `consume_approval`; ein Workflow mit Arbeitsplan und ein Schritt-Task gehen nie mit einer gewöhnlichen Freigabe nach `READY` |
| AB-1 | Schritt-Task → `COMPLETED*` nur mit Nachweis `schritt`: Prüf-Task des Workflow, `COMPLETED*`, gezogen nach dem Beginn des Schritts |
| AB-2 | Workflow mit Arbeitsplan → `COMPLETED*` nur mit Nachweis `arbeitsplan` (Hash des letzten Plans), Freigabe erteilt, alle Schritte erfolgreich; verbraucht die Freigabe |

## Aufgabe ohne Prüfplan (AP 4.K-a, ADR-028)

Für Aufgaben, deren Dateien kein Prüfplan bauen kann (Dokumente, Skripte, Baudateien). Kern:
`crates/proxy-tasks/src/unchecked.rs`; Befehle `proxy-goose aufgabe freigeben --ohne-pruefplan` und
`aufgabe beenden`.

| Nr. | Regel |
|---|---|
| U-1 | Gegenstand der Freigabe ist `ohne-pruefplan:<SHA-256 des Auftrags>`. Nur `request_unchecked_start` fordert sie an, nur durch das System und nur in `AWAITING_APPROVAL`; `request_approval` lehnt den Gegenstand ab |
| U-2 | Nur ein Mensch entscheidet; die Freigabe wird nur durch den Übergang nach `READY` verbraucht, nie als Aktion (`consume_approval`) |
| U-3 | Die Aufgabe hat keinen Eltern-Task, keinen Arbeitsplan und keinen Prüfplan; geprüft beim Anfordern und noch einmal beim Verbrauch |
| U-4 | Eine so gestartete Aufgabe wird nicht `COMPLETED` oder `COMPLETED_WITH_WARNINGS`, gleich mit welchem Nachweis. Wird später ein Prüfplan vorgelegt, freigegeben und bestanden, gilt der Wächter des Prüfplans |
| U-5 | `aufgabe beenden` (ein Mensch) führt über `VALIDATING` nach `NOT_VERIFIED`, mit Nachweis `pruefplan` = `NOT_EXECUTED` und Referenz `ohne-pruefplan:<sha256>` |

Ob eine Aufgabe so gestartet wurde, liest der Kern aus den Ereignissen `approval.requested` und
`approval.consumed`, nicht aus der Projektion. Ein neues Ereignis gibt es nicht.

## Wiederaufnahme und Recovery (AP 4.J-a, ADR-026)

Eine Wiederaufnahme ist kein Zustand: Ein unterbrochener Schritt-Task steht weiter auf `RUNNING`,
der nächste Aufruf von `proxy-goose schritt` setzt ihn in seiner Sitzung fort, ohne zweite Ziehung.
Befund (`goose.wiederaufnahme`) und Hinweis an das Modell ändern keinen Zustand; abgeschlossen wird
nur nach bestandenem Stop-Gate.

Bricht der Prozess während eines Prüflaufs ab, hat der Broker einen Auftrag ohne Ende:

| Übergang des Prüf-Task | Wer | Bedingung |
|---|---|---|
| `RUNNING` → `RECOVERY_REQUIRED` | System | Verlust des Brokers im Lauf (`sandbox.broker_verloren`) oder Abgleich beim nächsten Start |
| `RECOVERY_REQUIRED` → `FAILED` | System, nach der Freigabe eines Menschen | `proxy-goose broker recover`: Broker-Freigabe für genau diesen Befund, erteilt nur mit getippter Bestätigung; der Broker hat den Auftrag abgeschlossen (`sandbox.recover`). Grund `broker run lost; recovered with approval <id>; not repeated` |

Der Auftrag wird nie wiederholt. Der Schritt-Task bleibt `RUNNING`; sein nächster Zug zieht einen
neuen Prüflauf aus dem Prüfplan (ein Lauf mehr verbraucht).

## System-Tasks

Zwei Tasks tragen nur Ereignisse und Freigaben und wechseln nie ihren Zustand (`CREATED`, kein Weg
nach `READY`): `sandbox-broker` (Freigaben für den Broker) und `projektwissen` (Memory-Einträge, AP
4.J-b, ADR-027). `aufgabe anlegen` lehnt die Id `projektwissen` ab.

## Ereignisse

Jede Änderung ist ein Ereignis im Event Store; die Tabellen `tasks`,
`task_deps` und `approvals` sind Projektionen, die im selben Transaktionsschritt
geschrieben werden. `projection_matches_events()` baut die Projektion aus den
Ereignissen neu auf und vergleicht.

| Ereignis | Inhalt |
|---|---|
| `task.created` | Titel, Eltern-Task, Abhängigkeiten, Auslöser |
| `task.transition` | von, nach, Eingabe (Grund, Nachweise, Warnungen, Freigabe-ID), Auslöser |
| `approval.requested` | Freigabe-ID, Gegenstand, Auslöser |
| `approval.decided` | Freigabe-ID, erteilt ja/nein, Entscheider |
| `approval.cancelled` | Freigabe-ID, Auslöser |
| `approval.consumed` | Freigabe-ID, Auslöser |
| `pruefplan.vorgelegt` | SHA-256, `max_laeufe`, `gueltig_bis_ms`, Plan, Auslöser (AP 4.E-1) |
| `approval.drawn` | Freigabe-ID, Eltern-Task, `k`, `max_laeufe`, Plan-Hash, Auslöser, bei einem Schritt `schritt_task` und `schritt_k` (AP 4.K-d, V5); am Prüf-Task (AP 4.E-1) |
| `approval.test_drawn` | Freigabe-ID, Prüf-Task, Haupt-Task, Rezept, `k`, Plan-Hash, SHA-256 des Programms, Auslöser; am Test-Task (AP 4.E-b) |
| `arbeitsplan.vorgelegt` | SHA-256, Version, Vorgänger, Plan (vollständige Form), Auslöser; am Workflow-Task (AP 4.I, I-V3) |
| `approval.plan_drawn` | Freigabe-ID, Workflow, Schritt (leer bei der Start-Ziehung), `k`, Plan-Hash, Auslöser; am gezogenen Task (AP 4.I, I-V3) |
| `sandbox.pruefling_abgelegt` | Plan-Hash, `k`, Rezept, Programmname, SHA-256, Größe; am Prüf-Task (AP 4.E-b) |
| `sandbox.test_ausgabe` | Test-Task, Auftrag, Ende, Exit-Code, Auszug der Ausgabe (Ende, höchstens 4 KiB), SHA-256 der Ausgabe, gekürzt; am Prüf-Task (AP 4.E-b) |
| `policy.decision` | Aktion und Entscheidung der Policy Engine (`crates/proxy-policy`) |
| `goose.datei_geaendert` | Ein erfolgreiches `write` oder `edit` des Modells: `datei` (relativ zum Arbeitsordner), `werkzeug` (AP 4.K-d, V2/V3) |
| `goose.datei_geloescht` | Eine Löschung mit `proxy_files__delete` (ADR-041): `datei` (relativ zum Arbeitsordner), `sha256` und `bytes` der aufgehobenen Kopie (Artefakt des Task), Sitzung und Aufruf |
| `goose.programm_start` | Ein Aufruf von `proxy_verify__start`, der einen Lauf oder, mit `max_starts`, einen Programmstart gezogen hat (ADR-041, ADR-043): `kind` (Prüf-Task), `argumente`, `eingabe_bytes`, `gebaut`, bei einem gestarteten Programm `ende` und `exit_code`, Sitzung und Aufruf; nie der Eingabetext oder die Ausgabe. Kein Nachweis und kein Zustandswechsel |
| `goose.stop_gate` | Entscheidung des Stop-Gate: `ergebnis` (`PASS` mit Nachweisen, seit AP 4.K-d mit `geaendert` und `warnungen`, `NACHFRAGE` bei einem bestandenen Lauf ohne Änderung, `ABGLEICH` mit Nachweisen bei der Frage nach dem Vergleich mit dem Auftrag (ADR-043), `FAIL`, `ANGEHALTEN` mit `ziehung`, `NOT_VERIFIED` mit Grund und Nachweis, auch Grund `kontext_erschoepft` aus AP 4.H H-V5), Sitzung (AP 4.E-a, V-5); bei `FAIL` zusätzlich `diagnosen`: Kopf `FAIL: …` und Bericht wie an das Modell, höchstens 40 Zeilen (AP 4.H, H-V4) |
| `goose.build_ohne_lauf` | Ein Aufruf von `build`, der keinen Prüflauf gezogen hat (Paket 1, MA-02, ADR-033): `art` (`wiederholt` mit `ergebnis` und Prüf-Task `kind`; `abgelehnt` mit `grund`), `zahl` gleicher Aufrufe, `ende` (der Zug endet danach mit `NOT_VERIFIED`), Name des Laufs, seit ADR-043 auch gleiche Aufrufe von `start` (`ergebnis` `START`) und bei beiden `leerlauf` (der wievielte in Folge) und `seit` (Zahl der Änderungen, Läufe, Starts und Entscheidungen des Stop-Gate sowie die Freigabe, an denen die Folge hängt; `ende` heißt hier: das Stop-Gate prüft), `dateistand`, `plan`, Sitzung und Aufruf |
| `goose.werkzeuge` | Werkzeugliste eines Zuges (Paket 1, MA-01, ADR-033): Sitzung, `zugart`, `betriebssystem`, `angeboten`, `weggelassen` (Werkzeug und Grund), SHA-256 der Grundanweisung; nie ihr Text |
| `goose.werkzeug_nicht_angeboten` | Das Modell hat ein Werkzeug aufgerufen, das die Sitzung nicht anbietet (Paket 1, MA-01, ADR-033): `werkzeug` (höchstens 128 Zeichen), Sitzung und Aufruf. Goose führt es nicht aus und fragt den Inspector nicht; darum gibt es keine `policy.decision` |
| `goose.lagemeldung` | Lagemeldung an das Modell (IK-2): `anlass` (`stillstand`, `rundengrenze`), Fingerabdruck, Prüf-Task, Läufe in Folge (AP 4.E-a, V-5) |
| `goose.routing` | Wahl der Stufe für einen Zug: Rolle, Stufe, Profil, Server, `herkunft` (`rule`, `decider`, `default` mit Grund) (AP 4.G, D-G7) |
| `goose.modell_aufruf` | ein Modellaufruf: Profil, Server, Stufe, Slot-Anfrage, Wartezeit und Dauer in ms, Eingabe- und Ausgabe-Tokens, `ergebnis` (`ok`, `fehler`, `abgebrochen`, `kein_slot`), gekürzter Fehlertext; nie ein Schlüssel (AP 4.G, D-G8) |
| `goose.verdichtung` | eine Verdichtung von Goose: Sitzung, Kennung der Zusammenfassung, laufende Nummer `nr` je Task, SHA-256 und Länge der Zusammenfassung (nie ihr Text), Eingabe-Tokens der letzten Anfrage, geänderte Dateien (Pfad mit SHA-256 oder Zustand `fehlt`, `verweigert`, `keine_datei`, `zu_gross`, `nicht_lesbar`; höchstens 50, weitere gezählt), `dateistand`, letzte Entscheidung des Stop-Gate (`folge`, `ergebnis`) (AP 4.H, H-V2) |
| `goose.artefakt` | ein abgelegtes Artefakt eines Task (AP 4.H, H-V6): `sha256`, `bytes`, `zeilen`, `quelle` (Werkzeug), `neu` (Datei in diesem Aufruf geschrieben), `goose` (Sitzung, Aufruf, Werkzeug); nie der Inhalt. Zugleich der Besitznachweis: `proxy_index__artifact` liest nur Artefakte, zu denen der Task ein solches Ereignis hat |
| `goose.kontext` | eine eingespielte Schicht der Context Engine: Sitzung, `anlass` (`verdichtung` mit Kennung der Zusammenfassung und `verdichtung_nr`; `zugbeginn` ohne beides, H-V7), Zeichen, Budget, SHA-256 der Nachricht, je Schicht Art (auch `ausschnitte`, `vertraege`), Zeichen, Budget, SHA-256, Zeilen, ganz gezeigte Zeilen, gekürzt; mit Memory-Einträgen ihre Ids in `wissen` (AP 4.J-b); nie Inhalte oder Pfade (AP 4.H, H-V4, H-V7) |
| `goose.originale` | die ursprünglichen Nachrichten nach einer Verdichtung (AP 4.K-e, E-V5, ADR-031): Sitzung, `anlass` (`verdichtung` mit Kennung der Zusammenfassung und `verdichtung_nr`; `zugbeginn` bei einem zu langen Auftrag), `status` (`vollstaendig` erst nach der Prüfung am gespeicherten Gespräch, sonst `abgelehnt`), `grund` (`zu_gross` mit `bedarf_tokens` und `grenze_tokens`, `original_fehlt`, `hash_abweichung`, `unvollstaendig`), Anzahlen `erwartet`, `selbst`, `von_goose`, `eingefuegt`, `von_goose_ersetzt`, je Nachricht `id`, `kennzeichen` (`notiz`, `sichtbarkeit`), `art`, `sha256`, `zeichen`, `herkunft`, `id_kopie`; nie Inhalte. `abgelehnt` heißt: keine Anfrage an das Modell. Kein Zustandswechsel |
| `goose.zusammenfassung` | ein Bedarf einer Zusammenfassung in der Schicht (AP 4.H, H-V8): Sitzung, Pfad der Datei, ihr SHA-256, Modell `S1` und SHA-256 der Modelldatei, Vorlagenversion, Wortgrenze, `cache_schluessel`, `ergebnis` (`treffer`, `erzeugt`, `fehler` mit Fehlertext, `zu_gross` mit `eingabe_zeichen`), `artefakt` (SHA-256 oder leer), `verworfen` (Artefakte mit falschem Inhalt), Zeichen; bei `erzeugt` ohne Ablage `ablage_fehler`; nie der Text der Datei oder der Zusammenfassung |
| `goose.plan_einreichung` | eine Einreichung im PLAN-Zug (AP 4.I, I-V4): Sitzung, Aufruf, `ergebnis` (`vorgelegt` mit SHA-256, Version, Vorgänger und Freigabe-ID; `ungueltig` mit `versuch`, Fehlerliste mit Ort, `weitere` und bei der Grenze `ende` = `NEEDS_REVIEW`; `abgelehnt` mit Grund), SHA-256 der Eingabe; nie der Plan selbst (der steht in `arbeitsplan.vorgelegt`). Für einen Plan aus `arbeitsplan vorlegen` (I-V5) mit `quelle` = `mensch` und `von` statt der Sitzung |
| `goose.auftrag` | Auftrag eines Workflow-Task aus `aufgabe anlegen` (AP 4.I, I-V5): Text, SHA-256, Zeichen, Name des Menschen; in derselben Transaktion wie `task.created` |
| `goose.planaenderung` | Planänderung (AP 4.I, I-V7): `quelle` (`mensch` mit `von`, `modell` mit `session_id`, `tool_request_id`, `schritt`), `grund`, `version`, `sha256`, `freigabe`, `freigabe_vorher`, `abgebrochen` (Schritt-Tasks), `vorher` (Zustand des Workflow), `nachgeholt`; in derselben Transaktion wie die Abbrüche und die Rückführung nach `PLANNING` |
| `goose.schritt_abweichung` | Ein Schritt-Task hat beim Abschluss Dateien außerhalb der `dateien` seines Schritts geschrieben (AP 4.I, I-V6, D-I6): `schritt`, `dateien` (relativ zum Arbeitsordner), `erwartet`, `session_id`; in derselben Transaktion wie der Abschluss mit Warnung |
| `goose.arbeitsplan_ruecknahme` | Ablehnung oder Rücknahme der Freigabe des zuletzt vorgelegten Plans durch einen Menschen (AP 4.I, I-V5): `art` (`abgelehnt`, `zurueckgezogen`), SHA-256, Version, Freigabe-ID, Name, Grund, `nachgeholt`; in derselben Transaktion wie die Rückführung nach `PLANNING` |
| `goose.strang` | Arbeitskopie eines Schritt-Task (AP 4.I-b, I-V11): `art` `anlegen` (Ordner der Kopie, logischer Ordner, SHA-256 der Basis als Artefakt, Dateien, Bytes, ausgelassene Dateien ohne Leseerlaubnis, Sitzung; in derselben Transaktion wie die Verknüpfung der Sitzung), `auffrischung` (neue Basis, Nummer, Dateien, Sitzung) oder `entfernt` (Ordner) |
| `goose.uebernahme` | Übernahme einer Arbeitskopie in den Hauptordner (AP 4.I-b, I-V11): `art` `beginn` (je Datei Pfad und SHA-256 vorher und nachher, Nachweise, Basis, Sitzung; vor dem ersten Schreiben), `ende` (Zahl der Dateien, Dateistand je Rezept, Sitzung) oder `konflikt` (Dateien, Grund, Sitzung; mit `BLOCKED` von Schritt und Workflow) |
| `goose.zug` | Beginn und Ende eines Zuges von Goose am Task (AP 4.J-a, J-V1): `phase` `beginn` (`session_id`, `zugart` `ausfuehrung`, `plan` oder `schritt`, `stufe`, seit AP 4.K-e `nachricht` = ID, `art`, `sha256` und `zeichen` der Nachricht an das Modell, nie ihr Text; bevor das Modell handeln kann) oder `ende` (`session_id`, `zugart`, `ausgang` `gate_pass`, `gate_fail`, `ohne_gate`, `grenze`, `fehler`, `planaenderung` oder `abgebrochen`, `tor` = letzte Entscheidung des Stop-Gate im Zug oder `null`; ab J-V2 auch `dateien` = je geschriebene Datei Pfad und SHA-256 oder `fehlt`, `verweigert`, `keine_datei`, dazu `dateistand` und `weitere_dateien`; ab AP 4.K-a `frist: true`, wenn `--frist-s` den Zug beendet hat, dann `ausgang` `abgebrochen`). Ein Beginn ohne folgendes Ende derselben Sitzung heißt: der Zug wurde unterbrochen. Kein Zustandswechsel |
| `goose.wiederaufnahme` | Befund vor der Fortsetzung einer Sitzung (AP 4.J-a, J-V2), nur wenn es etwas zu melden gibt: `session_id`, `unterbrochen`, `zug_beginn` (Seq), `ausgang` des letzten Zuges, `offene_aufrufe` (Werkzeug, Pfad aus der Entscheidung der Richtlinie, `entscheidung` `erlaubt`, `abgelehnt` oder `keine`), `dateien` (Pfad, Zustand; ohne verbotene Dateien), `abweichungen` gegen das Ende des letzten regulär beendeten Zuges (Pfad, `vorher`, `jetzt`, `herkunft` `unterbrochener_zug` oder `aussen`), `tor`. Nie Inhalte oder Argumente. Kein Zustandswechsel |
| `goose.wissen` | Memory-Eintrag oder Rückzug am System-Task `projektwissen` (AP 4.J-b, ADR-027): `art` `eintrag` (`nr`, Eintrags-Hash `sha256`, `eintrag` mit Titel, SHA-256 und Zeichen des Textes, Nachweis, Dateien mit SHA-256, Arbeitsordner, Projekt; `freigabe` bei einem Menschen) oder `rueckzug` (Eintrag, Name, Grund); nie der Text. Ein Systemeintrag entsteht in derselben Transaktion wie der Abschluss des Workflow, der eines Menschen in der, die seine Freigabe verbraucht |

## Schreiben außerhalb des Projekts (Schritt 6b, ADR-038)

Code: `crates/proxy-tasks/src/write_access.rs`. Gegenstand `schreibzugriff:<sha256>`; der Hash bindet Auftrag, Aktion
`write`, Art (Ordner oder Datei) und Pfad.

1. Nur das System fragt an (`request_write_access`), nur an einem Auftrag der obersten Ebene, höchstens fünfmal. Für
   denselben Ordner entsteht keine zweite Anfrage. `request_approval` mit diesem Gegenstand ist gesperrt.
2. Ein Mensch entscheidet wie bei jeder Freigabe (`decide`). Sie führt nie nach `READY` und wird nicht verbraucht: Sie gilt
   bis zum Ende des Auftrags.
3. Zustände ändern sich dadurch nicht. Der Schritt bleibt `RUNNING`, bis der Mensch geantwortet hat und der nächste Zug
   läuft.
