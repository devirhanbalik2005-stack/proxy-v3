#!/usr/bin/env bash
# Waehlt die Pruefstufe fuer den laufenden CI-Lauf (Windows First, ADR-034)
#
#   waehlen.sh <arbeitsordner>
#
# Umgebung aus ci.yml: EREIGNIS (push, pull_request, workflow_dispatch), UMFANG (nur von Hand),
# PR_BASIS (nur pull_request), LAUF (eigene Laufnummer), GH_TOKEN; dazu GITHUB_REPOSITORY,
# GITHUB_OUTPUT und GITHUB_STEP_SUMMARY.
#
# Laesst sich nicht feststellen, was sich geaendert hat, laeuft die Stufe "messpaket".
set -euo pipefail

arbeit=${1:?arbeitsordner fehlt}
hier=$(cd "$(dirname "$0")" && pwd)
gruen=$arbeit/gruen.txt dateien=$arbeit/dateien.txt wahl=$arbeit/wahl.txt
: > "$gruen"; : > "$dateien"

umfang=automatisch
if [ "$EREIGNIS" = workflow_dispatch ]; then umfang=${UMFANG:-vollstaendig}; fi

grund="von Hand gewaehlt: $umfang"
if [ "$umfang" = automatisch ]; then
  if [ "$EREIGNIS" = pull_request ]; then
    printf '%s\n' "$PR_BASIS" > "$gruen"
  else
    # Nur eigene Laeufe: Ein Pull Request aus einem Fork darf keinen Stand als geprueft melden.
    gh api "repos/$GITHUB_REPOSITORY/actions/workflows/ci.yml/runs?status=success&per_page=100" \
      --jq ".workflow_runs[] | select((.event == \"push\" or .event == \"workflow_dispatch\")
            and .head_repository.full_name == \"$GITHUB_REPOSITORY\" and .id != $LAUF) | .head_sha" \
      > "$gruen" || { echo "Laufliste nicht lesbar" >&2; : > "$gruen"; }
  fi
  if bash "$hier/aenderungen.sh" "$gruen" > "$dateien" 2> "$arbeit/basis.txt"; then
    grund="$(cat "$arbeit/basis.txt"), $(wc -l < "$dateien") Dateien"
  else
    cat "$arbeit/basis.txt" >&2
    umfang=messpaket grund="Aenderungen nicht feststellbar, deshalb mehr Pruefungen"
  fi
fi

bash "$hier/stufe.sh" "$umfang" < "$dateien" > "$wahl"
cat "$wahl" >> "$GITHUB_OUTPUT"
{
  echo "### Pruefstufe: $(sed -n 's/^stufe=//p' "$wahl")"
  echo
  echo "$grund"
  echo
  echo '```'
  cat "$wahl"
  if [ -s "$dateien" ]; then echo; head -n 50 "$dateien"; fi
  echo '```'
} | tee -a "$GITHUB_STEP_SUMMARY"
