#!/bin/bash
set -euo pipefail
umask 022

payload_line="$(awk '/^__RTC_SLEEPER_PAYLOAD__$/ { print NR + 1; exit }' "$0")"
[[ -n "$payload_line" ]] || { echo 'Installer payload is missing.' >&2; exit 1; }
work_dir="$(mktemp -d /tmp/rtc-sleeper-install.XXXXXXXX)"
trap 'rm -rf -- "$work_dir"' EXIT
# The desktop user's installer needs to read the extracted companion files.
chmod 755 "$work_dir"
tail -n "+$payload_line" -- "$0" | tar -xz --no-same-owner --no-same-permissions -C "$work_dir"
cd "$work_dir/rtc-sleeper"
bash scripts/install.sh build/sleep-scheduler "$@"
exit 0
__RTC_SLEEPER_PAYLOAD__
