#!/bin/bash
# SPDX-License-Identifier: LGPL-2.1-only
# SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

# Like run-local-topology.sh, but the truck follows a live Euro Truck Simulator 2
# feed instead of the scripted day: it starts the telemetry provider daemon on the
# ETS2 shared-memory feed and points the wired CAN daemons at it.
#
# The signal daemons that read telemetry (ccvsd, vdhrd, etc2d, eecd, cabd) inherit
# HCAN_SOURCE=provider and follow the republished snapshot; the rest run their
# scripted day as usual. If ETS2 is not running yet, hcan-telemetryd publishes the
# scripted fallback until the game appears, then switches to live automatically -
# so the order of starting the game and this script does not matter.
#
# Prerequisites: the SCS telemetry plugin must be installed
# (contrib/scripts/build-scs-plugin.sh) and ETS2 launched with the SDK activated.
# See docs/telemetry-feed.md.

set -e

# Run from the repo root so target/ and the tecud config path resolve regardless
# of where the script is invoked from.
cd "$(dirname "$0")/../.." || exit 1

# Use the pre-built binaries (release by default), matching the topology tool's
# generated systemd units. Set HCAN_BIN=target/debug to use a `cargo build`.
BIN="${HCAN_BIN:-target/release}"
if [ ! -x "$BIN/hcan-acd" ] || [ ! -x "$BIN/hcan-telemetryd" ]; then
	echo "Binaries not found in $BIN. Build first: make release" >&2
	echo "(or run 'cargo build' and set HCAN_BIN=target/debug)." >&2
	exit 1
fi

# The telemetry source for the provider daemon (default: live ETS2). Override with
# HCAN_TELEMETRY (e.g. a scs:<path>, or 'scripted' to centralize the scripted day).
TELEMETRY="${HCAN_TELEMETRY:-ets2}"

if [ ! -e /dev/shm/snap.steam/SCS/SCSTelemetry ] && [ ! -e /dev/shm/SCS/SCSTelemetry ]; then
	echo "Note: no SCS shared-memory file found yet - is ETS2 running with the plugin?"
	echo "      Starting anyway; the cluster shows the scripted day until the game appears."
fi

trap 'echo -e "\nShutting down ETS2 topology..."; kill $(jobs -p) 2>/dev/null; wait' EXIT INT

echo "Starting heavy-can-utils ETS2 topology (using $BIN, telemetry=$TELEMETRY)..."

# ---------------------------------------------------------
# 0. Telemetry provider: read the game feed, republish one snapshot.
# ---------------------------------------------------------
"$BIN/hcan-telemetryd" --telemetry "$TELEMETRY" &

# The wired signal daemons follow the provider snapshot; the rest ignore this and
# run their scripted day. HCAN_INSTANCE keeps the daemons on the same snapshot as
# the provider above (both default to 'default').
export HCAN_SOURCE=provider
export HCAN_INSTANCE="${HCAN_INSTANCE:-default}"

# ---------------------------------------------------------
# 1. Powertrain Segment (Engine ECU at SA 0x00)
# ---------------------------------------------------------
"$BIN/hcan-acd" -i vcan-pt -a 0x00 -n 0x2000000000000100 &
"$BIN/hcan-eecd" -i vcan-pt -n 0x2000000000000100 &
"$BIN/hcan-et1d" -i vcan-pt -n 0x2000000000000100 &
"$BIN/hcan-ddd" -i vcan-pt -n 0x2000000000000100 &
"$BIN/hcan-hoursd" -i vcan-pt -n 0x2000000000000100 &
"$BIN/hcan-dm1d" -i vcan-pt -n 0x2000000000000100 &
"$BIN/hcan-ccvsd" -i vcan-pt -n 0x2000000000000100 &
"$BIN/hcan-vdhrd" -i vcan-pt -n 0x2000000000000100 &
"$BIN/hcan-ptod" -i vcan-pt -n 0x2000000000000100 &
"$BIN/hcan-hitchd" -i vcan-pt -n 0x2000000000000100 &

# ---------------------------------------------------------
# 1b. Transmission ECU - a separate CF (own NAME + address + acd) at SA 0x03
# ---------------------------------------------------------
"$BIN/hcan-acd" -i vcan-pt -a 0x03 -n 0x2000000000000103 &
"$BIN/hcan-etc2d" -i vcan-pt -n 0x2000000000000103 &

# ---------------------------------------------------------
# 1c. EBS / brake ECU - a separate CF (own NAME + address + acd) at SA 0x0B
# ---------------------------------------------------------
"$BIN/hcan-acd" -i vcan-pt -a 0x0B -n 0x200000000000010B &
"$BIN/hcan-air1d" -i vcan-pt -n 0x200000000000010B &

# ---------------------------------------------------------
# 2. Cab / Body Controller Node (Lighting/Power on SA 0x21)
# ---------------------------------------------------------
"$BIN/hcan-acd" -i vcan-pt -a 0x21 -n 0x2000000000000121 &
"$BIN/hcan-cabd" -i vcan-pt -n 0x2000000000000121 &
#"$BIN/hcan-pdmd" -i vcan-pt -n 0x2000000000000121 &

# ---------------------------------------------------------
# 2. Gateway / TECU Address Claiming (Two identities)
# ---------------------------------------------------------
# TECU identity on IsoBUS (Dynamic, starting from 0x80)
"$BIN/hcan-acd" -i vcan-iso --range 128-247 -a 0x80 -n 0x2100000000000137 &
# TECU identity on Powertrain bus (Static at 0xFB)
"$BIN/hcan-acd" -i vcan-pt -a 0xFB -n 0x2000000000000001 &

# ---------------------------------------------------------
# 3. TECU Application Daemon
# ---------------------------------------------------------
"$BIN/hcan-tecud" -c daemons/tecud/tecud.toml &

echo "ETS2 topology running. Drive in the game to see the cluster follow it."
echo "Press Ctrl+C to terminate."
wait
