# shellcheck shell=bash
# Gemeinsame Funktionen für llama-server (llama.cpp e21cdc1) in k1_lauf.sh und k1_vorpruefung.sh.
# Wird mit `source` eingebunden. Getestet in crates/proxy-bench/tests/ablauf_skripte.rs.

# k1_server_args_pruefen <argument…>: prüft die zusätzlichen Serverargumente (K1_SERVER_ARGS in
# k1_lauf.sh, server_args der Konfiguration in k1_vorpruefung.sh). Exit 0, wenn alle erlaubt sind;
# sonst eine Meldung auf stdout und Exit 1. Abgelehnt werden, auch in der Form --name=wert
# (Optionsnamen nach common/arg.cpp):
#   1. was das aufrufende Skript selbst setzt: Modell, Adresse, Port, Alias, Kontext, Slots, Seed,
#      API-Schlüssel;
#   2. Werkzeuge und Weboberfläche des Servers: --tools (u. a. exec_shell_command, write_file),
#      --webui, --webui-mcp-proxy (das Skript setzt --no-webui);
#   3. Downloads und Modellordner: -hf/-hfr/--hf-repo und die übrigen --hf-*-Optionen,
#      -mu/--model-url, -dr/--docker-repo, -mmu/--mmproj-url, --models-dir, --models-preset.
# Erlaubt bleiben z. B. Sampling und GPU-Aufteilung.
k1_server_args_pruefen() {
    local a name
    for a in "$@"; do
        name=${a%%=*}
        case "$name" in
            -m|--model|--host|--port|--alias|-c|--ctx-size|-np|--parallel|-s|--seed|--api-key*)
                echo "$a setzt das Skript selbst"; return 1;;
            --tools|--webui|--webui-mcp-proxy)
                echo "$a nicht erlaubt (Werkzeuge oder Weboberfläche des Servers)"; return 1;;
            -hf|-hfr|--hf-repo|-hfd|-hfrd|--hf-repo-draft|-hff|--hf-file|-hfv|-hfrv|--hf-repo-v|\
            -hffv|--hf-file-v|-hft|--hf-token|-mu|--model-url|-dr|--docker-repo|-mmu|--mmproj-url|\
            --models-dir|--models-preset)
                echo "$a nicht erlaubt (Download oder Modellordner)"; return 1;;
        esac
    done
    return 0
}

# k1_server_tokens <server.log>: gibt „<ein> <aus>“ aus, ohne Anfrage im Log nichts.
#   ein = Summe der Promptlängen aller verarbeiteten Anfragen („task N | new prompt, …
#         task.n_tokens = M“; mit dem Teil aus dem Cache, so zählt auch Goose). Anfragen, die der
#         Server mit „send_error: task id = N“ ablehnt (z. B. Prompt länger als der Kontext), zählen
#         nicht: Er hat sie nicht verarbeitet, und Goose zählt sie auch nicht.
#   aus = Summe der erzeugten Token („eval time = … ms / N tokens“, nicht „prompt eval time“).
# Unabhängig davon, ob Goose am Ende das Ereignis `complete` meldet; das fehlt bei Fehlerende und
# im abgebrochenen ersten Teil der Gruppe E.
k1_server_tokens() {
    awk '/ task [0-9]+ \| new prompt, .*task\.n_tokens = [0-9]+/ {
            t = $0; sub(/.* task /, "", t); sub(/ .*/, "", t)
            n_tok = $0; sub(/.*task\.n_tokens = /, "", n_tok)
            ein[t] += n_tok; n++; next}
        /send_error: task id = [0-9]+/ {
            t = $0; sub(/.*send_error: task id = /, "", t); sub(/[^0-9].*/, "", t)
            abgelehnt[t] = 1; next}
        /prompt eval time =/ {next}
        /eval time = *[0-9.]+ ms \/ *[0-9]+ tokens/ {
            sub(/.*eval time = *[0-9.]+ ms \/ */, ""); aus += $1}
        END {
            if (n == 0) exit
            s = 0
            for (t in ein) if (!(t in abgelehnt)) s += ein[t]
            printf "%.0f %.0f\n", s, aus}' "$1"
}
