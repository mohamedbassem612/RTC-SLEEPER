#!/bin/bash
set -euo pipefail

if [[ $EUID -ne 0 ]]; then
    echo 'Run: sudo ./scripts/install.sh build/sleep-scheduler' >&2
    exit 1
fi

source_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
binary="${1:-$source_dir/build/sleep-scheduler}"
target_user="${2:-${SUDO_USER:-}}"

[[ -f "$binary" && -n "$target_user" && "$target_user" != root ]] || {
    echo 'Supply a compiled binary and desktop username.' >&2
    exit 1
}

id "$target_user" >/dev/null
target_uid="$(id -u "$target_user")"

remote_binary="$source_dir/dist/remote/rtc-sleeper-remote"
remote_library="$source_dir/dist/remote/libtailcat.so"

if [[ ! -f "$remote_binary" ]]; then
    remote_binary="$source_dir/remote/target/release/rtc-sleeper-remote"
fi

[[ -s "$remote_binary" && -x "$remote_binary" &&
   -s "$remote_library" &&
   -r "$source_dir/packaging/rtc-sleeper-remote.service" ]] || {
    echo 'Missing mobile-control files. Build the Linux companion and libtailcat first.' >&2
    exit 1
}

[[ ! -e /opt/sleep-scheduler/engine.py ]] || {
    echo 'Cancel and uninstall the Python engine before installing C++.' >&2
    exit 1
}

for tool in /usr/bin/systemctl /usr/sbin/rtcwake /usr/bin/sudo /usr/sbin/visudo; do
    [[ -x "$tool" ]] || {
        echo "Missing: $tool" >&2
        exit 1
    }
done

systemctl stop sleep-scheduler.service 2>/dev/null || true

install -d -m 755 \
    /usr/lib/rtc-sleeper \
    /usr/local/libexec \
    /var/lib/sleep-scheduler

# The root-side parts use the small QtCore-only engine build.
engine="$(dirname -- "$binary")/sleep-scheduler-engine"

[[ -f "$engine" ]] || {
    echo 'Warning: sleep-scheduler-engine not found; using the full binary as root helper.' >&2
    engine="$binary"
}

install -m 755 "$binary" /usr/lib/rtc-sleeper/sleep-scheduler
install -m 755 "$engine" /usr/lib/rtc-sleeper/sleep-scheduler-engine

ln -sfn /usr/lib/rtc-sleeper/sleep-scheduler /usr/local/bin/sleep-scheduler

install -m 755 "$engine" /usr/local/libexec/sleep-scheduler-control
install -m 644 "$source_dir/packaging/sleep-scheduler.service" /etc/systemd/system/sleep-scheduler.service
install -m 755 "$source_dir/packaging/sleep-scheduler-hook" /usr/lib/systemd/system-sleep/sleep-scheduler
install -m 644 "$source_dir/packaging/sleep-scheduler.desktop" /usr/share/applications/sleep-scheduler.desktop

install -D -m 644 "$source_dir/icon.svg" \
    /usr/share/icons/hicolor/scalable/apps/sleep-scheduler.svg

install -D -m 644 "$source_dir/AGENTS.md" \
    /usr/share/doc/rtc-sleeper/AGENTS.md

rule_tmp="$(mktemp /etc/sudoers.d/.rtc-sleeper.XXXXXX)"
trap 'rm -f -- "$rule_tmp"' EXIT

printf '# RTC Sleeper validated control helper for one OS user.\n#%s ALL=(root) NOPASSWD: /usr/local/libexec/sleep-scheduler-control\n' \
    "$target_uid" > "$rule_tmp"

chmod 440 "$rule_tmp"
visudo -cf "$rule_tmp"
mv "$rule_tmp" /etc/sudoers.d/sleep-scheduler
visudo -c

systemctl daemon-reload
systemctl enable --now sleep-scheduler.service

# Install the companion without touching its persisted Tailcat identity.
runuser -u "$target_user" -- \
    env -u DBUS_SESSION_BUS_ADDRESS \
    XDG_RUNTIME_DIR="/run/user/$target_uid" \
    /bin/bash -s -- \
    "$remote_binary" \
    "$remote_library" \
    "$source_dir/packaging/rtc-sleeper-remote.service" <<'INSTALL_CONTROLLER'

set -euo pipefail

target_dir="$HOME/.local/lib/rtc-sleeper-remote"
unit_dir="$HOME/.config/systemd/user"

install -d -m 755 \
    "$target_dir" \
    "$HOME/.local/bin" \
    "$unit_dir/default.target.wants"

install -m 755 "$1" "$target_dir/rtc-sleeper-remote"
install -m 755 "$2" "$target_dir/libtailcat.so"
install -m 644 "$3" "$unit_dir/rtc-sleeper-remote.service"

ln -sfn "$target_dir/rtc-sleeper-remote" \
    "$HOME/.local/bin/rtc-sleeper-remote"

ln -sfn ../rtc-sleeper-remote.service \
    "$unit_dir/default.target.wants/rtc-sleeper-remote.service"

if [[ -S "$XDG_RUNTIME_DIR/bus" ]]; then
    systemctl --user daemon-reload
    systemctl --user restart rtc-sleeper-remote.service
else
    echo 'Mobile control will start when the desktop user logs in.'
fi

INSTALL_CONTROLLER

command -v update-desktop-database >/dev/null &&
    update-desktop-database /usr/share/applications || true

echo 'RTC Sleeper and mobile control installed. No schedule has been created.'
