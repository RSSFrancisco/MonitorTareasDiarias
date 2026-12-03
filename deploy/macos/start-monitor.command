#!/bin/bash
set -euo pipefail
umask 077

app=/Applications/MonitorTareasDiarias.app
if [[ ! -x "$app/Contents/Helpers/monitor-service" ]]; then
    app="$HOME/Applications/MonitorTareasDiarias.app"
fi
service="$app/Contents/Helpers/monitor-service"
if [[ ! -x "$service" ]]; then
    printf 'Copia MonitorTareasDiarias.app a Aplicaciones antes de usar este lanzador.\n' >&2
    exit 1
fi

data_dir="$HOME/Library/Application Support/MonitorTareasDiarias"
if [[ ! -f "$data_dir/private/monitor.sqlite3" ]]; then
    "$service" init "$data_dir"
fi

"$service" run "$data_dir" &
service_pid=$!
trap 'kill "$service_pid" 2>/dev/null || true; wait "$service_pid" 2>/dev/null || true' EXIT
trap 'exit 130' INT
trap 'exit 143' HUP TERM

# Abre el escritorio cuando el proceso que acabamos de iniciar ya acepta conexiones.
for ((attempt = 0; attempt < 40; attempt++)); do
    if ! kill -0 "$service_pid" 2>/dev/null; then
        printf 'El servicio local terminó antes de abrir el monitor.\n' >&2
        exit 1
    fi
    if /usr/sbin/lsof -nP -a -p "$service_pid" -iTCP:47638 -sTCP:LISTEN >/dev/null 2>&1; then
        printf 'El servicio se detendrá cuando cierres MonitorTareasDiarias.\n'
        /usr/bin/open -n -W -a "$app" --args "$data_dir"
        exit
    fi
    sleep 0.25
done

printf 'El servicio local no abrió el puerto 47638. Revisa el mensaje de la terminal.\n' >&2
exit 1
