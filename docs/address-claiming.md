# Address Claiming & NAME Groups

This document explains how the `heavy-can-utils` daemons obtain and share a
J1939 source address, and why a burst of "Cannot assign requested address"
warnings at startup is expected rather than a fault.

## Concepts

- **NAME** - every J1939 Controller Application (CF) is identified by a 64-bit
  NAME. The NAME is the stable identity; the 8-bit **source address (SA)** is
  merely a transient handle that is negotiated on the bus.
- **Function daemon** - a daemon that emits/consumes a specific set of PGNs
  (`hcan-eecd`, `hcan-ccvsd`, `hcan-ptod`, `hcan-hitchd`, `hcan-cabd`, ...). It is
  bound to a NAME with `--local-name <NAME>` and has **no** address of its own.
- **`hcan-acd`** - the Address Claiming Daemon. It runs the SAE J1939-81
  claim/defend protocol (PGN 60928) for one NAME on one interface.

## The NAME-group model

A single logical ECU is usually assembled from several function daemons that
**share one NAME**. Exactly one `hcan-acd` per NAME claims and defends the
address for the whole group:

```
vcan-pt (Powertrain segment)
|-- hcan-acd    --name 0x2000000000000100 --address 0x00   # claims + defends 0x00
|-- hcan-eecd   --local-name 0x2000000000000100            # engine PGNs
|-- hcan-ccvsd  --local-name 0x2000000000000100            # vehicle speed
`-- hcan-ptod   --local-name 0x2000000000000100            # PTO
```

All four daemons transmit from source address `0x00` once the claim is in place.

### One `acd` per NAME, per segment

Address claiming is **per interface**. A service that lives on more than one
segment needs a NAME and its own `hcan-acd` **on each segment**. For example a
gateway (TECU) present on both the powertrain and IsoBUS runs two claims:

```
hcan-acd --interface vcan-pt  --name 0x2100000000000137 --address 0xFB
hcan-acd --interface vcan-iso --name 0x2100000000000137 --address 0x80 --range 128-247
```

## Why sharing works: the kernel holds the claim, not the socket

The Linux `CAN_J1939` stack maintains the NAME<->address mapping **globally per
network interface** (`priv->ecus` / `priv->ents` in `net/can/j1939`), not per
socket. Key consequences:

- The mapping is built from **Address Claimed messages seen on the bus**.
  A host-sent claim is processed on the receive path via CAN echo, so
  `hcan-acd` establishing a claim updates the same global table every other
  socket reads from.
- A claim becomes usable only after the kernel's **250 ms address-map timer**
  fires (`j1939_ecu_timer_start` -> `j1939_ecu_map_locked`).
- On transmit, a socket bound with a NAME resolves its source address via
  `j1939_name_to_addr()`. If the NAME is not yet mapped, the send is rejected
  with `EADDRNOTAVAIL`.

Because the claim lives in the kernel, **`hcan-acd` does not need to keep a
socket bound to the address**, and the function daemons do **not** each perform
their own claim. They only need to be bound to the NAME on the same interface
while some `hcan-acd` holds the claim.

> `hcan-acd` must keep running for as long as the NAME is in use - it answers
> Requests for Address Claimed and defends the address against contenders. If it
> exits, the group keeps the last mapping until something on the bus forces a
> re-arbitration, but nothing will defend the address anymore.

## Expected startup transient

Bringing a group up from cold takes roughly **one second** before any function
daemon can transmit:

| Step | Duration |
|------|----------|
| Initial Request for Address Claimed + response round-trip | bus-dependent |
| J1939 contention wait (`SAE_J1939_ACD_WAIT_TIME_MS`) | 250 ms |
| Kernel address-map timer (`j1939_ecu_map_locked`) | 250 ms |

Until the claim is mapped, function daemons that try to transmit log:

```
Send error: Cannot assign requested address (os error 99). Retrying on next tick.
```

This is **normal**. The daemons retry every tick and begin transmitting
automatically once the claim lands - a short burst of these warnings at startup
is expected.

## Troubleshooting

- **Warnings stop within ~1 s -> healthy.** The claim completed; the group is
  transmitting.
- **Warnings never stop -> no claim for that NAME on that interface.** Check that
  an `hcan-acd` is running with the *same* `--name` on the *same* `--interface`
  as the function daemons, and that it is not stuck in arbitration (address
  exhausted / losing to a lower NAME).
- **Inspect claims on the wire:**

  ```bash
  candump -x vcan-pt,18EEFF00:1FFFFF00   # PGN 60928 Address Claimed
  ```

## References

- SAE J1939-81 - Network Management (Address Claiming)
- Linux kernel: `Documentation/networking/j1939.rst`,
  `net/can/j1939/address-claim.c`, `net/can/j1939/bus.c`
- [`iso11783-5-conformance.md`](iso11783-5-conformance.md) - clause-by-clause
  conformance of `hcan-acd`, and the tracked conformance gaps
