# TECU class roadmap

A staged plan to grow `hcan-tecud` from its current partial state into a
conformant tractor ECU (TECU) at each ISO 11783-9 classification level.

Authoritative sources: **ISO 11783-9:2002** clause 3 (classes and message sets),
**ISO 11783-7:2015** (message layouts / PGNs), **ISO 11783-5:2018** (address
claiming). PGNs below are cited from ISO 11783-7:2015 Annex B.

## How to read this

- The classes are **cumulative supersets**: Class 2 includes Class 1, Class 3 includes Class 2.
  Suffixes **N** (navigation) and **F** (front implement) are orthogonal add-ons
  that may be appended to any class (e.g. `2F`, `3N`).
- A TECU declares its class and per-facility capabilities in the **Tractor
  Facility response** (PGN 65033, B.24.3), which it sends on request. The
  declared facilities must match what the TECU actually does.
- Two data directions matter. Class 1/2 are **outbound broadcast**
  (tractor bus -> aggregate -> implement bus). Class 3 adds the **inbound command**
  path (implement bus -> validate -> tractor bus -> report acceptance).
- Each milestone below follows the repo pattern: a sans-IO core with unit tests
  plus a gated vcan smoke test. "DoD" = definition of done.

## Baseline (today)

`hcan-tecud` is a **partial Class 1** node: it aggregates six powertrain PGNs and
broadcasts four ISOBUS messages at 100 ms, and answers a Tractor-Facilities
request. See [payload-conformance.md](payload-conformance.md) for payload status.

| Capability | State |
|---|---|
| Aggregate EEC1/CCVS1/PTO/AHR1/WBSD/Lighting from tractor bus | yes |
| Broadcast WBSD (65096), rear PTO (65091), rear hitch (65093), lighting (65089) | yes |
| WBSD key-switch state (65096 byte 8) | yes |
| Tractor Facility response (65033) | yes - derived from the provided set; class from config |
| Address claiming on the implement bus | yes - delegated to `hcan-acd` (NAME bind) |
| Generic `REQUEST` (59904) responder | yes - answers every provided PGN; NACKs the rest |
| Multi-frame TP/ETP/BAM | yes - handled by the kernel j1939 stack (out of scope) |

## Foundation milestone (class-independent)

Prerequisites that every class relies on. Do these first.

- **F-1 Generic Request responder. done.** Answers `REQUEST` (59904) for any PGN
  the TECU provides (the four broadcasts + 65033) with the current value, and
  NACKs the rest. **Request-for-Address-Claimed (60928) is delegated to
  `hcan-acd`** (the TECU binds by NAME), so tecud does not answer it itself.
- **F-2 ACK/NACK. done (transmit).** Transmits the Acknowledgment PGN 59392
  (`protocols/j1939` `ack`) to NACK an unprovided PGN. *Interpreting* received
  ACK/NACK is only needed for the Class-3 command path and lands there.
- **F-3 Config-derived facilities. done.** The 65033 response is built from the
  `PROVIDED` table - one source of truth mapping each broadcast PGN to the
  facilities it implies - with the class taken from config (`tractor_class`),
  not a hand-maintained constant.
- **F-4 ISOBUS certification message** (64834, B.27) - optional but expected of a
  "real" node; declare compliance level. *Not yet done.*

DoD: a bus scanner requesting each supported PGN gets a valid reply or a NACK;
the 65033 facility bits equal the set of features the daemon has enabled. Met
(verified on vcan: request 65033 -> facilities, 65096 -> data, 61444 -> NACK).

## Class 1 - basic tractor measurements

> clause 3.4.2.2. "The minimum set of information shall include power management and
> lighting." Outbound broadcast only.

| Facility | Message (PGN) | State |
|---|---|---|
| Key switch state | Wheel-based speed/distance **65096** byte 8 | yes |
| Max time of tractor power; maintain-power request | **Maintain power 65095** (B.4) | yes - max-time in WBSD byte 7; 65095 honored |
| Wheel-based implement speed | **65096** | yes |
| Ground-based implement speed | **Ground-based speed/distance 65097** (B.2) | yes - forwarded from a PT-bus source |
| Engine speed @100 ms | forward engine speed (ISO 11783-8 / EEC1 61444) | yes - re-broadcast on the ISOBUS |
| Rear hitch position + in-work | **Rear hitch status 65093** (B.7) | yes |
| Rear PTO output shaft speed + engagement | **Rear PTO 65091** (B.9) | yes |
| Lighting (turn/marker/stop/rear-work) | **Lighting command 65089** (B.18) | yes |
| Language-specific parameter storage | **Language command 65039** (B.21) | yes - config-driven, broadcast + served |

