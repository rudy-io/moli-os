#!/bin/sh
# The Moli agent on a small Linux machine of the house (a Raspberry Pi behind
# a wall screen…): every few seconds it tells Moli what the machine does
# (processor, its speed, temperature, memory, disk, network, busiest
# programs) and, on a Raspberry Pi, whether its power supply holds (under-
# voltage now or since it started). It takes Moli's orders back in the answer
# (restart). Outbound only: nothing listens here.
#
# Settings: /etc/moli-agent.conf (MOLI_URL, MACHINE_ID). The token that proves
# the agent: /etc/moli-agent.token (root only); Moli keeps only its SHA-256.
# POSIX sh, curl and the usual /proc files: nothing to install.
set -u

conf=/etc/moli-agent.conf
token_file=/etc/moli-agent.token
# shellcheck source=/dev/null
. "$conf"
token="$(cat "$token_file")"
every=5
# Orders already carried out, kept across a restart: never twice.
state=/var/lib/moli-agent/done
mkdir -p "${state%/*}"
done_ids="$(tail -n 20 "$state" 2>/dev/null | tr '\n' ' ')"

# Processor and network counters, kept between rounds for the rates.
read_cpu() { awk '/^cpu / { idle = $5 + $6; total = 0; for (i = 2; i <= NF; i++) total += $i; print idle, total }' /proc/stat; }
read_net() { awk 'NR > 2 && $1 !~ /^lo:/ { gsub(":", " "); rx += $2; tx += $10 } END { print rx + 0, tx + 0 }' /proc/net/dev; }
set -- $(read_cpu); last_idle=$1; last_total=$2
set -- $(read_net); last_rx=$1; last_tx=$2
last_at=$(date +%s)

# A JSON string: quotes and backslashes escaped, control characters dropped.
js() { printf '"%s"' "$(printf %s "$1" | tr -d '\000-\037' | sed 's/\\/\\\\/g; s/"/\\"/g')"; }

board="$(tr -d '\000' < /proc/device-tree/model 2>/dev/null || true)"
freq_max="$(cat /sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq 2>/dev/null || echo 0)"

while :; do
  sleep "$every"
  now=$(date +%s)
  set -- $(read_cpu)
  d_total=$(($2 - last_total)); d_idle=$(($1 - last_idle))
  last_idle=$1; last_total=$2
  cpu=0
  [ "$d_total" -gt 0 ] && cpu=$(awk -v t="$d_total" -v i="$d_idle" 'BEGIN { printf "%.1f", (t - i) * 100 / t }')
  set -- $(read_net)
  span=$((now - last_at)); [ "$span" -gt 0 ] || span=1
  net=$(awk -v r=$(($1 - last_rx)) -v t=$(($2 - last_tx)) -v s="$span" 'BEGIN { printf "\"net_down\":%.2f,\"net_up\":%.2f", r * 8 / s / 1e6, t * 8 / s / 1e6 }')
  last_rx=$1; last_tx=$2; last_at=$now

  mem=$(awk '/^MemTotal:/ { t = $2 } /^MemAvailable:/ { a = $2 } END { u = t - a; printf "\"ram\":%.1f,\"ram_used\":%.1f,\"ram_total\":%.1f", u * 100 / t, u / 1048576, t / 1048576 }' /proc/meminfo)
  temp=$(awk '{ printf "%.1f", $1 / 1000 }' /sys/class/thermal/thermal_zone0/temp 2>/dev/null || echo null)
  freq=$(awk '{ printf "%d", $1 / 1000 }' /sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq 2>/dev/null || echo null)
  governor="$(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null || true)"
  uptime=$(awk '{ printf "%d", $1 }' /proc/uptime)
  disk=$(df -B1 -P / | awk 'NR == 2 { printf "{\"name\":\"/\",\"label\":\"%s\",\"used\":%d,\"total\":%d}", $1, $3, $2 }')
  # The busiest programs, summed per name (Chromium runs many processes).
  procs=$(ps -eo comm=,pcpu=,rss= | awk '{ c[$1] += $2; m[$1] += $3 * 1024 } END { for (n in c) printf "%s %.1f %d\n", n, c[n], m[n] }' |
    sort -k2 -rn | head -6 | awk 'BEGIN { s = "" } { gsub(/["\\]/, "", $1); s = s (s ? "," : "") sprintf("{\"name\":\"%s\",\"cpu\":%s,\"memory\":%s}", $1, $2, $3) } END { print s }')

  # A Raspberry Pi's firmware: bit 0 under-voltage now, 2 slowed down now,
  # 16 and 18 the same since it started.
  power=""
  if command -v vcgencmd >/dev/null 2>&1; then
    flags=$(vcgencmd get_throttled 2>/dev/null | sed 's/.*=//')
    if [ -n "$flags" ]; then
      f=$((flags))
      b() { [ $(((f >> $1) & 1)) -eq 1 ] && echo true || echo false; }
      power=",\"power_supply\":{\"undervoltage\":$(b 0),\"throttled\":$(b 2),\"undervoltage_seen\":$(b 16),\"throttled_seen\":$(b 18)}"
    fi
  fi

  done_json=""
  for id in $done_ids; do done_json="$done_json${done_json:+,}$(js "$id")"; done
  body="{\"board\":$(js "$board"),\"user\":$(js "$(id -un)"),\"uptime\":$uptime,\"cpu\":$cpu,\"cpu_temperature\":$temp,\"cpu_freq\":$freq,\"cpu_freq_max\":$((freq_max / 1000)),\"governor\":$(js "$governor"),$mem,$net,\"disks\":[$disk],\"processes\":[$procs]$power,\"done\":[$done_json]}"

  # MOLI_AGENT_DRY=1: one report printed, nothing sent (to check it).
  if [ -n "${MOLI_AGENT_DRY:-}" ]; then printf '%s\n' "$body"; exit 0; fi
  answer=$(curl -s -m 4 -X POST -H "Authorization: Bearer $token" -H 'Content-Type: application/json' \
    --data-binary "$body" "$MOLI_URL/api/machines/$MACHINE_ID/report") || continue
  # The orders not yet done: `{"id":"…","kind":"restart"}`. Said done in the
  # next report; a restart is said done before it happens.
  done_ids=""
  for order in $(printf %s "$answer" | grep -o '{"id":"[^"]*","kind":"[^"]*"' | sed 's/{"id":"\([^"]*\)","kind":"\([^"]*\)"/\1:\2/'); do
    id=${order%%:*}; kind=${order#*:}
    done_ids="$done_ids $id"
    grep -qx "$id" "$state" 2>/dev/null && continue
    echo "$id" >> "$state"
    case "$kind" in
      restart)
        curl -s -m 4 -X POST -H "Authorization: Bearer $token" -H 'Content-Type: application/json' \
          --data-binary "{\"done\":[$(js "$id")]}" "$MOLI_URL/api/machines/$MACHINE_ID/report" >/dev/null
        systemctl reboot ;;
      *) ;; # shutdown, sleep: a wall screen cannot be woken from here, refused.
    esac
  done
  e=$(printf %s "$answer" | grep -o '"every":[0-9]*' | sed 's/.*://')
  [ -n "$e" ] && every=$e
done
