#!/bin/sh
# Writes a backup of the running Compose deployment and deletes old ones.
#   scripts/backup.sh [number of backups to keep, default 14]
# Rotation runs inside the CMS container as the owner of the snapshots.
# For cron: 0 3 * * * /path/to/signox/scripts/backup.sh
set -eu
cd "$(dirname "$0")/.."
keep=${1:-14}
case $keep in '' | *[!0-9]* | 0*) echo "The number of backups must be at least 1." >&2; exit 1 ;; esac
name=signox-$(date -u +%Y%m%d-%H%M%S)
docker compose exec -T cms /signox-server backup "/backups/$name" --keep "$keep"
