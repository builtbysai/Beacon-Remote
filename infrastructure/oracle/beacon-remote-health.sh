#!/bin/bash
# Beacon Remote health check: run every five minutes by beacon-remote-health.timer.
#
# Checks the site, the four containers, stuck database questions, disk space, the TLS certificate, the last database backup and relay quota
# pressure. Everything that fails together is one incident with one email: sent once a check has failed twice in a row (so
# a deploy restart is not an alert), again as soon as another check joins, once a day while it lasts, and once when every
# check passes again. An email that could not be sent is tried again on the next run. Mail goes through the same Resend key the backend uses
# (RESEND_API_KEY, MAIL_FROM in production-media.env) to the address in /etc/beacon-remote/alert-to.
#
#   HEALTH_DRY_RUN=1          print results and what would be mailed; send nothing, keep no state
#   HEALTH_FORCE_FAIL=<name>  report that check as failing (to test the mail path end to end)
#   HEALTH_SIMULATE="<names>"  check nothing: only these fail ("none" for no failure). Needs HEALTH_STATE_DIR.
#   HEALTH_STATE_DIR=<dir>    keep state there instead
#   HEALTH_OUTBOX=<dir>       write each email there instead of sending it
#   HEALTH_NOW=<seconds>      pretend it is this time
set -u
ENV_FILE=/etc/beacon-remote/production-media.env
TO_FILE=/etc/beacon-remote/alert-to
STATE_DIR=${HEALTH_STATE_DIR:-/var/lib/beacon-remote-health}
OUTBOX=${HEALTH_OUTBOX:-}
SIMULATE=${HEALTH_SIMULATE:-}
PYTHON=${HEALTH_PYTHON:-python3}
SITE=remote.builtbysai.com
REPEAT_SECONDS=86400
DISK_LIMIT=85
CERT_DAYS=14
BACKUP_HOURS=36
DRY=${HEALTH_DRY_RUN:-0}
FORCE=${HEALTH_FORCE_FAIL:-}

if [ -n "$SIMULATE" ] && [ -z "${HEALTH_STATE_DIR:-}" ]; then
  echo "HEALTH_SIMULATE needs its own HEALTH_STATE_DIR" >&2
  exit 2
fi

declare -A problem   # name -> message, only for failing checks
declare -a names

check() { # name, message if failing, command...
  local name=$1 message=$2
  shift 2
  names+=("$name")
  if [ -n "$SIMULATE" ]; then
    case " $SIMULATE " in *" $name "*) problem[$name]=$message ;; esac
    return
  fi
  if [ "$FORCE" = "$name" ] || ! "$@" >/dev/null 2>&1; then problem[$name]=$message; fi
}

container_ok() {
  local state
  state=$(docker inspect -f '{{.State.Running}} {{if .State.Health}}{{.State.Health.Status}}{{end}}' "$1" 2>/dev/null) || return 1
  [ "$state" = "true healthy" ] || [ "$state" = "true " ]
}
queries_ok() {
  [ "$(timeout 20 docker exec beacon-remote-postgres-1 sh -c 'psql -U "$POSTGRES_USER" -d beacon_remote -Atc "select count(*) from pg_stat_activity where datname=current_database() and backend_type=\$\$client backend\$\$ and state<>\$\$idle\$\$ and now()-xact_start>interval \$\$5 minutes\$\$"')" = 0 ]
}
disk_ok() { [ "$(df --output=pcent / | tail -1 | tr -dc '0-9')" -lt "$DISK_LIMIT" ]; }
cert_ok() {
  echo | openssl s_client -connect 127.0.0.1:443 -servername "$SITE" 2>/dev/null | openssl x509 -noout -checkend $((CERT_DAYS * 86400))
}
backup_ok() {
  local result exited
  result=$(systemctl show beacon-remote-backup.service -p Result --value)
  exited=$(systemctl show beacon-remote-backup.service -p ExecMainExitTimestamp --value)
  [ "$result" = "success" ] && [ -n "$exited" ] && [ $(($(date +%s) - $(date -d "$exited" +%s))) -lt $((BACKUP_HOURS * 3600)) ]
}
# A release starts the new one beside the old one, so the number at the end of the name changes.
service_ok() {
  local name
  for name in $(docker ps --format '{{.Names}}' --filter label=com.docker.compose.project=beacon-remote --filter "label=com.docker.compose.service=$1" --filter label=com.docker.compose.oneoff=False); do
    container_ok "$name" && return
  done
  return 1
}
relay_limit_ok() { tc qdisc show dev br-remote-turn 2>/dev/null | grep -q " tbf "; }
relay_ok() { ! docker logs --since 6m beacon-remote-turn-coturn-1 2>&1 | grep -qi "quota reached"; }

