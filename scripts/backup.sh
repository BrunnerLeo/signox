#!/bin/sh
# Writes a backup of the running Compose deployment and deletes old ones.
#   scripts/backup.sh [number of backups to keep, default 14]
# For cron: 0 3 * * * /path/to/signox/scripts/backup.sh
set -eu
cd "$(dirname "$0")/.."
keep=${1:-14}
case $keep in '' | *[!0-9]* | 0) echo "The number of backups must be at least 1." >&2; exit 1 ;; esac
name=signox-$(date -u +%Y%m%d-%H%M%S)
docker compose exec -T cms /signox-server backup "/backups/$name"
dir=$(docker compose config --format json | sed -n 's/^ *"source": "\(.*\)",$/\1/p' | grep -v '^data$' | head -1)
# Only directories that this script names are candidates.
find "$dir" -mindepth 1 -maxdepth 1 -type d -name 'signox-????????-??????' | sort -r | tail -n +$((keep + 1)) |
    while IFS= read -r old; do rm -rf -- "$old"; done
