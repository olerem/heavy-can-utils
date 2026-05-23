# Payload conformance - J1939 / ISO 11783 message encodings

This records the spec-verification of the payload encoders (`protocols/j1939`,
`protocols/iso11783`) used by the daemons, and the resulting defect log. Method:
each field checked against its authoritative standard -
J1939-71:2008 for generic J1939 messages, **ISO 11783-7:2015 (FDIS)** for the
ISOBUS tractor-ECU messages `tecud` broadcasts. Findings visually confirmed
against the rendered spec pages, not only the PDF text layer.

Status legend: OK = verified/fixed, WARN = open defect, TODO = pending verification.

## Verified correct (with spec-anchored tests)

| Payload | PGN | Spec | Notes |
|---|---|---|---|
| `TimeDatePacket` | 65254 | J1939-71 clause 5.3 | after the offset fix below |
| `Wbsd` | 65096 | ISO 11783-7 A.8/A.9 | speed 1 mm/s, distance 1 mm per bit OK |
| `Ccvs1` | 65265 | J1939-71 SPN 84/70/597/598 | 1/256 km/h; discretes at 1.3/4.5/4.7 OK |
| `Eec1` | 61444 | J1939-71:2008 | speed bytes 4-5 @0.125 rpm (SPN 190); torque byte 3 @1%/-125 (SPN 513); starter mode byte 7.1 (SPN 1675) OK |

## Fixed defects

- **F1 - Time/Date local offset missing -125 bias** (`TimeDatePacket`). SPN
  1601/1602 encode raw = physical + 125; the code cast the signed offset straight
  to `u8`. Fixed in `encode/decode_local_offset`. (commit `8cffbe0`)
- **F2 - WBSD/CCVS1 range spill.** Over-range speed spilled into the reserved
  error/NA codes instead of clamping to max (J1939 clause 5.1.4). Clamped. (`813c908`)
- **F3 - WBSD distance overflow.** Distance did not wrap at the 4 211 081.215 m
  field limit (ISO 11783-7 A.9). Now wraps. (`813c908`)
- **F4 - `tecud` single-priority broadcast.** All ISO broadcasts went out at the
  socket default (6); each now uses its standard default (WBSD/AHR1/TF/rear-PTO
  = 3, LIGHTING = 4, PTO/VEP1 = 6). (`813c908`)

## Open defects

These are **structural**: wrong PGN and/or wrong byte layout for an ISO 11783-7
message. The field *encodings* are individually fine; the messages are assembled
wrongly. They likely passed bench testing only because the project's own
simulator daemons emit the same wrong structs, so `tecud` loops them back
consistently - but the frames would not interoperate with a real ISO 11783-7
tractor or implement.

### D1 - Rear PTO: wrong PGN and byte layout FIXED

`Pto` re-modeled as the ISO 11783-7 B.9 rear-PTO message: PGN 65091, speed at
bytes 1-2, engagement at byte 5 bits 7-8, priority 3, with speed clamped to the
data range. `ptod` and `tecud` (RX match + TX build) updated. Spec-anchored tests
added. Was:

`Pto` claimed PGN 65264 (that is the *J1939-71* PTO Info message - oil temperature
in byte 1). The ISOBUS rear-PTO message is **ISO 11783-7:2015 B.9, PGN 65091**:

| | ISO 11783-7:2015 B.9 (65091) | `Pto` (code) |
|---|---|---|
| PGN | 65091 | 65264 |
| Rear PTO output shaft speed | **bytes 1-2**, 0.125 rpm/bit | bytes 2-3, 0.125 rpm/bit |
| Rear PTO engagement | **byte 5, bits 7-8** (A.20.8) | byte 1, bits 0-1 |

**Fix:** re-model as the ISO 11783-7 rear-PTO message - PGN 65091, speed at bytes
1-2, engagement (A.20.8: 00 disengaged / 01 engaged / 10 error) at byte 5 bits
7-8; leave the mode/economy/request-status sub-fields "not available". Update
`tecud` RX match + TX build and the `ptod` simulator.