check site "The site is not answering ready on https://$SITE/ready" curl -fsS -m 10 --resolve "$SITE:443:127.0.0.1" "https://$SITE/ready"
check backend "The backend container is not running and healthy" service_ok backend
check web "The web container is not running" service_ok web
check database "The database container is not running and healthy" container_ok beacon-remote-postgres-1
check database-stuck "A database question has run for over five minutes" queries_ok
check relay-container "The relay (coturn) container is not running" container_ok beacon-remote-turn-coturn-1
check relay-limit "The relay's bandwidth limit is not in place" relay_limit_ok
check relay-quota "The relay is refusing connections because its quota is full" relay_ok
check disk "The disk is at least ${DISK_LIMIT}% full" disk_ok
check certificate "The TLS certificate for $SITE expires within $CERT_DAYS days or cannot be read" cert_ok
check backup "The last database backup failed or is older than $BACKUP_HOURS hours" backup_ok

if [ "$DRY" = 1 ]; then
  for name in "${names[@]}"; do
    if [ -n "${problem[$name]:-}" ]; then echo "FAIL $name: ${problem[$name]}"; else echo "ok   $name"; fi
  done
  exit 0
fi

mkdir -p "$STATE_DIR"
chmod 700 "$STATE_DIR"
now=${HEALTH_NOW:-$(date +%s)}
readable() { LC_ALL=C date -u -d "@$1" '+%B %-d, %-I:%M %p UTC'; }

send() { # subject, tone, title, body
  local key from to payload
  if [ -n "$OUTBOX" ]; then
    from='Beacon Remote <fixture@example.test>'
    to=owner@example.test
  else
    key=$(sed -n 's/^RESEND_API_KEY=//p' "$ENV_FILE" | head -1)
    from=$(sed -n 's/^MAIL_FROM=//p' "$ENV_FILE" | head -1)
    to=$(head -1 "$TO_FILE" 2>/dev/null | tr -d '\r\n ')
    [ -n "$key" ] && [ -n "$from" ] && [ -n "$to" ] || { echo "mail not configured; would send: $1"; return 1; }
  fi
  payload=$("$PYTHON" "$(dirname "${BASH_SOURCE[0]}")/render-alert.py" "$from" "$to" "$1" "$2" "$3" "https://$SITE/mail/beacon-mark-104.png" <<<"$4") || return 1
  if [ -n "$OUTBOX" ]; then
    printf '%s' "$payload" >"$OUTBOX/$(printf '%03d' "$(find "$OUTBOX" -type f | wc -l)").json"
    return
  fi
  curl -fsS -m 20 https://api.resend.com/emails -H "Authorization: Bearer $key" -H "Content-Type: application/json" \
    --data-binary "$payload" >/dev/null
}

# How many runs in a row each check has failed.
failing=()
passing=()
unsettled=0
for name in "${names[@]}"; do
  file="$STATE_DIR/$name"
  if [ -n "${problem[$name]:-}" ]; then
    failures=0
    [ -f "$file" ] && read -r failures _ <"$file"
    failures=$((failures + 1))
    echo "$failures" >"$file"
    if [ "$failures" -ge 2 ]; then failing+=("$name"); else unsettled=1; fi
  else
    rm -f "$file"
    passing+=("$name")
  fi
done

# The open incident: when it began, when its last email went out, and the checks that email or an earlier one named.
incident="$STATE_DIR/incident"
since=0
told=0
named=""
[ -f "$incident" ] && read -r since told named <"$incident"

if [ ${#failing[@]} -gt 0 ]; then
  [ "$since" -gt 0 ] || since=$((now - 300))
  joined=0
  for name in "${failing[@]}"; do
    case " $named " in *" $name "*) ;; *) joined=1 ;; esac
  done
  if [ "$joined" = 1 ] || [ $((now - told)) -ge "$REPEAT_SECONDS" ]; then
    count=${#failing[@]}
    if [ "$count" = 1 ]; then say="1 server check is failing"; else say="$count server checks are failing"; fi
    body=""
    for name in "${failing[@]}"; do body+="${problem[$name]}."$'\n'; done
    body+="Since $(readable "$since")"$'\n'
    if [ ${#passing[@]} -gt 0 ]; then body+="Passing: $(printf '%s, ' "${passing[@]}" | sed 's/, $//')"$'\n'; fi
    if send "Beacon Remote server: $say" alert "$say." "$body
You get another email if something else fails, one a day while this lasts, and one when everything passes again."; then
      told=$now
      for name in "${failing[@]}"; do
        case " $named " in *" $name "*) ;; *) named="${named:+$named }$name" ;; esac
      done
    fi
  fi
  echo "$since $told $named" >"$incident"
elif [ -f "$incident" ] && [ "$unsettled" = 0 ]; then
  if [ "$told" -gt 0 ]; then
    minutes=$(((now - since) / 60))
    if [ "$minutes" -lt 120 ]; then lasted="$minutes minutes"; else lasted="$((minutes / 60)) hours"; fi
    send "Beacon Remote server: back to normal" go "The server is back to normal." "Every check passes since $(readable "$now").
It lasted $lasted.

There is nothing to do." || exit 0
  fi
  rm -f "$incident"
fi
