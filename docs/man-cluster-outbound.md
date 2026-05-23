# MAN cluster outbound proprietary - decode attempt

The MAN TGX/TGA instrument cluster (SA `0x17`) not only *consumes* the body
controller's tell-tale messages, it also *emits* its own proprietary-B PGNs.
This records an attempt to decode them from the available captures
(github.com/mihai-demian/truck) and, honestly, why it can't be finished yet.

## The two messages

| Frame | PGN | Cadence | Payload in **every** capture |
|---|---|---|---|
| `18FFA117` | 65441 (0xFFA1) | 1 Hz cyclic | `03 00 C3 00 4C 00 C0 FF` |
| `18FFA917` | 65449 (0xFFA9) | ~0.2 Hz (5 s) cyclic | `53 FF FF FF FF FF FF FF` |

Both are **cyclic status broadcasts** (steady rate, not event-triggered), and
both are **byte-for-byte identical across both capture files** - the 2024-04-15
run (~200 s) and the 2024-05-06 run.

## Why they can't be decoded from this data

Reverse engineering an undocumented message needs the payload to **change** while
you change something on the vehicle, so a bit can be tied to a function. Here
nothing changes: the truck was parked and no switches were toggled during either
capture. With zero variation, **any field assignment would be a guess**, so none
is made here (contrast the body-controller messages in `proprietary.h`, which the
original author *could* map because those bits moved).

`18FFA117` notably reuses PGN 65441 - the same number as the body controller's
`AUX_STAT_ZBR1` tell-tale message - but carries different content (bytes 2, 4, 6
are non-zero here, `0xFF`/unused there). It is a **distinct message**, told apart
only by source address (`0x17` cluster vs `0x21` body controller).

## Structural observations (hypotheses only - not asserted)

`18FFA117 = 03 00 C3 00 4C 00 C0 FF`
- Bytes 1, 3, 5 are `0x00`; bytes 0, 2, 4, 6 carry data; byte 7 is `0xFF`.
- Read as 2-bit fields (like the other MAN tell-tale PGNs), each data byte holds
  values from {`00`, `01`, `11`} - consistent with off / on / not-available
  status fields. This *suggests* a status/switch bitmap, but which switch maps to
  which field is unknown.

`18FFA917 = 53 FF FF FF FF FF FF FF`
- Only byte 0 (`0x53` = `0101_0011`) is meaningful; bytes 1-7 are `0xFF`
  (unused / not-available). A single active byte - perhaps a mode/state code or a
  small bitfield.

## What a decoding capture needs

This cluster is **display-only - it has no buttons or stalks of its own** (see
the bench photo). So these outbound PGNs are not user-input states; they are
status/heartbeat broadcasts whose content, if it moves at all, tracks *vehicle*
state, not switch presses. Decoding therefore means **stimulating the cluster and
diffing its reaction**, one input at a time, on a bench:

- feed engine speed (EEC1 / `hcan-eecd`) and sweep it - does a field track RPM?
- feed road speed (CCVS1 / `hcan-ccvsd`) and sweep - odometer / speed echo?
- feed / clear DM1 diagnostics (`hcan-dm1d`) - does a field reflect the
  warning-lamp or fault state the cluster is displaying?
- vary key-switch / ambient / air-pressure inputs
- toggle the backlight/dimming input if the harness exposes it

Diff `18FFA117` / `18FFA917` before/after each change; a field that flips names
itself. Our own simulator daemons make this a controlled experiment against the
real hardware. Until such a capture exists these PGNs are *recognized* (see
`man::pgn::MAN_PGN_65449_CLUSTER_A9`) but intentionally left undecoded.
