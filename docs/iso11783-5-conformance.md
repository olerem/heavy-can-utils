# ISO 11783-5:2018 Conformance - Address Claiming Daemon (`acd`)

This document records how `hcan-acd` conforms to the address-claiming procedure
of **ISO 11783-5:2018** (harmonized with SAE J1939-81), which behaviour is
implemented, and the known gaps. It is a living conformance record: the
[Gaps & roadmap](#gaps--roadmap) section is the tracker for outstanding work.

Clause numbers refer to ISO 11783-5:2018. The standard itself is copyrighted and
is **not** included in this repository; only clause numbers and paraphrased
requirements are cited here.

Evidence points at the implementation:

- `daemons/acd/src/claim.rs` - the sans-IO protocol core (`ClaimState`), where
  every claim decision is made.
- `daemons/acd/src/main.rs` - the IO shell (sockets, epoll, cache, watchdog).

## Verdict

`acd` is a **self-configurable-address CF** (clause 4.2.3). It implements the
**mandatory** self-configurable claim procedure and the **optional**
commanded-address capability (4.2.5). The core arbitration, timing, and message
semantics conform to the standard. The remaining gaps are the address-violation
diagnostic (4.4.4.3, the one mandatory gap), the optional NAME-management
message (4.4.3), and a few behaviours delegated to the kernel J1939 stack or to
the operator (noted below).

## Implemented and conformant (mandatory)

| Clause | Requirement | Implementation |
|---|---|---|
| 4.5.1 a) | Send request -> wait >=250 ms + RTxD -> record claimed SAs -> claim an unused address (preferred if free) | `ClaimState::start` -> `ReqPending` -> `poll`/`claim_after_wait`; table filled by `record_claim` |
| 4.4.2.2 | Request-for-address-claimed sent from the **NULL** SA before a claim | `main.rs::send_request` binds SA 254 |
| 4.4.2.3 / 4.5.4.2 | Contention on our SA -> the **lower numeric NAME wins**; if the contender is higher priority we yield and re-claim, else cannot-claim | `on_address_claimed` -> `yield_address` (`source_name < self.name`) |
| 4.4.2.3 / 4.5.3 | If our NAME has priority (lower value), **defend** by re-announcing the claim | `defend_address` (`source_name > self.name`) |
| 4.4.2.4 | Cannot-claim uses **SA 254** and is **delayed by an RTxD** | `schedule_cannot_claim` -> `Action::SendClaim(254)` |
| 4.4.2.5 | Commanded-address: adopt the new SA and confirm with an address-claim; if unable, re-announce the current SA | `on_commanded_address` |
| 4.3.3.5 / 4.3.3.6 | NULL (254) and Global (255) are never valid claimed source addresses | `commanded_sa_is_valid` rejects 254 and 255 |
| 4.5.2 b) | Address-claim broadcast to the **Global** destination | `send_address_claimed` targets 255 |
| 4.5.2 c) | Distinguish our own (echoed) claims from others' | equal-NAME branch in `on_address_claimed` returns no action |
| 4.5.3 | Respond to a request only once operational, and never before a claim is attempted | `on_request` gated on `State::Operational` |
| 4.5.5 | While unable to claim, answer only with cannot-claim, but still process commanded-address | `on_request` defers a cannot-claim; `on_commanded_address` has no state gate |
| 4.3.3.4 | Store the claimed address across power-ups | `main.rs::save_cache`/`load_cache` (`-c` option) |
| 3.4 | RTxD = random(0..=255) x 0.6 ms | `rtxd_from_random` |

## Deviations and partial conformance

