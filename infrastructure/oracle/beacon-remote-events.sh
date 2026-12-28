#!/usr/bin/env bash
# What happened, step by step, oldest first (ADR 0089). Run on the server: beacon-remote-events.sh [minutes] [visit]
# Without a visit it lists the visits of that time; with one, every step of it.
set -euo pipefail
minutes="${1:-60}"
visit="${2:-}"
[[ "$minutes" =~ ^[0-9]{1,5}$ && "$visit" =~ ^([a-z0-9]{12})?$ ]] || { echo "Usage: $0 [minutes] [visit]" >&2; exit 2; }
if [ -z "$visit" ]; then
  query="SELECT visit, to_char(min(at),'MM-DD HH24:MI:SS') AS first, to_char(max(at),'HH24:MI:SS') AS last, sum(times) AS events,
         count(*) FILTER (WHERE name='connection ended') AS ended
         FROM event_log WHERE at>now()-interval '$minutes minutes' GROUP BY visit ORDER BY max(at)"
else
  query="SELECT to_char(at,'HH24:MI:SS.MS') AS at, times, name, detail
         FROM event_log WHERE visit='$visit' AND at>now()-interval '$minutes minutes' ORDER BY at,id"
fi
sudo docker exec -i beacon-remote-postgres-1 sh -c \
  'psql -U "$POSTGRES_USER" -d beacon_remote -X -P pager=off' <<SQL
BEGIN READ ONLY;
$query;
COMMIT;
SQL
