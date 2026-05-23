#!/bin/bash
# SPDX-License-Identifier: LGPL-2.1-only
# SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

set -e

# Run from the repo root so target/ and the tecud config path resolve regardless
# of where the script is invoked from.
cd "$(dirname "$0")/../.." || exit 1

# Use the pre-built binaries (release by default), matching the topology tool's
# generated systemd units. Set HCAN_BIN=target/debug to use a `cargo build`.
BIN="${HCAN_BIN:-target/release}"
if [ ! -x "$BIN/hcan-acd" ]; then
	echo "Binaries not found in $BIN. Build first: make release" >&2
	echo "(or run 'cargo build' and set HCAN_BIN=target/debug)." >&2
	exit 1
fi

trap 'echo -e "\nShutting down local topology..."; kill $(jobs -p) 2>/dev/null; wait' EXIT INT

echo "Starting heavy-can-utils local topology (using $BIN)..."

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

echo "Topology running. Press Ctrl+C to terminate."
wait