| Clause | Standard | `acd` | Notes |
|---|---|---|---|
| 4.5.2 d) / Fig 4 | After sending its claim, a CF waits **another 250 ms** before resuming normal transmission | Becomes `Operational` immediately after sending the claim | Low impact for `acd` itself (it originates no application traffic). The post-claim settle is enforced for the function daemons by the **kernel j1939 250 ms map timer**, not in `acd`. See [Gaps](#gaps--roadmap) G2. |
| 4.2.3 / 4.3.3.3 | A self-configurable CF shall use addresses **only in 128-247** (plus any assigned preferred address), claiming the lower region first | Accepts any range 0-253 via `-r`/`-a`; `choose_new_sa` does pick the lowest free address first | `acd` trusts the operator/topology to supply a valid range; it does not enforce the 128-247 rule. See G3. |
| 4.5.4.3 / Fig 9 | Synchronized identical claims -> monitor the CAN error, cancel automatic retransmission, reschedule after an RTxD (avoid bus-off) | Not handled in user space | Delegated to the kernel CAN controller / J1939 stack; `acd` does not monitor error frames. |
| 4.2.3 / 4.3.2 | The self-configurable bit is the MSB of the NAME | Takes the full 64-bit NAME from the CLI; does not set or validate the self-config bit | Operator responsibility. |

## Not implemented

| Clause | Feature | Mandatory? | Notes |
|---|---|---|---|
| **4.4.4.3** | **Address-violation detection**: on receiving a *non*-address-claim message that uses our own SA, re-announce our claim **and** activate a diagnostic trouble code (SPN = 2000 + SA, FMI = 31) | **Yes** (2nd ed.) | `acd`'s socket filters only PGN 60928 / 59904 / 65240, so it cannot observe other-PGN traffic on its SA, and it emits no DM1/DTC. The one mandatory gap - tracked as G1. |
| 4.4.3 | NAME management (set/adopt pending NAME, NACK error codes) | No | `acd`'s NAME is fixed at launch; NM is optional. |
| 4.4.2.5 | Restricting *which* sources may issue a commanded-address (security verification) | No ("may") | `acd` accepts a commanded-address from any source. |

## Correctness confirmations

- The arbitration direction (**lower numeric NAME = higher priority**) matches
  4.5.4.2 and Figures 6-8. Verified live (defend/yield smoke tests) and by
  mutation testing (flipping the comparison is caught).
- The **250 ms + RTxD** pre-claim collection window matches Figure 4, and
  correctly supersedes the first-edition 1.25 s value (per the standard's own
  NOTE on the shorter period).
- Commanded-address rejection of NULL/Global (4.4.2.5 with 4.3.3.5/4.3.3.6) is
  spec-exact and unit-tested.

## Test coverage

- **Unit** (`daemons/acd/src/claim.rs`, `main.rs`): the full `ClaimState`
  behaviour - claim/cannot-claim, yield (to next address and deferred
  cannot-claim), defend, slot-table NAME moves, request handling, commanded
  address, timers, and address-range wiring.
- **End-to-end** (`daemons/acd/tests/vcan_smoke.rs`, gated on a vcan interface):
  claim, defend, yield, request response, and shutdown release, exercising the
  real binary over a CAN bus.
- The suite is validated by fault injection - see the mutation-testing notes; in
  particular, the two on-wire/IO behaviours (NAME byte order, shutdown SA) are
  caught only by the end-to-end layer.

## Gaps & roadmap

Tracked outstanding work, most important first.

- **G1 - Address violation + DTC (4.4.4.3). Priority: P1 (mandatory).
  Status: not implementable in the current architecture** - see
  [G1 design notes: address-violation detection](#g1-design-notes-address-violation-detection).
  Detect a non-address-claim message using our SA, re-announce the claim, and
  raise a diagnostic trouble code (SPN = 2000 + SA, FMI = 31). Clean per-frame
  detection is not achievable in user space under this project's split NAME/SA
  model; the design notes record why and the candidate implementations. This
  remains the only *mandatory* unimplemented requirement.

- **G2 - Post-claim 250 ms operational hold (4.5.2 d)). Priority: P2.**
  Do not signal readiness until 250 ms after the claim, so the daemons that gate
  on `acd`'s readiness/watchdog handshake observe the same settle the standard
  requires before normal transmission.

- **G3 - Self-configurable range enforcement (4.2.3 / 4.3.3.3). Priority: P3.**
  Optionally warn (or refuse) when a configured claim range falls outside
  128-247 and is not an assigned preferred address.

- **G4 - NAME management message (4.4.3). Priority: P4 (optional).**
  Only needed if run-time NAME reconfiguration becomes a requirement.

## G1 design notes: address-violation detection

### Why it is not implementable as-is

Clause 4.4.4.3 assumes a **monolithic CF that knows every frame it transmitted**
- "a message using my SA that I did not send" is the violation signal. This
project deliberately splits one group's NAME/SA across `acd` **plus several
independent function daemons**, all binding the same group NAME -> the same SA.
Consequently:

- A J1939 data frame carries only a source address, **no NAME**, so nothing on
  the wire distinguishes a foreign squatter from one of our own sibling daemons
  sharing the SA.
- **No single user-space process sees the whole group's transmissions**, so none
  can apply the "I didn't send this" test.
- `vcan` generates no bus errors, so the other natural signal - same-SA CAN
  bit-collisions - is absent on virtual CAN and untestable in CI.
- On a single shared `vcan` interface **every frame originates from a local
  socket on the same host** - there is no physically separate node. Faithfully
  emulating a genuinely *foreign* CF (and therefore testing any address-violation
  detector) is correspondingly hard: the local-vs-foreign distinction detection
  depends on is precisely the one a shared `vcan` cannot reproduce. See
  [Testing the detection](#testing-the-detection).

The kernel (`net/can/j1939`) leaves the *response* to user space ("this module
doesn't send msgs itself"), but it is the one part of the infrastructure that
holds the information needed for **detection**. The candidates below all keep the
response in user space (`acd` re-announce, `dm1d` DTC) and differ only in how the
violation is detected.

### Candidate A - kernel-side detection + notify (exact)

The kernel is the only component that sees all local TX (`j1939_ac_fixup`) and
all bus RX (`j1939_can_recv`), and it already tracks local ownership:
`j1939_local_ecu_get()` raises `priv->ents[sa].nusers`, and `j1939_can_recv()`
stamps `J1939_ECU_LOCAL_SRC` on any received frame whose SA is locally owned
(`main.c`). Combined with the CAN layer's local-echo-vs-bus origin, the detection
predicate is exact and needs no heuristic:

> a **non-echo bus frame** whose SA has `ents[sa].nusers > 0` => address violation

The kernel would detect and **notify** user space (consistent with its
"detect, don't send" design) - e.g. through the socket error queue (like the
existing TP transfer-status events consumed via `recv_transfer_event`), a
netlink/uevent, or a surfaced per-ECU counter. The topology plays no part in
detection.

*Trade-off:* a kernel change plus a small kernel->user-space notify ABI.

### Candidate B - application cookie / group cookie (idea)

A socket-tagging mechanism identifying which sockets belong to one application
and to one logical group:

- an **application cookie** tags all sockets of a single daemon/application;
- a **group cookie** tags all sockets of one group - the `acd` + function daemons
  that share a NAME/SA and together form "the CF".

If the kernel propagates the originating socket's **group cookie** onto
locally-generated (echo) frames, a group monitor in user space can then
discriminate exactly - an echo from its own group carries the group cookie, while
a foreign frame on the same SA carries none (cookies are local, never on the
wire):

> a frame using our SA that does **not** carry our group cookie => foreign => violation

This yields exact user-space detection with minimal kernel support, and it
**generalizes beyond the one-SA-per-group case** - "self" is defined by group
membership, not by a single SA (useful for gateways binding multiple NAMEs). The
application cookie additionally enables **per-application attribution** for
diagnostics (which daemon is responsible) and could route the DTC to the correct
group's `dm1d`.

It is a larger, cross-cutting design: a new socket-option surface
(`SO_J1939_*`-style cookies) plus kernel plumbing to carry the group cookie onto
echo frames. Recorded here as a direction, not a committed plan.

### Response half (common to all candidates)

- `acd` re-announces the address-claim (it already has the send path).
- `dm1d` raises the DTC `SPN = 2000 + SA, FMI = 31` in the group's **single** DM1
  - so it must **not** be emitted independently by `acd` (one DM1 per CF).
- Daemons that bind the group **NAME** follow any resulting SA change
  automatically (the kernel resolves NAME->SA on every TX); statically-addressed
  daemons do not.

### Interim fallback (user-space only)

Until a detection mechanism lands, the closest user-space-only approximation is
to raise the DTC on the address-failure events `acd` already observes - a forced
yield to a contender, or cannot-claim (4.4.4.1 / 4.4.4.2). This is the weaker
"failure to secure an address" flavour, not the literal 4.4.4.3 non-AC trigger.

### Testing the detection

The obstacle above - every frame on a *single shared* `vcan` is local - can be
worked around with a **per-group topology of virtual CAN devices bridged by CAN
gateways**:

- give **each group its own `vcan`** instance, so only that group's daemons are
  local to that netdevice's `j1939_priv` (its `ents[sa].nusers`);
- **bridge the per-group `vcan`s with CAN gateways** - the kernel CAN gateway
  (`cangw`), a `vxcan` pair across network namespaces, or a user-space bridge
  such as `tecud`.

A frame forwarded from group B's `vcan` into group A's `vcan` then arrives as a
genuine *received* frame that no local socket on group A produced - i.e. it is
**foreign** to group A's `j1939_priv`, exactly reproducing the local-vs-foreign
boundary the detector needs. This mirrors real deployments, where segments are
bridged by gateways (the role `tecud` already fills), so the test topology and
the production topology are the same shape.

### Responsibility summary

| Part | Role in 4.4.4.3 |
|---|---|
| kernel `net/can/j1939` | Detection (Candidate A directly; Candidate B by carrying group cookies onto echo frames) - the only place with local-vs-foreign knowledge |
| `acd` | The CF's response: re-announce the claim |
| `dm1d` | Raise the DTC into the group's single DM1 |
| `tools/topology` | Identity/config only - **not** on the detection path |