**Tasks to close Class 1**

- **C1-1 Ground-based speed/distance (65097). done.** New `Gbsd` payload in
  `protocols/iso11783` (mirrors WBSD's speed/distance encoding, B.2). The TECU
  aggregates a ground-speed source (a radar/GNSS sensor's GBSD) from the PT bus
  and re-broadcasts it, declaring the `SpeedGroundBased` facility; it stays "not
  available" (not fabricated from wheel speed) when no source is present.
  Verified on vcan: injecting a GBSD on `vcan-pt` forwards it to `vcan-iso`, and
  65033 byte 1 gains the ground-speed bit (`0x24` -> `0x27`).
- **C1-2 Maintain power (65095). done.** Spec-verified against ISO 11783-7
  (B.4 / A.12-A.14): the **max time of tractor power** is a WBSD **byte 7** field
  (A.12, SPN 1866, 1 min/bit), not a separate message - the TECU advertises it
  there (config `max_power_time_min`, default 2). The **Maintain Power** message
  (65095) is implement->tractor; the TECU receives it (new `MaintainPower`
  payload) and records the ECU/actuator-power requests (A.13/A.14). Declares the
  `PowerMaxTimeTractorPower` and `PowerMaintainPower` facilities. Verified on
  vcan: WBSD byte 7 = 0x02, a 65095 request is honored/logged, 65033 byte 1
  gains the two bits. *Driving the actual power hold via `pdmd` is a follow-up.*
- **C1-3 Forward engine speed. done.** The aggregated EEC1 engine speed is
  re-broadcast on the implement bus as EEC1 (61444) at 100 ms and is
  request-answerable; the `SpeedEngine` facility is declared. Verified on vcan:
  idle 600 rpm appears on `vcan-iso` as `0CF00480 ... C0 12 ...`.
- **C1-4 Language command (65039). done.** New `LanguageCommand` payload in
  `protocols/iso11783` (B.21): 2-char language code + decimal/time/date/units.
  The TECU stores it (from `language` config, metric defaults), broadcasts it,
  answers a request for it, and declares the `LanguageCommandStorage` facility.
  The language code (bytes 1-2 ASCII) is spec-solid; the format/units sub-field
  bit positions follow the published layout with cited SPNs, default "no action",
  and are flagged for spec verification. Verified on vcan: `18FE0F80 64 65 ...`
  ("de") broadcast, and 65033 byte 2 gains the language bit (`0xF0` -> `0xF4`).
  *Receiving/updating from a VT (re-broadcast on change) is a later inbound-path
  item.*
- Depends on Foundation **F-1/F-3**.

DoD: on a vcan implement bus, a class-1 checklist - key switch, wheel + ground
speed, engine speed, rear hitch, rear PTO, lighting, language - is all observable
via broadcast and/or request, and 65033 declares exactly those facilities.

## Class 2 - full measurement set

> clause 3.4.2.3. Class 1 plus distance/direction, draft, full lighting, aux-valve
> status. Still outbound only.

**Class 2 is complete** - the example config declares `tractor_class = 2`.

| Added facility | Message (PGN) | State |
|---|---|---|
| Time and date | **Time/Date 65254** (B.1) | yes - broadcast from the system clock |
| Ground-based distance **and direction** | **65097** | yes - direction added; forwarded |
| Wheel-based distance **and direction** | **65096** | yes - direction added |
| Rear draft | **65093** | yes |
| Full (non-tractor) implement lighting set | **Lighting command 65089 / lighting data 65088** (B.18/B.19) | yes - full command forwarded + lighting data |
| Auxiliary valve status (estimated/measured) | **Aux valve N flow 65040/65056 ...** (B.11/B.12) | yes - valve 0 forwarded |

**Tasks to close Class 2**

- **C2-1 Direction fields. done.** Wheel-based (A.10) and ground-based (A.7)
  machine direction added to the WBSD/GBSD payloads (byte 8 bits 1-2), aggregated
  from the PT bus and re-broadcast; declares the distance + direction facilities.
- **C2-2 Time/Date (65254). done.** Broadcast from `TimeDatePacket::from_system_time()`
  (the `timedated` core), threaded into `build_broadcast_frames` so it stays pure;
  request-answerable; declares `TimeDate`.
- **C2-3 Full lighting set + Lighting data (65088). done.** `LightingCmd` gained
  the complete B.18 `Lamp` map; the TECU forwards the command verbatim (all 32
  fields) and derives Lighting Data (65088), the actual lamp state.
- **C2-4 Aux valve status. done.** New `AuxValveFlow` payload; the TECU forwards
  aux valve 0 estimated (65040) + measured (65056) flow and declares
  `AuxValveStatus`. Extending to more valves is 65040+N / 65056+N.

DoD: a class-2 implement can read distance+direction, time/date, draft, full
lighting, and aux-valve status; 65033 declares the class-2 facility bits. Met
(verified on vcan via `hcan-tecu-cli facilities` -> Class 2 with all bits).

## Class 3 - accept implement commands

> clause 3.4.2.4. Class 2 plus **command reception**: rear hitch, PTO and aux-valve
> control, with the ability to NACK. This adds the entire inbound direction.

| Added capability | Message (PGN) | State |
|---|---|---|
| Rear hitch position command | **Hitch & PTO commands 65090** (B.10) | no |
| Rear PTO set-point + engagement command | **65090** (B.10) | no |
| Auxiliary valve command | **Aux valve N command 65072 ... 65087** (B.13/B.17) | no |
| Tractor control mode command + response | **65035 / 65034** (B.24.1/B.24.2) | no |
| Command acceptance / limit / exit reporting | request-status, limit-status, exit-code fields in **65091/65093** | partial - fields modeled, nothing drives them |
| Command refusal | ACK/NACK **59392** (Foundation F-2) | no |

**Tasks to close Class 3**

- **C3-1 Command RX + validation.** Receive 65090 (and aux 65072...) on the implement
  bus; range/authority/interlock checks; safe rejection path.
- **C3-2 Redirect to tractor bus.** Re-source accepted commands onto the tractor
  bus under the TECU's SA (this is the clause 3.2.3 inbound gateway leg).
- **C3-3 Acceptance reporting.** Drive the already-modeled fields: PTO engagement/
  mode **request status** (A.20.23-25), **shaft-speed limit status** (A.20.26),
  **exit/reason code** (A.20.28); hitch **position-limit status** (A.19.12) and
  **exit/reason code** (A.19.14). Emit the Tractor control command **tractor
  response** (65034).
- **C3-4 NACK.** Refuse un-actionable commands via 59392 and/or the limit/exit
  codes.
- Hard dependency on Foundation **F-2** and on a real safety review (clause 3.7): a
  command path that moves a hitch/PTO must fail safe.

DoD: an implement commanding a rear-hitch position or PTO set-point sees the
tractor act (on vcan, the redirected command appears on the tractor bus) and
receives acceptance via 65034 + the status fields, or a NACK; refused/limited
commands are reported, never silently dropped.

### Command-sink seam (design)

Class 3 reverses the data direction, so it gets its own structural seam - the
**mirror of the outbound path**. The `iso11783_9` plugin is now split by concern
(`aggregate` / `facilities` / `broadcast` / `io`); Class 3 adds one module,
`command`, that is the inverse of `aggregate`+`broadcast`:

| Outbound (Class 1/2, done) | Inbound (Class 3) |
|---|---|
| `aggregate`: PT frame -> `TractorState` (pure) | `command::ingest`: ISOBUS command PGN -> `ImplementCommand` (pure decode) |
| `broadcast`: `TractorState` -> ISOBUS frames (pure) | `command::authorize`: `(ImplementCommand, &TractorState)` -> `CommandOutcome` (pure decision) |
| `io`: sockets + transmit on ISOBUS | `io`: emit re-sourced command on the **PT** bus, or NACK on the ISOBUS |

The decision core stays sans-IO and unit-testable, exactly like
`build_broadcast_frames`:

```rust
enum CommandOutcome {
    /// Accepted: re-source this command onto the PT bus (C3-2), and stamp the
    /// acceptance/limit status into TractorState for the next broadcast (C3-3).
    Actuate { pgn: u32, bytes: [u8; 8], status: AcceptanceStatus },
    /// Refused: NACK via 59392 and/or the A.19/A.20 limit-exit codes (C3-4).
    Refuse { reason: RefusalCode },
}

fn authorize_command(cmd: ImplementCommand, st: &TractorState) -> CommandOutcome;
```

Four design decisions this seam pins down, so C3-1...C3-4 are mechanical:

1. **This is the production-reuse mirror of the `Source` seam.** A `*Source`
   feeds *physical values in* (sim model today, real sensor later). The command
   sink sends *commands out to an actuator*: in the sim the emitted PT command is
   consumed by an actuator daemon (`hitchd`/`ptod`), which moves its model; in
   production the identical PT frame reaches the real hitch/PTO ECU. The TECU code
   is the same either way - only the far end of the PT bus differs. No new trait
   is needed on the TECU side: the "sink" is simply a correctly-sourced PT-bus
   transmit.

2. **The PT socket must gain a properly-sourced TX.** `send()` works on the
   existing PT socket (the RX `SO_J1939_FILTER` does not gate transmit), but that
   socket is bound `NO_ADDR` for promiscuous aggregation, so a command sent from it
   would not carry the TECU's identity. Add a **dedicated PT-TX socket bound by the
   TECU's PT-side NAME** (the address `hcan-acd` claimed - `0xFB` in the example
   config), mirroring how the ISO socket already binds by `Identity`. Keeping the RX
   aggregator promiscuous and the TX socket identity-bound is the clean split; it is
   the clause 3.2.3 inbound-gateway leg (re-sourcing under the TECU's SA).

3. **Acceptance reporting is half-automatic.** Because an accepted command
   actuates the (sim or real) ECU, whose status re-enters through `aggregate` and
   goes back out through `broadcast`, the loop closes on its own for the analog
   value. The seam only has to drive the *explicit* status fields - PTO/hitch
   request-status (A.20.23-25 / A.19.12), limit status (A.20.26), exit/reason code
   (A.20.28 / A.19.14) - which `authorize` returns as `AcceptanceStatus` and the
   next `broadcast` stamps into 65091/65093, plus the 65034 tractor response.

4. **Fail-safe is the default outcome (clause 3.7).** `authorize_command` returns
   `Refuse` on anything it cannot positively validate - parse failure, out-of-range
   set-point, missing/unknown interlock state (e.g. key-off, or motion above a
   safe-actuation speed threshold). A command that would move a hitch or PTO is
   never actuated on uncertainty; refusal is always reported, never a silent drop.

The client side gets a `command` subcommand in `hcan-tecu-cli` to inject 65090 /
aux-valve commands and observe the acceptance/NACK, so the whole leg is
dogfoodable on vcan exactly like the outbound path was.

## Suffix N - navigation

> clause 3.4.2.5. Append `N` when the TECU provides navigation data (needs a GPS/DGPS
> source on the tractor).

- **N-1** Navigation messages (ISO 11783-7 B.5): high-output position, position
  data, pseudo-range noise statistics. New payloads + a GNSS source.
- **N-2** Optionally the guidance system messages (B.26, 44288/44032) if the TECU
  participates in guidance.
- DoD: nav PGNs broadcast from a GNSS feed; 65033 class string carries `N`.

## Suffix F - front-mounted implement

> clause 3.4.2.6. Append `F` for front hitch/PTO. Mirrors the rear facilities.

- **F-1** Front hitch status (65094, B.6) + front PTO (65092, B.8) + front draft -
  the front analogues of C1/C2 rear work.
- **F-2** Front command fields in 65090 (front hitch position / PTO speed /
  engagement commands) - the front analogue of C3.
- DoD: front facilities broadcast and (for `3F`) commandable; 65033 carries the
  front facility bits and the class string carries `F`.

## Beyond the classes - implement-bus citizenship

Not a numbered class, but required for a TECU to be genuinely *usable* on a real
ISOBUS (clause 3.2/clause 3.3): the tractor must appear "the same as any other ECU on the
implement bus."

- **Working set** (B.23): announce the tractor set via Working Set Master (65037)
  and Member (65036) messages so the tractor is addressable as a working set.
- **Virtual Terminal client** (ISO 11783-6): present a tractor screen/object pool
  on the VT.
- **Task Controller client** (ISO 11783-10): expose tractor process data to the TC.
- **Diagnostics passthrough**: forward tractor DM1/DM2 (payloads exist in
  `protocols/j1939`) to the implement bus.

These are large and can trail the class work; a class-3 TECU is functionally
useful for hitch/PTO control before VT/TC land.

## Suggested sequencing

1. **Foundation** (F-1...F-3) - unblocks conformant request/response and honest
   facility reporting; small and self-contained.
2. **Finish Class 1** (C1-1...C1-4) - closes the class the daemon already claims.
3. **Class 2** (C2-1...C2-4) - measurement completeness; low risk (still outbound).
4. **Class 3** (C3-1...C3-4) - the inbound command path; highest value and highest
   risk (safety). Gate behind a safety review.
5. **N / F** add-ons and **citizenship** (working set -> TC -> VT) as needed.