### D2 - VEP1 carries a fabricated key-switch field FIXED

Removed key-switch from `Vep1`; added it to `Wbsd` byte 8 bits 3-4 (A.11). On the
ISOBUS, `tecud` now broadcasts key-switch in WBSD and reads it from a WBSD on the
powertrain bus; `cabd` emits it via WBSD (keeping VEP1 for battery) and `pdmd`
reads it from WBSD. Spec-anchored test added. Was:

`Vep1` writes a 2-bit "key switch state" into byte 1 of PGN 65271, but byte 1 is
**Net Battery Current (SPN 114)**; VEP1 has no key-switch field. (Its battery
potentials, SPN 168/158 at bytes 5-6 / 7-8, 0.05 V/bit, are correct.) Key-switch
state belongs in **ISO 11783-7 WBSD byte 8, bits 3-4 (A.11)** - which `Wbsd`
already sends but leaves `0xFF`.

**Fix:** remove key-switch from `Vep1`; add it to `Wbsd` (byte 8 bits 3-4); have
`tecud` read/write `key_switch` via WBSD.

### D3 - Lighting command: wrong PGN and byte layout FIXED

`LightingCmd` claims PGN 64931 (that is *J1939-71 EEC6*, turbocharger control).
The ISOBUS lighting command is **ISO 11783-7:2015 B.18, PGN 65089**, an 8-byte
message with a fixed lamp map:

| Lamp group | ISO 11783-7:2015 B.18 (65089) | `LightingCmd` (code) |
|---|---|---|
| headlights (high/low/alt/DRL) | byte 1 | - |
| turn signals (left/right) | byte 2 | byte 1 |
| stop lights (left/right/centre) | byte 3 | byte 1 / byte 2 |
| marker/position | byte 4 | byte 1 |
| work lights | bytes 5-8 | byte 2 |

**Fix:** re-modelled as the ISO 11783-7 lighting command - PGN 65089 with the
B.18 byte map. `LightingCmd` now exposes turn (byte 2), stop (byte 3), marker
(byte 4) and rear-work (byte 5) lamps as 2-bit commands; the rest stay 0xFF
"don't care". `tecud`, `cabd` and `pdmd` updated to 65089. Verified on the wire:
`cabd` emits `10FE41...`/`18FE41...` with turn signals in byte 2, stop in byte 3,
marker in byte 4 - no more `FDA3` (64931). Spec tests in `lighting_cmd.rs`.

### D4 - Tractor facilities response: wrong PGN (and collides with lighting) FIXED

`ISO_11783_PGN_65089_TRACTOR_FACILITIES = 65089` is wrong: **65089 is the Lighting
Command** (B.18). The tractor facility response message is **ISO 11783-7:2015
B.24.3, PGN 65033** (0xFE09), an 8-byte bit-mapped message: byte 1 tractor class +
classification-1 facilities (key switch / max power time / maintain power /
wheel- and ground-based speed), byte 2 hitch info, byte 3 time-date, etc.
(A.27.4/A.27.5).

Because of the collision, `tecud` today:
- responds to a request for **65089** (which is a *lighting-command* request, not
  a facilities request), and
- sends its facilities payload **on 65089** (the lighting PGN).

Also the `TractorFacilities` payload (`set_pto_support`/`set_hitch_support`/...)
does not match the B.24.3 classification bit-map and needs re-layout.

**Fix (with D3):** moved tractor facilities to **PGN 65033** with the full B.24.3
classification bit-map (`Facility` enum -> `(byte, bit)` slots); freed **65089**
for the lighting command (D3). `tecud`'s request handler now answers a request
for 65033 and declares its class-1 facilities. Verified on the wire: a request
for 65033 (`18EAFF...#09FE00`) draws a `0CFE09...` response with bytes
`24 F0 02 00 ...` - byte 1 `0x24` = wheel-based speed + key switch, byte 2 `0xF0`
= rear hitch position/in-work + rear PTO speed/engagement, byte 3 `0x02` =
lighting full set. Spec tests in `tractor_facilities.rs`.

