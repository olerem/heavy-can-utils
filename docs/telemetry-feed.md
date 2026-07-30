<!--
SPDX-License-Identifier: LGPL-2.1-only
SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>
-->

# Telemetry feed: scripted day or a live game

The simulator daemons emit a coherent truck onto the CAN bus. Where that truck's
state comes from is a run-time choice: the built-in **scripted working day**, or a
**live game feed** (Euro Truck Simulator 2 / American Truck Simulator via the SCS
telemetry SDK). The cluster this project drives is a MAN TGX, but the game feed is
truck-independent - any truck in the game produces the same telemetry.

## Architecture

```
  ETS2 (native Linux)
    -> scs_sdk_plugin.so   writes /dev/shm/.../SCSTelemetry   (game's 32 KiB struct)
        -> hcan-telemetryd  decodes it, maps to one normalized TelemetrySnapshot,
                            republishes it atomically to a small tmpfs file
            -> CAN daemons  read that one snapshot (--source provider|auto)
                            and encode their J1939/ISO frames
```

One **provider daemon** (`hcan-telemetryd`) is the only process that knows about a
game format. It republishes a single normalized `TelemetrySnapshot`, so every CAN
daemon samples the *same* frame and they stay coherent by construction - not merely
by shared determinism. The daemons never learn any game's wire format.

The pieces live in `sim/telemetry`:

- `scs` - safe (no `unsafe`) decoder for the SCS shared-memory struct, by fixed
  little-endian offsets pinned to the plugin's documented zone layout.
- `snapshot` - `TelemetrySnapshot` in cluster terms (km/h, percent, lamp states),
  with mappings from both a live SCS frame and the scripted day.
- `provider` - the source multiplexer used by `hcan-telemetryd`.
- `wire` - the fixed 76-byte republish record (magic + version + CRC-32), an
  atomic write-and-`rename` publisher, and a validating reader.
- `consumer` - the daemon-side `SnapshotSource` with the three source modes.

## Source modes (`--source`, `HCAN_SOURCE`)

| Mode | Behavior |
|---|---|
| `standalone` | In-process scripted working day. Self-contained: a daemon runs alone, no provider daemon. |
| `provider` | Read `hcan-telemetryd`'s snapshot; fall back to the scripted day if it is missing or stale. |
| `auto` (default) | Provider snapshot if a fresh one is present, else scripted. The source is then implicit in whether the provider daemon is running. |

## Instances (`--instance`, `HCAN_INSTANCE`)

Multiple emulations coexist on one host: `--instance <name>` scopes the snapshot
path (`$XDG_RUNTIME_DIR/hcan/<instance>/telemetry`, `0700`, per-user), so trucks
never collide. `--snapshot-path` overrides the derived path. With stock ETS2 only
one *live* feed is possible per machine (the plugin uses a fixed shared-memory
path), but any number of scripted instances can run alongside it.

## Security / isolation

The snapshot content is non-sensitive; the property protected is *authenticity* -
the CAN daemons must only accept telemetry from the legitimate provider. That is a
single-writer problem, solved with file ownership, not a broker (no D-Bus):

- the provider writes; daemons open the file read-only;
- run `hcan-telemetryd` under its own user and each CAN daemon in its own systemd
  unit with sandboxing (`DynamicUser`, `RuntimeDirectory=hcan/%i`, read-only bind);
- defense in depth: even a forged snapshot only yields in-range CAN frames - the
  J1939/ISO encoders clamp and the daemons build with `overflow-checks` /
  `panic=abort`, failing closed.

## Setup (live ETS2)

1. Install the **native Linux** build of ETS2 (not the Windows build under Proton),
   so the plugin is a `.so` writing a tmpfs file.
2. Build + install the SCS plugin: `contrib/scripts/build-scs-plugin.sh`
   (fetches the MIT-licensed Linux fork, builds it, installs
   `bin/linux_x64/plugins/scs_sdk_plugin.so`).
3. Launch the game once and accept the "SDK activated" prompt.
4. Start the provider: `hcan-telemetryd --telemetry ets2` (autodetects the path;
   under a snap Steam that is `/dev/shm/snap.steam/SCS/SCSTelemetry`).
5. Start the CAN daemons with `--source provider` (or leave the default `auto`).

For the scripted day, skip 1-4 and just run the daemons (default `auto` falls back
to scripted when no provider is running), or run `hcan-telemetryd --telemetry
scripted` to centralize even the scripted timeline.

## Status

Wired to the telemetry seam: `ccvsd` (road speed), `vdhrd` (odometer), `etc2d`
(gear), `eecd` (engine rpm), `ddd` (fuel level - the cluster derives litres and
range from it), `et1d` (coolant temperature), `air1d` (brake air pressure) and
`cabd` (the MAN cluster tell-tales - beams, blinkers, brake, parking brake,
retarder, PTO, fuel-low, ...). The remaining signal daemons (`dm1d`, `hoursd`,
`ptod`, `hitchd`) follow the same `SnapshotSource` pattern and are being
migrated; until then they run their in-process scripted day.

Values the game does not expose (ambient/outside temperature, in-game clock) or
whose cluster PGN is not yet identified (oil temperature) stay on their scripted
/ system-time defaults. Derived readouts - trip distance/time, remaining litres,
range - are computed by the cluster from the primary signals above and follow
the game for free.
