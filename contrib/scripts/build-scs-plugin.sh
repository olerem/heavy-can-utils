#!/bin/bash
# SPDX-License-Identifier: LGPL-2.1-only
# SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

# Build and install the community SCS telemetry plugin for Euro Truck Simulator 2
# / American Truck Simulator, so `hcan-telemetryd --telemetry ets2` has a live
# feed to read.
#
# The plugin itself is a separate, MIT-licensed C++ project (a Linux mmap fork of
# RenCloud/nlhans' scs-sdk-plugin). It is not vendored here: this script fetches
# it, builds the shared object, and installs it into the game's plugin directory.
# It runs inside the game and publishes a 32 KiB struct to a tmpfs file; the
# telemetry crate decodes that file. See docs/telemetry-feed.md.
#
# Overrides (environment):
#   HCAN_ETS2_DIR   game install dir (autodetected otherwise)
#   PLUGIN_REPO     plugin git URL   (default: jackz314 Linux fork)
#   PLUGIN_REF      git ref to build (default: the repo default branch)
#   CACHE_DIR       clone/build cache (default: ~/.cache/hcan/scs-sdk-plugin)

set -euo pipefail

PLUGIN_REPO="${PLUGIN_REPO:-https://github.com/jackz314/scs-sdk-plugin.git}"
PLUGIN_REF="${PLUGIN_REF:-}"
CACHE_DIR="${CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/hcan/scs-sdk-plugin}"

for tool in git cmake g++; do
	command -v "$tool" >/dev/null 2>&1 || { echo "error: '$tool' not found; install it first." >&2; exit 1; }
done

# --- Locate the game install (native Linux build, with bin/linux_x64) ---
find_game() {
	if [ -n "${HCAN_ETS2_DIR:-}" ]; then echo "$HCAN_ETS2_DIR"; return; fi
	local c
	for c in \
		"$HOME/snap/steam/common/.local/share/Steam/steamapps/common/Euro Truck Simulator 2" \
		"$HOME/.steam/steam/steamapps/common/Euro Truck Simulator 2" \
		"$HOME/.local/share/Steam/steamapps/common/Euro Truck Simulator 2" \
		"$HOME/.var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/common/Euro Truck Simulator 2" \
		"$HOME/snap/steam/common/.local/share/Steam/steamapps/common/American Truck Simulator" \
		"$HOME/.steam/steam/steamapps/common/American Truck Simulator"; do
		if [ -x "$c/bin/linux_x64/eurotrucks2" ] || [ -x "$c/bin/linux_x64/amtrucks" ]; then
			echo "$c"; return
		fi
	done
}

GAME_DIR="$(find_game || true)"
if [ -z "$GAME_DIR" ]; then
	echo "error: could not find a native-Linux ETS2/ATS install." >&2
	echo "Set HCAN_ETS2_DIR to the game directory (the one containing bin/linux_x64)." >&2
	exit 1
fi
PLUGIN_DIR="$GAME_DIR/bin/linux_x64/plugins"
echo "Game:    $GAME_DIR"
echo "Plugins: $PLUGIN_DIR"

# --- Fetch / update the plugin source ---
if [ -d "$CACHE_DIR/.git" ]; then
	echo "Updating plugin source in $CACHE_DIR ..."
	git -C "$CACHE_DIR" fetch --depth 1 origin "${PLUGIN_REF:-HEAD}"
	git -C "$CACHE_DIR" checkout -q FETCH_HEAD
else
	echo "Cloning $PLUGIN_REPO into $CACHE_DIR ..."
	mkdir -p "$(dirname "$CACHE_DIR")"
	git clone --depth 1 ${PLUGIN_REF:+--branch "$PLUGIN_REF"} "$PLUGIN_REPO" "$CACHE_DIR"
fi

# --- Build the shared object ---
echo "Building the plugin ..."
cmake -S "$CACHE_DIR" -B "$CACHE_DIR/build" -DCMAKE_BUILD_TYPE=Release >/dev/null
cmake --build "$CACHE_DIR/build" --target scs_sdk_plugin -j"$(nproc)" >/dev/null
SO="$(find "$CACHE_DIR/build" -name '*.so' -print -quit)"
[ -n "$SO" ] || { echo "error: build produced no .so" >&2; exit 1; }

# --- Install ---
mkdir -p "$PLUGIN_DIR"
install -m 0755 "$SO" "$PLUGIN_DIR/scs_sdk_plugin.so"
echo "Installed: $PLUGIN_DIR/scs_sdk_plugin.so"

cat <<'EOF'

Done. Next:
  1. Launch the game once and accept the "SDK activated" prompt.
  2. Start the provider:   hcan-telemetryd --telemetry ets2
     (autodetects the shared-memory path; under a snap Steam that is
      /dev/shm/snap.steam/SCS/SCSTelemetry)
  3. Start the CAN daemons with --source provider (or auto).
See docs/telemetry-feed.md for the full flow.
EOF
