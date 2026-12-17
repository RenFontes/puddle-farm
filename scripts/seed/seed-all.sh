#!/usr/bin/env bash
# Seed players, ratings, and games. Statistics are read directly from PostgreSQL.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
N="${1:-200}"
GAME_COUNT="${2:-2000}"
VANQ_GAME_COUNT="${3:-200}"

bash "$SCRIPT_DIR/seed-players.sh" "$N"
bash "$SCRIPT_DIR/seed-games.sh" "$GAME_COUNT" "$VANQ_GAME_COUNT"
