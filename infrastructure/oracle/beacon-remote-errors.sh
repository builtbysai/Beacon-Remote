#!/usr/bin/env bash
# What failed lately, newest first (ADR 0085). Run on the server: beacon-remote-errors.sh [days]
# The text comes from outside: control characters were removed when it was stored.
set -euo pipefail
days="${1:-7}"
[[ "$days" =~ ^[0-9]{1,3}$ ]] || { echo "Usage: $0 [days]" >&2; exit 2; }
sudo docker exec -i beacon-remote-postgres-1 sh -c \
  'psql -U "$POSTGRES_USER" -d beacon_remote -X -P pager=off' <<SQL
BEGIN READ ONLY;
SELECT to_char(last_at,'MM-DD HH24:MI') AS last, times, source, kind, left(build,8) AS build, message,
       split_part(place,E'\n',1) AS place
FROM error_reports WHERE last_at>now()-interval '$days days'
ORDER BY kind='ended', last_at DESC LIMIT 100;
COMMIT;
SQL
