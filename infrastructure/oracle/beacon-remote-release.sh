#!/bin/bash
# Puts a staged release live without stopping the site. Run it on the server, apart from the connection to it:
#   setsid nohup bash beacon-remote-release.sh <commit> > ~/release.log 2>&1 < /dev/null &
#
# The new website starts beside the old one. The new backend starts beside the old one and stands by: only one may serve
# the database. When the old one stops, the new one takes over at once, and the website holds requests meanwhile.
# Connections to computers go through the backend and end, so this waits for a moment without any (docs/deployment.md).
#
#   --anyway       go on although somebody is connected
#   BASE, CONFIG, PROJECT, SITE_URL   for a rehearsal elsewhere
set -u
NEW=${1:?commit}
ANYWAY=${2:-}
BASE=${BASE:-/opt/beacon-remote}
CONFIG=${CONFIG:-/etc/beacon-remote}
PROJECT=${PROJECT:-beacon-remote}
SITE_URL=${SITE_URL:-https://remote.builtbysai.com}
docker() { if [ "$(id -u)" = 0 ]; then command docker "$@"; else sudo docker "$@"; fi; }
as_root() { if [ "$(id -u)" = 0 ]; then "$@"; else sudo "$@"; fi; }
stop_here() { echo "NOT RELEASED: $1"; exit 1; }

OLD=$(as_root cat "$BASE/DEPLOYED_RELEASE")
R=$BASE/releases/$NEW
[[ $NEW =~ ^[0-9a-f]{40}$ ]] && [ "$NEW" != "$OLD" ] || stop_here "$NEW is not a new full commit"
[ "$(as_root cat "$R/SOURCE_REVISION")" = "$NEW" ] || stop_here "$R is not that commit"
compose() {
  docker compose --project-name "$PROJECT" --project-directory "$R/infrastructure/oracle" --profile operations \
    --env-file "$CONFIG/production.env" -f "$R/infrastructure/oracle/compose.yaml" \
    -f "$CONFIG/production-media.override.yaml" -f "$CONFIG/runtime-data-services-image.override.yaml" \
    -f "$R/compose.release-images.json" "$@" </dev/null
}
running() { docker ps -q --no-trunc --filter "label=com.docker.compose.project=$PROJECT" --filter "label=com.docker.compose.service=$1" --filter "label=com.docker.compose.oneoff=False"; }
ask() { docker exec -i "$(running postgres)" sh -c 'psql -q -U "$POSTGRES_USER" -d beacon_remote -At' <<<"$1"; }

for service in backend web backup; do
  docker image inspect "beacon-remote-$service:$NEW" >/dev/null 2>&1 || stop_here "no image of $service"
  docker tag "beacon-remote-$service:$OLD" "beacon-remote-$service:rollback-${OLD:0:8}" || stop_here "no image of the old $service"
done
old_backend=$(running backend)
old_web=$(running web)
[[ $old_backend =~ ^[0-9a-f]{64}$ && $old_web =~ ^[0-9a-f]{64}$ ]] || stop_here "expected one backend and one website"
stuck=$(ask "select count(*) from pg_stat_activity where datname=current_database() and backend_type='client backend' and state<>'idle' and now()-xact_start>interval '1 minute'")
[ "$stuck" = 0 ] || stop_here "stuck database questions: $stuck"
nobody() {
  local open
  open=$(ask "select (select count(*) from view_sessions where status in ('requested','connecting','active') and (expires_at is null or expires_at>now()))+(select count(*) from signin_leases where expires_at>now() and ended_at is null)+(select count(*) from enrollments where claimed_at is null and cancelled_at is null and expires_at>now())")
  [ "$open" = 0 ] || [ "$ANYWAY" = --anyway ] || stop_here "somebody is connected or pairing: ${open:-no answer}"
}
nobody

# The old server keeps answering during both. Migrations only add (apps/backend/test/migrations.test.ts).
out=$(compose run --rm --no-deps migrate 2>&1) || { echo "$out" | tail -5; stop_here migrate; }
echo "migrate: $(echo "$out" | tail -1)"
out=$(compose run --rm --no-deps verify 2>&1) || { echo "$out" | tail -5; stop_here verify; }
echo "verify: $(echo "$out" | tail -1)"

# Asks the site ten times a second until the end, the way a visitor would.
watch=$(mktemp -d)
(while [ ! -e "$watch/stop" ]; do
  curl -s -m 25 -o /dev/null -w '%{http_code} %{time_total}\n' "$SITE_URL/ready" >>"$watch/answers"
  sleep 0.1
done) &
watcher=$!

undo() {
  echo "FAILED at $1: the old version again"
  for service in backend web; do
    old=old_$service
    for id in $(running "$service"); do
      [ "$id" = "${!old}" ] || docker rm -f "$id" >/dev/null
    done
    docker start "${!old}" >/dev/null
  done
  touch "$watch/stop"
  exit 1
}
newest() { running "$1" | grep -v "$2"; }

compose up -d --no-deps --no-recreate --scale web=2 web >/dev/null 2>&1 || undo web
new_web=$(newest web "$old_web")
[ -n "$new_web" ] || undo web
for _ in $(seq 50); do docker exec "$new_web" wget -q -O /dev/null http://127.0.0.1:8080/ 2>/dev/null && break; sleep 0.2; done
docker exec "$new_web" wget -q -O /dev/null http://127.0.0.1:8080/health 2>/dev/null || undo "the new website"
docker stop -t 15 "$old_web" >/dev/null

compose up -d --no-deps --no-recreate --scale backend=2 backend >/dev/null 2>&1 || undo backend
new_backend=$(newest backend "$old_backend")
[ -n "$new_backend" ] || undo backend
for _ in $(seq 150); do docker logs "$new_backend" 2>&1 | grep -q "standing by" && break; sleep 0.2; done
docker logs "$new_backend" 2>&1 | grep -q "standing by" || undo "the new backend"
nobody_now=$(nobody) || { echo "$nobody_now"; undo "the last look at connections"; }
docker stop -t 20 "$old_backend" >/dev/null
ok=
limit=$((SECONDS + 20))
while [ "$SECONDS" -lt "$limit" ]; do
  [ "$(curl -s -m 3 -o /dev/null -w '%{http_code}' "$SITE_URL/ready")" = 200 ] && ok=1 && break
  sleep 0.2
done
[ -n "$ok" ] || undo ready
sleep 5
touch "$watch/stop"
wait "$watcher"
awk '{ n++; if ($1 != 200) bad++; if ($2 > most) most = $2 } END { printf "site: %d questions, %d not answered, longest wait %.2f s\n", n, bad, most }' "$watch/answers"
rm -r "$watch"

as_root ln -sfn "$R" "$BASE/current.new" && as_root mv -T "$BASE/current.new" "$BASE/current"
echo "$NEW" | as_root tee "$BASE/DEPLOYED_RELEASE" >/dev/null
docker rm "$old_backend" "$old_web" >/dev/null
echo "backend errors: $(docker logs "$new_backend" 2>&1 | grep -cE '"level":(50|60)')"
echo "LIVE: $NEW; back: images rollback-${OLD:0:8}"
