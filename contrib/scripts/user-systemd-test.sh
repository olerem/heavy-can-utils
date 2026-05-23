#!/bin/bash
# SPDX-License-Identifier: LGPL-2.1-only
# SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>
#
# Rootless smoke-testing of the generated systemd units under `systemd --user`.
#
# Builds the daemons, runs `hcan-topology generate --user` against a topology,
# installs the units into the per-user manager, and starts / observes / removes
# them - no root required. This exercises unit structure, per-group slices, the
# daemons-before-acd ordering, and real address claiming on the vcan interfaces.
#
# It does NOT exercise the privilege sandbox (capabilities, DynamicUser, and the
# namespace/filesystem isolation) - those need the *system* manager (root); see
# contrib/systemd/system/README.md.
#
# Usage:
#   user-systemd-test.sh up [TARGET...]   build + generate + install + start
#                                         (default: all generated targets)
#   user-systemd-test.sh status           show unit states
#   user-systemd-test.sh logs [UNIT...]   recent journal (default: all units)
#   user-systemd-test.sh down             stop and remove the generated units
#
# Env: TOPOLOGY=<file>  PROFILE=debug|release  CONFIG_DIR=<dir>

set -euo pipefail

REPO="$(cd "$(dirname "$0")/../.." && pwd)"
TOPOLOGY="${TOPOLOGY:-$REPO/tools/topology/examples/topology.toml}"
PROFILE="${PROFILE:-debug}"
UNIT_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
CONFIG_DIR="${CONFIG_DIR:-$HOME/.config/heavy-can-test}"

bin_dir() {
	[ "$PROFILE" = release ] && echo "$REPO/target/release" || echo "$REPO/target/debug"
}

list_targets() { (cd "$UNIT_DIR" 2>/dev/null && ls hcan-*.target 2>/dev/null) || true; }
list_services() { (cd "$UNIT_DIR" 2>/dev/null && ls hcan-*.service 2>/dev/null) || true; }
list_slices() { (cd "$UNIT_DIR" 2>/dev/null && ls hcan-*.slice 2>/dev/null) || true; }

# Warn (don't fail) if a referenced CAN interface is missing.
check_interfaces() {
	local devs
	devs=$(grep -hoE -- '-i [^ ]+|--bind [^: ]+:' "$UNIT_DIR"/hcan-*.service 2>/dev/null \
		| sed -E 's/^-i //; s/^--bind //; s/:$//' | sort -u || true)
	for d in $devs; do
		if ! ip link show "$d" >/dev/null 2>&1; then
			echo "  WARNING: interface '$d' not found — 'make install-vcan' (needs root) or 'sudo ip link add $d type vcan; sudo ip link set $d up'"
		fi
	done
}

cmd_up() {
	echo "==> building ($PROFILE)"
	( cd "$REPO" && cargo build --workspace $( [ "$PROFILE" = release ] && echo --release ) )

	mkdir -p "$UNIT_DIR" "$CONFIG_DIR"
	echo "==> generating --user units from $(basename "$TOPOLOGY") into $UNIT_DIR"
	( cd "$REPO" && cargo run -q -p topology -- generate "$TOPOLOGY" \
		--user --bin-dir "$(bin_dir)" --config-dir "$CONFIG_DIR" --out "$UNIT_DIR" )

	# Stub any gateway --config so tecud has something to do (an empty config
	# exits with "no workers"). Write a minimal bridge route between the
	# gateway's first two --bind segments, unless a real config is already there.
	for svc in "$UNIT_DIR"/hcan-*.service; do
		[ -f "$svc" ] || continue
		local cfg ifs
		cfg=$(grep -oE -- '--config [^ ]+' "$svc" | awk '{print $2}' | head -1 || true)
		[ -n "$cfg" ] || continue
		# don't clobber a real config; do (re)write our own stubs
		if [ -f "$cfg" ] && ! head -1 "$cfg" 2>/dev/null | grep -q 'rootless test stub'; then
			continue
		fi
		mapfile -t ifs < <(grep -oE -- '--bind [^: ]+:' "$svc" | sed -E 's/^--bind //; s/:$//')
		if [ "${#ifs[@]}" -ge 2 ]; then
			printf '# rootless test stub\n[[bridge.route]]\nsrc_if = "%s"\ndst_if = "%s"\nmode = "block_all"\npass_pgns = [61444]\n' \
				"${ifs[0]}" "${ifs[1]}" > "$cfg"
		else
			printf '# rootless test stub\n' > "$cfg"
		fi
	done

	systemctl --user daemon-reload
	systemctl --user reset-failed 'hcan-*' 2>/dev/null || true
	check_interfaces

	local targets=("$@")
	if [ "${#targets[@]}" -eq 0 ]; then
		mapfile -t targets < <(list_targets)
	fi
	if [ "${#targets[@]}" -eq 0 ]; then
		echo "no targets generated"; exit 1
	fi
	echo "==> starting: ${targets[*]}"
	systemctl --user start "${targets[@]}"
	sleep 2 || true   # let address claiming settle
	cmd_status
}

cmd_status() {
	echo "==> units"
	systemctl --user list-units 'hcan-*' --all --no-legend 2>/dev/null \
		| awk '{printf "  %-42s %-10s %s\n", $1, $3, $4}'
}

cmd_logs() {
	local units=("$@")
	if [ "${#units[@]}" -eq 0 ]; then
		mapfile -t units < <(list_services)
	fi
	local args=()
	for u in "${units[@]}"; do args+=(-u "$u"); done
	journalctl --user "${args[@]}" --no-pager -n "${LINES:-60}" -o short-precise
}

cmd_down() {
	local targets services slices
	mapfile -t targets < <(list_targets)
	mapfile -t services < <(list_services)
	mapfile -t slices < <(list_slices)
	# targets first, then services, then the (now-empty) slices - slices stay
	# active until explicitly stopped.
	[ "${#targets[@]}" -gt 0 ] && systemctl --user stop "${targets[@]}" 2>/dev/null || true
	[ "${#services[@]}" -gt 0 ] && systemctl --user stop "${services[@]}" 2>/dev/null || true
	[ "${#slices[@]}" -gt 0 ] && systemctl --user stop "${slices[@]}" 2>/dev/null || true
	rm -f "$UNIT_DIR"/hcan-*.service "$UNIT_DIR"/hcan-*.target "$UNIT_DIR"/hcan-*.slice
	systemctl --user daemon-reload
	systemctl --user reset-failed 'hcan-*' 2>/dev/null || true
	echo "removed generated user units from $UNIT_DIR"
}

case "${1:-}" in
	up)     shift; cmd_up "$@" ;;
	status) cmd_status ;;
	logs)   shift; cmd_logs "$@" ;;
	down)   cmd_down ;;
	*)      sed -n '/^# Usage:/,/^# Env:/p' "$0" | sed 's/^# \{0,1\}//'; exit 1 ;;
esac