### D5 - AHR1 rear-hitch in-work at the wrong bits FIXED

`Ahr1` placed the rear-hitch in-work indication at byte 2 **bits 3-4** and
labelled it SPN 1883. Per ISO 11783-7:2015 B.7 (PGN 65093) it belongs at byte 2
**bits 8-7**, and its SPN is **1877** (1883 is actually rear-PTO speed). Byte 1
(position, SPN 1873, 0.4 %/bit) was already correct. Fixed the bit shift (3 -> 6),
the SPN label, and the wire-byte tests. Verified on the wire: an injected in-work
AHR1 (`...FE45...#FA 7F ...`) is aggregated and re-emitted by `tecud` as
`0CFE45... FA 7F ...` - in-work at bits 8-7. Consumers call the accessor, so no
caller changes were needed.

### D6 - Rear-PTO set point not exposed FIXED

`Pto` implemented the measured speed (bytes 1-2) and engagement (byte 5) but not
the **rear PTO output shaft speed set point** at bytes 3-4 (ISO 11783-7 B.9 /
A.20.4, SPN 1885, 0.125 rpm/bit). Leaving the field "not available" was valid but
incomplete. Added `set/get_rear_pto_output_shaft_speed_set_point` with a
spec-anchored test; daemons may populate it (they currently emit "not available").

### D7 - Complete the B.7/B.9 field maps DONE

With the structural defects closed, both messages were fully modelled to their
Annex-A field maps so any field is addressable rather than left as a fixed pad:

- **`Pto` (B.9)** - added rear PTO **mode** (A.20.10), **economy mode** (A.20.12),
  **engagement request status** (A.20.23), **mode/economy request status**
  (A.20.24/25), **shaft speed limit status** (A.20.26, 3-bit), and **exit/reason
  code** (A.20.28, 6-bit) across bytes 5-7.
- **`Ahr1` (B.7)** - added **position limit status** (A.19.12, 3-bit), **nominal
  lower link force** (A.19.10, 0.8 %/bit / -100 % offset), **rear draft** (A.19.8,
  10 N/bit / -320 000 N offset, bytes 4-5), and **exit/reason code** (A.19.14,
  6-bit).

A shared `set_field/get_field` bit-packer places each field without disturbing
its neighbours; unset fields stay at the 0xFF "not available" default.
Spec-anchored bit-packing and scaling tests added to both payloads.

**Daemon wiring.** The simulators now drive a realistic subset of the new fields:

- `ptod` reports rear PTO **mode = 540 r/min** and **economy = disengaged** on
  every frame (byte 5 = `0x03` disengaged / `0x43` engaged). Verified on vcan.
- `tecud` carries rear **draft** (A.19.8) and **nominal lower link force**
  (A.19.10) from the PT-bus AHR1 through to the ISOBUS AHR1. Values outside the
  data range are treated as not-available (`NaN` in `TractorState`) so a
  missing/NA input stays NA on re-broadcast instead of being clamped to a real
  reading. Verified on vcan: with no input the frame is `...FE45... FA FF FF FF FF...`
  (draft/force NA); after an injected AHR1 (draft 12 000 N, force 40 %) it becomes
  `...FE45... 7D 7F AF B0 81 ...`.

## Pending verification

- *(none - all payloads on the `tecud`/simulator path have been spec-checked.)*

## Notes

- `Pto`, `LightingCmd` and `Ahr1` are ISO 11783-7 messages but currently live in
  `protocols/j1939`. Moving them to `protocols/iso11783` alongside `Wbsd` would
  match the standard they belong to (optional cleanup).
- The RX (powertrain-bus) side and the TX (ISOBUS) side of `tecud` currently
  share one struct/PGN per message. If the internal bus is genuinely J1939 while
  the ISOBUS is ISO 11783, those may need to diverge - out of scope here, but
  worth deciding when the RX simulators become functional.
