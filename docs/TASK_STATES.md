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
| → `READY` (aus jedem Zustand) | Eine Freigabe desselben Tasks im Status `GRANTED`; sie wird im selben Schritt `CONSUMED`. Gilt auch für `BLOCKED`, `NEEDS_REVIEW` und `RECOVERY_REQUIRED` → `READY`, damit ein Umweg die Freigabe nicht umgeht |

Nur `VALIDATING` führt in einen abgeschlossenen Zustand. `NOT_VERIFIED`,
`FAILED`, `BLOCKED` und `NEEDS_REVIEW` erreichen `COMPLETED` nie direkt.

## Freigaben

Status: `PENDING` → `GRANTED` | `DENIED`; `PENDING`/`GRANTED` → `CANCELLED`;
`GRANTED` → `CONSUMED` (nur durch einen Übergang nach `READY`).

Nur `Principal::User` darf eine Freigabe entscheiden. Agenten (LLM-Rollen) und
das System selbst werden mit `NotAuthorized` abgewiesen, auch ein Agent, der
sich `user` nennt. Eine verbrauchte, abgelehnte oder zurückgezogene Freigabe
kann nicht wiederverwendet werden.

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
| `policy.decision` | Aktion und Entscheidung der Policy Engine (`crates/proxy-policy`) |
