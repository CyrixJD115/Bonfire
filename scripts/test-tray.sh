#!/usr/bin/env bash
# Linux smoke test. Run in a private session with xvfb-run -a dbus-run-session.
set -euo pipefail
work=$(mktemp -d)
export BONFIRE_HOME="$work/demo"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_CACHE_HOME="$work/cache"
export WEBKIT_DISABLE_DMABUF_RENDERER=1
target/debug/examples/demo "$BONFIRE_HOME"
"${1:-app/src-tauri/target/release/bonfire-desktop}" --panel &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; rm -rf "$work"' EXIT
bus=(busctl --address="$DBUS_SESSION_BUS_ADDRESS" --no-pager --no-legend)
for i in {1..60}; do
    kill -0 "$pid"
    # GTK and the single-instance plugin may use separate bus connections.
    for dest in $("${bus[@]}" list | awk -v pid="$pid" '$2 == pid && $1 ~ /^:/ {print $1}'); do
        menu=$("${bus[@]}" tree --list "$dest" | grep -m1 '/Menu$' || true)
        if [[ -n "$menu" ]]; then
            call=(gdbus call --session --dest "$dest" --object-path "$menu" --method)
            layout=$("${call[@]}" com.canonical.dbusmenu.GetLayout -- 0 -1 '[]')
            if [[ "$layout" == *"sync issue"* ]]; then break 2; fi
        fi
    done
    sleep 1
done
echo "${layout:-No Bonfire menu}"
[[ "$layout" == *"Notifications"* && "$layout" == *"sync issue"* ]]
pause=$(printf '%s\n' "$layout" | grep -oE "\([0-9]+, [^}]*Pause automatic backups" | grep -oE '^\([0-9]+' | tr -d '(')
url=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["url"])' "$BONFIRE_HOME/data/runtime.json")
curl -fsS "$url/notifications?panel=1" | grep -q '<html'
for state in true false; do
    "${call[@]}" com.canonical.dbusmenu.Event -- "$pause" clicked '<0>' 0
    for i in {1..30}; do
        if curl -fsS "$url/api/v1/status" | grep -q "\"paused\":$state"; then break; fi
        sleep 0.2
    done
    curl -fsS "$url/api/v1/status" | grep -q "\"paused\":$state"
done

# Confirm the native badge follows the shared read position without hiding a conflict.
for i in {1..30}; do
    layout=$("${call[@]}" com.canonical.dbusmenu.GetLayout -- 0 -1 '[]')
    if [[ "$layout" == *"unread"* ]]; then break; fi
    sleep 0.2
done
[[ "$layout" == *"unread"* ]]
inbox="$url/api/v1/notifications"
through=$(curl -fsS "$inbox" | python3 -c 'import sys,json; print(json.load(sys.stdin)["events"][0]["id"])')
curl -fsS -X PUT -H 'x-bonfire: 1' -H 'Content-Type: application/json' -d "{\"through\":$through}" "$inbox"
for i in {1..30}; do
    layout=$("${call[@]}" com.canonical.dbusmenu.GetLayout -- 0 -1 '[]')
    if [[ "$layout" != *"unread"* ]]; then break; fi
    sleep 0.2
done
[[ "$layout" != *"unread"* && "$layout" == *"sync issue"* ]]
