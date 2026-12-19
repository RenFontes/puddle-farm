#!/usr/bin/env bash
set -euo pipefail

LOGIN_LOG="/home/steam/.steam/debian-installation/logs/steamui_login.txt"
TOKEN_FILE="/home/steam/puddle-puller/token.txt"
PULLER_DIR="/home/steam/puddle-puller"

log() {
    logger -t puddle-token-renew "$*"
    echo "$*"
}

send_failure_alert() {
    local message="$1"
    log "ERROR: $message"
    if [ -f /root/puddle-farm/.env ]; then
        set -a
        # shellcheck disable=SC1091
        . /root/puddle-farm/.env
        set +a
    fi
    if [ -n "${ALERT_EMAIL_TO:-}" ] && [ -x "${ALERT_MAILER:-/usr/bin/msmtp}" ]; then
        printf 'Subject: [Puddle Farm] GGST token renewal failed\n\n%s\n' "$message" \
            | "${ALERT_MAILER:-/usr/bin/msmtp}" --timeout=20 -- "$ALERT_EMAIL_TO" >/dev/null 2>&1 || true
    fi
}

fail() {
    send_failure_alert "$1"
    exit 1
}

if [ ! -f "$PULLER_DIR/.env" ]; then
    fail "Missing $PULLER_DIR/.env"
fi

started_steam=0
puller_was_active=0
cleanup() {
    if [ "$started_steam" -eq 1 ]; then
        systemctl stop steam-client >/dev/null 2>&1 || true
    fi
    if [ "$puller_was_active" -eq 1 ]; then
        systemctl start puddle-farm-pull >/dev/null 2>&1 || true
    fi
}
trap cleanup EXIT

if ! systemctl is-active --quiet steam-client; then
    before_lines=0
    if [ -f "$LOGIN_LOG" ]; then
        before_lines=$(wc -l < "$LOGIN_LOG")
    fi
    log "Starting Steam client for token renewal"
    systemctl start steam-client
    started_steam=1

    logged_in=0
    for _ in $(seq 1 60); do
        current_lines=0
        if [ -f "$LOGIN_LOG" ]; then
            current_lines=$(wc -l < "$LOGIN_LOG")
        fi
        if [ "$current_lines" -gt "$before_lines" ] \
            && tail -n +"$((before_lines + 1))" "$LOGIN_LOG" | grep -q "SetLoginState: Success"; then
            logged_in=1
            break
        fi
        sleep 2
    done
    if [ "$logged_in" -ne 1 ]; then
        fail "Steam did not complete login within 120 seconds"
    fi
    log "Steam login completed"
fi

before_mtime=0
if [ -f "$TOKEN_FILE" ]; then
    before_mtime=$(stat -c %Y "$TOKEN_FILE")
fi

if systemctl is-active --quiet puddle-farm-pull; then
    puller_was_active=1
    log "Stopping puller for token swap"
    systemctl stop puddle-farm-pull
fi

log "Refreshing GGST API token"
if ! runuser -u steam -- env \
    HOME=/home/steam \
    USER=steam \
    DISPLAY=:99 \
    LD_PRELOAD="$PULLER_DIR/libsteam_api.so" \
    bash -c "cd '$PULLER_DIR' && exec ./puddle-farm refresh-token"; then
    fail "puddle-farm refresh-token failed"
fi

if [ ! -s "$TOKEN_FILE" ]; then
    fail "token.txt is missing or empty after refresh"
fi
after_mtime=$(stat -c %Y "$TOKEN_FILE")
if [ "$after_mtime" -le "$before_mtime" ]; then
    fail "token.txt was not updated by refresh-token"
fi
log "GGST API token renewed successfully"
