# Systemd units for heavy-can-utils

Service units are **generated from a node topology**, not hand-written. Describe
the node once in a `topology.toml` (`[group.*]` NAME identities + `[unit.*]`
daemon instances) and let `hcan-topology` emit the hardened `.service`, `.target`,
and `.slice` files. See `tools/topology/` (schema, example, and the generator)
and `docs/address-claiming.md` for the underlying model.

## Generate and install

```bash
# Preview to stdout:
hcan-topology generate topology.toml

# Write units into place (needs root for /etc/systemd/system):
sudo hcan-topology generate topology.toml \
    --bin-dir /usr/bin \
    --config-dir /etc/heavy-can \
    --out /etc/systemd/system
sudo systemctl daemon-reload

# Each group / gateway is a target you enable as a whole:
sudo systemctl enable --now hcan-engine.target
```

Absolute paths (`--bin-dir`, `--config-dir`) are **generation-time** parameters,
so the `topology.toml` itself stays portable across BSPs.

## What the generator emits (and why)

Per group (or gateway) it writes a `.slice`, a `.target` (the enable/disable
handle), the `acd` service, and the daemon services - each with the sandbox
below. Two structural choices worth knowing:

- **A per-group `.slice`** - one cgroup per ECU-group for resource accounting and
  collective lifecycle (auto-nested under a common `hcan.slice`).
- **`acd` starts *after* its data daemons** - the daemons bind their NAME and sit
  in their retry loop first, so they transmit the instant the address is claimed
  (no post-claim latency). Coupling stays loose: the target `Wants=` everything,
  with no `Requires=`/`BindsTo=`, so an `acd` restart doesn't drop the daemons.

## The sandbox baseline

Every generated service runs under least privilege - **exactly one capability,
`CAP_NET_RAW`** (to open `AF_CAN`/`CAN_J1939` sockets): no root, no
`CAP_NET_ADMIN` (link bring-up is delegated to `systemd-networkd`, see
`../network/`), no `CAP_SYS_TIME` (`timedated` only *reads* the clock). Plus
`DynamicUser`, `NoNewPrivileges`, strict filesystem/kernel isolation, a seccomp
allow-list, and - the non-obvious, empirically tuned line -
`RestrictAddressFamilies=AF_CAN AF_UNIX AF_INET AF_INET6 AF_NETLINK`:

- `AF_CAN` is mandatory - without it socket creation fails with `EAFNOSUPPORT`.
- `AF_INET`/`AF_INET6` are **also** required: glibc's `if_nametoindex()` resolves
  the interface via a `SIOCGIFINDEX` ioctl on an AF_INET socket. Allowing only
  `AF_CAN AF_NETLINK` makes every daemon fail at startup with *"Interface not
  found"*. Actual IP traffic is still blocked by `IPAddressDeny=any`.
- `AF_UNIX` is needed for the systemd notify socket (`sd_notify`) - without it a
  `Type=notify` daemon can't report `READY=1`/watchdog pings and systemd fails it.

## Readiness & watchdog

All daemons implement `sd_notify`, so their services are generated as
`Type=notify` with `WatchdogSec=`: each signals `READY=1` once up and pings the
watchdog from its work loop (the `acd`/`timedated` epoll loops, the `run<C>`
emitter daemons, and `tecud` via `supervise`), so a **hang** (not just a crash)
is turned into a restart. `systemctl status` shows a live `Status:` line where
the daemon sets one (e.g. `acd`: `address 0x80`).

`PrivateDevices=yes` is safe because CAN is a socket family, not a `/dev` node
(and `acd`'s RTxD randomness uses the `getrandom(2)` syscall, so it needs no
`/dev` either). `systemd-analyze security` rates the generated units ~1.3-1.6
("OK").

> **On `CAP_NET_RAW`:** on modern kernels a `CAN_J1939`/`CAN_RAW` socket often
> opens with no capabilities at all; the baseline grants `CAP_NET_RAW` as the
> portable default (real hardware CAN, promiscuous mode, some filter options can
> require it). If your deployment works without it, tighten
> `CapabilityBoundingSet=`/`AmbientCapabilities=` to empty.

> **`timedated` exception:** if a future `timedated` starts *setting* the host
> clock from J1939, that unit alone needs `CAP_SYS_TIME` (in both
> `CapabilityBoundingSet=` and `AmbientCapabilities=`) and `@clock` removed from
> the syscall deny-list. No other daemon should gain a capability beyond
> `CAP_NET_RAW`.

## Verifying

```bash
hcan-topology generate topology.toml --out /tmp/units
systemd-analyze verify   /tmp/units/hcan-engine-acd.service
systemd-analyze security /tmp/units/hcan-engine-eec.service
```
