# heavy-can-utils

A production-grade, modular suite of userspace daemons and utilities for
heavy-duty vehicle networks based on the SAE J1939 protocol family (including
ISO 11783 / IsoBUS, and NMEA 2000).

Designed to bridge the gap between the Linux `can-j1939` kernel stack and
higher-level application logic.

## Table of Contents

* [Project Goals](#project-goals)
* [Architecture & Topology](#architecture--topology)
* [Repository Structure](#repository-structure)
* [Quick Start](#quick-start)
  * [Prerequisites](#prerequisites)
  * [Build](#1-build)
  * [Setup Virtual CAN](#2-setup-virtual-can-interfaces)
  * [Run Test Topology](#3-run-local-test-topology)
  * [Monitor Traffic](#4-monitor-traffic)
  * [Run Individual Daemons](#5-run-individual-daemons)
  * [Understanding the Topology](#6-understanding-the-topology)
  * [Debugging](#7-debugging-and-monitoring)
* [Daemon Reference](#daemon-reference)
* [Production Deployment](#production-deployment-systemd)
* [Contrib Directory](#contrib-directory-overview)
* [Development](#development)
* [Contributing](#contributing)
* [AI Transparency](#ai-transparency)

## Project Goals

This repository is built to serve three environments using the exact same
codebase:

1. **Production:** Deploy these daemons directly onto embedded Linux systems
   (e.g., Tractor ECUs, Virtual Terminals, Telematics gateways) to robustly
   handle protocol serialization, state machines, and strict SAE/ISO timing
   constraints.

2. **Testing (HIL/SIL):** Emulate complete vehicle topologies to stress-test
   real physical hardware or software stacks against standard-compliant network
   behavior.

3. **Education:** Provide a transparent, memory-safe reference implementation
   for understanding J1939 and IsoBUS mechanics (e.g., BAM, ETP, Address
   Claiming, Diagnostics).

## Architecture & Topology

`heavy-can-utils` strictly follows the Unix philosophy. Instead of a monolithic
simulation environment, the vehicle network is assembled from independent
micro-daemons. Each daemon represents a specific standardized component (e.g.,
`hcan-eecd` for the engine, `hcan-ccvsd` for vehicle speed, `hcan-dm1d` for
diagnostics).

This allows the precise recreation of complex, multi-segment network topologies
separated by gateways.

Several function daemons typically share one J1939 NAME and rely on a single
`hcan-acd` to claim a source address for the whole group (one `hcan-acd` per
NAME, per segment). Because of this, function daemons emit a short burst of
`Cannot assign requested address` warnings at startup until the ~1 s address
claim completes - this is expected. See
[docs/address-claiming.md](docs/address-claiming.md) for the full model.

### Network Segmentation

Modern heavy-duty vehicles isolate networks to prevent implement faults from
taking down the powertrain. `heavy-can-utils` maps these segments natively to
Linux network interfaces (virtual or physical):

*   **V-CAN (Powertrain):** Engine, Brakes, Transmission. Mapped to `vcan-pt`
    in the local test topology (or a physical `can0`).

*   **I-CAN (IsoBUS):** Implements, Task Controllers, Virtual Terminals. Mapped
    to `vcan-iso` (or a physical `can1`).

*   **T-CAN (Cab/Tractor):** Joysticks, Armrest controls. Mapped to `vcan-cab`.

*   **Gateways:** A daemon (like a Tractor ECU / TECU) that listens on the
    V-CAN interface and publishes filtered, safe data to the I-CAN interface.

## Deployment Scenarios

Because the daemons are agnostic to the underlying SocketCAN interface, they
can be deployed in multiple configurations:

*   **Pure Virtual Emulation:** Bind all daemons to different `vcan`
    interfaces. Test cross-segment gateway routing and application logic entirely
    in software.

*   **Hardware-in-the-Loop (HIL):** Bind emulated daemons (e.g., a simulated
    engine and transmission) to a real, physical `can0` interface to provide the
    necessary network "heartbeats" for a physical Device Under Test (DUT).

*   **Production Product:** Cross-compile and deploy the same daemons onto
    actual vehicle hardware. The daemons receive real physical data via local
    IPC (Unix Domain Sockets or D-Bus) and handle the CAN-bus transmission,
    timing, and TP-fragmentation offloading autonomously.

## Repository Structure

*   `core/heavy-can-core/`: Safe Rust abstractions over `libc` socket bindings,
    the kernel `CAN_J1939` API, and event loops. Handles interface state and
    recovery.

*   `protocols/`: Protocol definitions, constants, and bit-packing logic
    (the `j1939`, `iso11783`, `man`, and `cluster` crates). `#![no_std]`
    compatible for potential bare-metal reuse.

*   `daemons/`: Standalone applications intended to run via `systemd` (e.g.,
    `hcan-eecd`, `hcan-ccvsd`). They translate local IPC commands into
    standard network traffic.

## Quick Start

### Prerequisites

* Linux kernel with `can-j1939` support (kernel >= 5.4)
* A recent stable Rust toolchain (the workspace uses the Rust 2024 edition, so
  >= 1.85; `rustup` recommended)
* `can-utils` package (for debugging/monitoring)

### 1. Build

```bash
# Clone and build
git clone <repository-url>
cd heavy-can-utils
make release  # cargo build --release; binaries land in target/release/
```

`make all` runs the quality gate (fmt, lint, audit, test) and builds debug
binaries in the process; `make release` produces the `target/release/` binaries.

All binaries are prefixed with `hcan-` and built to `target/release/`:
* `hcan-acd` - Address Claiming Daemon (PGN 60928)
* `hcan-eecd` - Electronic Engine Controller (PGN 61444)
* `hcan-ccvsd` - Cruise Control / Vehicle Speed (PGN 65265)
* `hcan-dm1d` - Active Diagnostic Trouble Codes (PGN 65226)
* `hcan-tecud` - Tractor ECU / Gateway Daemon
* `hcan-timedated` - Time/Date Server (PGN 65254)
* `hcan-timedate-cli` - Time/Date Client

### 2. Setup Virtual CAN Interfaces

You have two options for creating test interfaces:

#### Option A: Persistent (systemd-networkd)

```bash
# Copy network configs to system directory
sudo cp contrib/systemd/network/*.netdev /etc/systemd/network/
sudo cp contrib/systemd/network/*.network /etc/systemd/network/

# Reload and verify
sudo systemctl restart systemd-networkd
networkctl status vcan-pt vcan-iso vcan-cab
```

#### Option B: Temporary (manual)

```bash
# Create interfaces manually (lost on reboot)
sudo ip link add dev vcan-pt type vcan
sudo ip link add dev vcan-iso type vcan
sudo ip link add dev vcan-cab type vcan
sudo ip link set vcan-pt up
sudo ip link set vcan-iso up
sudo ip link set vcan-cab up
```

### 3. Run Local Test Topology

The `contrib/scripts/run-local-topology.sh` script demonstrates a complete multi-segment vehicle network:

```bash
# Runs a full topology with engine, gateway, and diagnostics
./contrib/scripts/run-local-topology.sh
```

This starts:
* **Powertrain segment (`vcan-pt`):**
  * Engine ECU at address `0x00` (EEC1, CCVS)
  * Address claiming daemon
* **Gateway:**
  * TECU daemon bridging `vcan-pt` -> `vcan-iso` with ISO 11783-9 translation
  * Separate address claiming on both segments
* **IsoBUS segment (`vcan-iso`):**
  * Gateway presence for implements

For the first second or so you will see `Send error: Cannot assign requested
address (os error 99)` warnings from the NAME-bound daemons. This is expected:
they retry until `hcan-acd` claims their address, after which the warnings stop
and data flows. See [docs/address-claiming.md](docs/address-claiming.md).

### 4. Monitor Traffic

In separate terminals, observe the CAN traffic:

```bash
# Watch Powertrain (Engine data at 50ms intervals)
candump vcan-pt

# Watch IsoBUS (Gateway-translated messages)
candump vcan-iso
```

### 5. Run Individual Daemons

Each daemon has built-in help. Examples:

```bash
# Address claiming with dynamic range
./target/release/hcan-acd -i vcan-pt -a 0x80 -n 0x1234567890ABCDEF --range 128-247

# Engine emulator (default address 0x00)
./target/release/hcan-eecd -i vcan-pt

# Diagnostic emulator with custom address
./target/release/hcan-dm1d -i vcan-pt -a 0x00

# Time/Date server
./target/release/hcan-timedated -i vcan-pt -a 0x90

# Request time from all nodes (broadcast)
./target/release/hcan-timedate-cli -i vcan-pt -a 0x80

# Gateway with config file
./target/release/hcan-tecud -c daemons/tecud/tecud.toml
```

### 6. Understanding the Topology

The test topology emulates a real tractor architecture:

```
+-------------------------------------------------------------+
| Powertrain Network (vcan-pt)                                |
| - Engine ECU (0x00): EEC1, CCVS, Diagnostics                |
| - TECU Powertrain Interface (0xFB)                          |
+-----------------------+-------------------------------------+
                        |
                +-------v--------+
                |  TECU Gateway  |  (hcan-tecud)
                | ISO 11783-9    |  Translates J1939 -> IsoBUS
                +-------+--------+
                        |
+-----------------------v-------------------------------------+
| IsoBUS Network (vcan-iso)                                   |
| - TECU IsoBUS Interface (0x80): Publishes WSM, WBSD         |
+-------------------------------------------------------------+
```

The gateway ensures implement faults on `vcan-iso` cannot disrupt critical
powertrain communication.

## Daemon Reference

All daemons are self-documenting. Use `-h` or `--help` for detailed usage:

```bash
./target/release/hcan-acd --help
```

### Core Daemons

#### `hcan-acd` - Address Claiming Daemon (SAE J1939-81)

Implements the J1939 address claiming protocol (PGN 60928). Essential for
dynamic addressing. One `hcan-acd` claims and defends the address for all
function daemons that share its NAME on a given interface - see
[docs/address-claiming.md](docs/address-claiming.md).

**Key Features:**
* Supports single static address or arbitrary address range
* Handles address conflicts with automatic arbitration
* Optional cache file for address persistence across restarts
* Responds to Commanded Address messages (PGN 65240)

**Example:**
```bash
# Claim address 0x80 with fallback range
hcan-acd -i vcan-pt -n 0x1234567890ABCDEF -a 0x80 --range 128-247 -c /tmp/addr.cache
```

#### `hcan-eecd` - Electronic Engine Controller #1 (PGN 61444)

Emulates engine telemetry with realistic startup and load sequences.

**Broadcast Interval:** 50ms (per SAE J1939-71)
**Simulated Parameters:**
* Engine Speed (RPM): 0 while off, ramps up on cranking, idles at 600, then
  tracks road speed and gear while driving - a 600 rpm idle floor up to the
  2300 rpm redline, dropping on each upshift (coherent with `hcan-ccvsd` speed
  and `hcan-etc2d` gear)
* Engine Torque: idle load, up to ~55% under acceleration (with jitter), 0 on braking
* Engine Starter Mode: Cranking -> Running

**Example:**
```bash
# Use default engine address (0x00)
hcan-eecd -i vcan-pt

# Custom address
hcan-eecd -i vcan-pt -a 0x01
```

#### `hcan-ccvsd` - Cruise Control/Vehicle Speed (PGN 65265)

Emulates vehicle motion and brake/clutch state on a repeating ~63-second drive
cycle.

**Broadcast Interval:** 100ms (per SAE J1939-71)
**Simulated Cycle:**
* Parked: 3s (brake depressed, 0 km/h)
* Acceleration: 40s (0 -> 87 km/h)
* Cruise: 8s (steady 87 km/h)
* Braking: 12s (87 -> 0 km/h, clutch + brake)

#### `hcan-dm1d` - Diagnostic Trouble Codes (PGN 65226)

Emulates active DTCs with lamp status in a 15-second cycle.

**Broadcast Interval:** 1000ms (per SAE J1939-73)
**Simulated States:**
* 0-5s: Healthy (all lamps off, no DTCs)
* 5-10s: Single fault (MIL on, SPN 190 / FMI 0)
* 10-15s: Multiple faults (MIL flashing, 2 DTCs)

#### `hcan-timedated` - Time/Date Server (PGN 65254)

Responds to time/date requests with system time.

**Example:**
```bash
# Server on address 0x90
hcan-timedated -i vcan-pt -a 0x90

# Client request (broadcast)
hcan-timedate-cli -i vcan-pt -a 0x80
```

#### `hcan-tecud` - Tractor ECU / Gateway Daemon

Multi-interface gateway with protocol translation.

**Features:**
* Claims addresses on multiple segments simultaneously
* ISO 11783-9 translation (J1939 -> IsoBUS WSM/WBSD)
* PGN-based filtering and routing
* TOML configuration file

**Configuration:** See `daemons/tecud/tecud.toml` for routing rules.

#### `hcan-cluster` / `hcan-clusterd` - MAN TGX Instrument Cluster

Visualize the simulated cab dashboard. Both decode the powertrain bus (engine
speed, road speed, coolant, fuel, gear, MAN tell-tales, DM1 diagnostics) into a
MAN TGX-style instrument cluster; the decoders are verified against frames
captured from a real MAN cluster.

* `hcan-cluster` renders a live terminal (ratatui) dashboard.
* `hcan-clusterd` is the headless daemon: it prints the dashboard once a second.

Point either at the segment carrying the engine/speed data. With the local test
topology that is `vcan-pt`:

```bash
# Live terminal dashboard
hcan-cluster -i vcan-pt

# Headless, prints the dashboard once a second
hcan-clusterd -i vcan-pt
```

There is no replay mode: feed it a live bus (the topology above, real hardware,
or a capture replayed onto a vcan with `canplayer`).

### 7. Debugging and Monitoring

**Check if J1939 kernel module is loaded:**
```bash
lsmod | grep can_j1939
# If not loaded:
sudo modprobe can-j1939
```

**Inspect address claims:**
```bash
# Filter for PGN 60928 (Address Claimed)
candump vcan-pt,0x18EEFF00:0x1FFFFFFF
```

**Decode specific PGNs:**
```bash
# Engine Controller (EEC1) - PGN 61444 (0xF004)
candump vcan-pt,0x0CF00400:0x1FFFFFF00

# Vehicle Speed (CCVS) - PGN 65265 (0xFEF1)
candump vcan-pt,0x18FEF100:0x1FFFFFF00
```

**Monitor with verbose output:**
```bash
# Run daemons with increased verbosity
./target/release/hcan-acd -i vcan-pt -a 0x80 -n 0x123 -v   # Info
./target/release/hcan-acd -i vcan-pt -a 0x80 -n 0x123 -vv  # Debug
```

**Check for address conflicts:**
```bash
# Multiple nodes claiming same address will trigger arbitration
# Watch the logs for "Collision detected" or "Yielding address"
```

## Production Deployment (systemd)

For production (Project Goal #1) you don't hand-write unit files or launch
daemons manually. You **describe the node once** in a `topology.toml` and let
`hcan-topology` generate hardened `systemd` units from it.

### Describe the node

A topology has two kinds of entry - `[group.*]` NAME identities (each claimed by
one `hcan-acd`) and `[unit.*]` daemon instances:

```toml
# A NAME identity claimed by an hcan-acd; function daemons bind it by NAME.
[group.engine]
device     = "vcan-pt"
j1939_name = "0x2000000000000100"
addresses  = "0x00"            # can-utils j1939acd -r syntax (single / list / range)

[unit.engine-eec]              # one systemd service
daemon = "eecd"
group  = "engine"              # binds --local-name; the group's acd claims

[unit.cab]                     # a fixed-address CF (static SA, no acd)
daemon  = "cabd"
address = "vcan-pt:21"         # IFACE:SA

[unit.tecu]                    # multi-segment gateway (one process, one acd/segment)
daemon = "tecud"
groups = ["tecu-pt", "tecu-iso"]
bridge = "tecu-bridge.toml"
```

See `tools/topology/examples/topology.toml` for a full example and
[`docs/address-claiming.md`](docs/address-claiming.md) for the NAME-group model.

### Generate and enable

```bash
# Preview the units:
hcan-topology generate topology.toml

# Install them (paths are generation-time BSP parameters, kept out of the
# portable topology.toml):
sudo hcan-topology generate topology.toml \
    --bin-dir /usr/bin --config-dir /etc/heavy-can --out /etc/systemd/system
sudo systemctl daemon-reload
sudo systemctl enable --now hcan-engine.target   # each group/gateway is a target
```

### What you get

Per group (or gateway): a `.slice` (one cgroup per ECU-group), a `.target` (the
enable/disable handle), the `hcan-acd` service, and the daemon services - each
under the hardened sandbox (`CAP_NET_RAW`-only, seccomp, `RestrictAddressFamilies=
AF_CAN AF_INET AF_INET6 AF_NETLINK`; `systemd-analyze security` ~ 1.3-1.6). The
`acd` starts **after** its data daemons, so they are bound and ready to transmit
the instant the address is claimed. The generated layout and the full sandbox
rationale are documented in
[`contrib/systemd/system/README.md`](contrib/systemd/system/README.md).

## Contrib Directory Overview

The `contrib/` directory contains deployment helpers and test scripts:

### `contrib/systemd/network/`

Pre-configured `systemd-networkd` files for persistent virtual CAN interfaces:

| File                              | Purpose                                               |
|-----------------------------------|-------------------------------------------------------|
| `80-vcan-pt.netdev` / `.network`  | **Powertrain segment** - Engine, brakes, transmission |
| `81-vcan-iso.netdev` / `.network` | **IsoBUS segment** - Implements, task controllers, VT |
| `82-vcan-cab.netdev` / `.network` | **Cab segment** - Joysticks, armrest controls         |

**Deployment:**
```bash
sudo cp contrib/systemd/network/*.{netdev,network} /etc/systemd/network/
sudo systemctl restart systemd-networkd
```

### `contrib/scripts/`

| Script                   | Description                                                              |
|--------------------------|-------------------------------------------------------------------------|
| `run-local-topology.sh`  | Launch a full multi-segment vehicle network for testing                 |
| `user-systemd-test.sh`   | Build + generate + run the units under `systemd --user` (rootless): `up` / `status` / `logs` / `down` |

**Features:**
* Starts 3 address claiming daemons (one per segment)
* Runs engine and vehicle speed emulators on powertrain
* Launches TECU gateway with ISO 11783-9 translation
* Graceful shutdown on `Ctrl+C`

**Usage:**
```bash
./contrib/scripts/run-local-topology.sh

# In another terminal, monitor traffic:
candump vcan-pt    # See raw engine data
candump vcan-iso   # See translated IsoBUS messages
```

## Network Emulation Details

For local testing, the `contrib/systemd/network/` directory contains
`systemd-networkd` configurations to create isolated virtual networks
representing the actual physical topology:

* **`vcan-pt`**: Powertrain (V-CAN) - Critical vehicle control
* **`vcan-iso`**: Implement / IsoBUS (I-CAN) - Agricultural implements
* **`vcan-cab`**: Cab Controls (T-CAN) - Operator interface

Traffic does **not** flow between these interfaces natively. A gateway daemon
(e.g., `hcan-tecud`) is required to bridge segments with filtering and protocol
translation.

See `contrib/systemd/network/README.md` for detailed deployment instructions.

## Development

### Memory Safety Guarantees

All application-level code (`daemons/`) is marked `#![forbid(unsafe_code)]`.
Raw FFI and kernel interaction is isolated to `core/heavy-can-core` and
verified with:

```bash
make test        # Runs all tests including Miri strict provenance checks
```

### Code Quality Pipeline

The project enforces strict quality gates:

```bash
make fmt         # rustfmt (nightly)
make lint        # clippy with -D warnings (unwrap/panic banned)
make audit       # cargo-deny license/security checks
make test        # All tests + doctests
```

### Adding New Daemons

1. Create new directory: `daemons/your-daemon/`
2. Use `#![forbid(unsafe_code)]` in `main.rs`
3. Use `clap` with `arg_required_else_help = true`
4. Add to workspace in root `Cargo.toml`
5. Binary name must be prefixed: `name = "hcan-your-daemon"`
6. Follow the existing pattern (see `hcan-eecd` as template)

### Testing on Real Hardware

To test with physical CAN interfaces:

```bash
# Replace vcan-pt with actual interface
sudo ip link set can0 type can bitrate 250000
sudo ip link set can0 up

# Run daemon on physical interface
./target/release/hcan-eecd -i can0
```

## Protocol Standards

This implementation references:

* **SAE J1939-71:** Vehicle Application Layer (PGN definitions)
* **SAE J1939-73:** Application Layer - Diagnostics
* **SAE J1939-81:** Network Management - Address Claiming
* **ISO 11783-9:** Tractor-ECU / IsoBUS gateway translation
* **ISO 11783-7:** Implement Messages (WSM, WBSD)

All PGN constants and scaling factors are transcribed literally from
specifications.

## License

This project is licensed under **LGPL-2.1-only** (GNU Lesser General Public License v2.1).

All components, including libraries and applications, use LGPL-2.1-only, which allows:
- Use in proprietary/commercial software
- Static and dynamic linking
- Distribution in binary form
- Modifications to this library must be shared under LGPL-2.1-only

See individual package `Cargo.toml` files for details.

## Contributing

Contributions must:
1. Pass `make all` without warnings
2. Not introduce `unsafe` code in daemons
3. Include tests for new functionality
4. Use `clap` for argument parsing (no custom parsers)
5. Follow spec-literal naming for PGN/SPN constants

## AI Transparency

The initial codebase was developed with the help of LLM tools, including Claude
Opus and Google Gemini.
