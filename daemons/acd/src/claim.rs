// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Sans-IO core of the address-claiming daemon.
//!
//! [`ClaimState`] holds the full ISO 11783-5:2018 address-claim state machine
//! (NAME, current SA, the 254-slot claim table, and the collection/RTxD timers)
//! and makes **all** protocol decisions. It never touches a socket, the cache
//! file, or the systemd watchdog: each decision returns [`Action`]s that the IO
//! shell (`main.rs`) executes. Time and the Random Transmit Delay are passed in,
//! so the core is deterministic and fully unit-testable without a CAN bus.
//!
//! Operational `log` messages are kept here (the `log` crate is a no-op in tests
//! and when no logger is installed), but every real side effect is an `Action`.

use std::time::{Duration, Instant};

use j1939::address::SAE_J1939_ADDR_NULL;
use j1939::pgn::SAE_J1939_PGN_60928_ADDRESS_CLAIMED;
use log::{error, info};

/// Address-claim lifecycle (ISO 11783-5:2018, 4.5.1).
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum State {
    /// Nothing sent yet; the next step is the initial request-for-address-claimed.
    Initial,
    /// Request sent; collecting existing claims for 250 ms + RTxD before claiming.
    ReqPending,
    /// Claim (or cannot-claim) decided; steady-state defend/respond.
    Operational,
}

/// One entry of the per-address claim table.
#[derive(Clone, Copy, Default)]
pub struct AddrSlot {
    /// NAME currently seen at this SA (0 = free/unknown).
    pub name: u64,
    /// This SA is part of our configured claim range.
    pub f_use: bool,
    /// We have seen a claim at this SA.
    pub f_seen: bool,
}

/// The systemd status line the shell should publish.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Status {
    /// We hold this source address.
    Claimed(u8),
    /// We could not obtain any address in range (4.5.5).
    CannotClaim,
}

/// A side effect for the IO shell to perform, keeping the protocol core free
/// of IO.
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Action {
    /// Broadcast an address-claimed (PGN 60928) for this SA. The NULL address
    /// (254) makes it a cannot-claim-source-address message (4.4.2.4).
    SendClaim(u8),
    /// Broadcast a request-for-address-claimed (4.4.2.2).
    SendRequest,
    /// Persist the given SA to the cache file (no-op if no cache configured).
    SaveCache(u8),
    /// Update the systemd status line.
    SetStatus(Status),
}

/// ISO 11783-5:2018, 3.4: Random Transmit Delay = random(0..=255) x 0.6 ms
/// (so 0..=153 ms).
pub fn rtxd_from_random(r: u8) -> Duration {
    Duration::from_micros(r as u64 * 600)
}

/// ISO 11783-5:2018, 4.4.2.5 with 4.3.3.5 (NULL, 254) and 4.3.3.6 (Global, 255):
/// a commanded source address is adoptable only if it is a valid *unicast* source
/// address. NULL and Global are never valid source addresses, so a CF commanded to
/// one is "unable to change" and (4.4.2.5) must keep and re-announce its current SA.
pub fn commanded_sa_is_valid(new_sa: u8) -> bool {
    new_sa < SAE_J1939_ADDR_NULL
}

/// The pure address-claim state machine.
pub struct ClaimState {
    /// Our 64-bit J1939 NAME.
    pub name: u64,
    /// The SA we currently hold or are attempting (NULL = cannot-claim).
    pub current_address: u8,
    /// Per-address claim table, indexed by SA (0..=253).
    pub slots: [AddrSlot; SAE_J1939_ADDR_NULL as usize],
    /// Lifecycle phase.
    pub state: State,
    /// End of the ReqPending collection window (250 ms + RTxD), if armed.
    req_deadline: Option<Instant>,
    /// Due time of a deferred cannot-claim response (RTxD), if pending (4.4.2.4).
    pending_cannot_claim: Option<Instant>,
}

impl ClaimState {
    /// Create the core in the `Initial` state with a preferred SA and claim table.
    pub fn new(name: u64, preferred: u8, slots: [AddrSlot; SAE_J1939_ADDR_NULL as usize]) -> Self {
        Self {
            name,
            current_address: preferred,
            slots,
            state: State::Initial,
            req_deadline: None,
            pending_cannot_claim: None,
        }
    }

    /// `Initial` step: emit the request-for-address-claimed and arm the collection
    /// window ending at `now + wait` (`wait` = 250 ms + RTxD). ISO 4.5.1 a).
    pub fn start(&mut self, now: Instant, wait: Duration) -> Action {
        info!("Sending initial Request for Address Claimed");
        self.req_deadline = Some(now + wait);
        self.state = State::ReqPending;
        Action::SendRequest
    }

    /// Advance timers: claim once the collection window elapses, and fire a
    /// deferred cannot-claim once its RTxD is due. Call every loop with `now`.
    pub fn poll(&mut self, now: Instant) -> Vec<Action> {
        let mut actions = Vec::new();

        if self.state == State::ReqPending && self.req_deadline.is_some_and(|d| now >= d) {
            actions.extend(self.claim_after_wait());
            self.state = State::Operational;
        }

        // Fire a deferred cannot-claim once its RTxD has elapsed (4.4.2.4).
        if self.pending_cannot_claim.is_some_and(|d| now >= d) {
            actions.push(Action::SendClaim(SAE_J1939_ADDR_NULL));
            self.pending_cannot_claim = None;
        }

        actions
    }

    /// ReqPending -> Operational: claim an address from the range (4.5.1 a) 4)),
    /// or go to the NULL address as cannot-claim (4.5.5).
    fn claim_after_wait(&mut self) -> Vec<Action> {
        if let Some(sa) = self.choose_new_sa(self.name, self.current_address) {
            self.current_address = sa;
            info!("Claiming address 0x{:02X}", sa);
            vec![
                Action::SetStatus(Status::Claimed(sa)),
                Action::SendClaim(sa),
                Action::SaveCache(sa),
            ]
        } else {
            // 4.5.5: unable to obtain an address. This cannot-claim already follows
            // the 250 ms + RTxD wait, so no extra RTxD is required.
            error!("No address to claim from range; cannot claim (ISO 11783-5 4.5.5).");
            self.current_address = SAE_J1939_ADDR_NULL;
            vec![
                Action::SetStatus(Status::CannotClaim),
                Action::SendClaim(SAE_J1939_ADDR_NULL),
            ]
        }
    }

    /// Process a received Address Claimed (PGN 60928). `rtxd` is used only if we
    /// lose arbitration with no address left and must defer a cannot-claim.
    pub fn on_address_claimed(
        &mut self,
        source_address: u8,
        source_name: u64,
        now: Instant,
        rtxd: Duration,
    ) -> Vec<Action> {
        self.record_claim(source_address, source_name);

        if source_address != self.current_address {
            return Vec::new();
        }

        if self.current_address == SAE_J1939_ADDR_NULL && source_address == SAE_J1939_ADDR_NULL {
            // We are already at the Null Address, and another node is reporting it
            // is at the Null Address. DO NOTHING: do not arbitrate or reply.
            return Vec::new();
        }

        // ISO 11783-5:2018, 4.5.3 / 4.5.4.2: on a contending claim for our SA, the
        // CF with the numerically lower NAME has priority. Lower contender NAME ->
        // we yield and (re)claim; higher -> we defend by re-announcing.
        if source_name < self.name {
            self.yield_address(source_address, source_name, now, rtxd)
        } else if source_name > self.name {
            self.defend_address(source_address, source_name)
        } else {
            // Equal NAME: our own claim echoed back. Ignore.
            Vec::new()
        }
    }

    /// Lost arbitration (contender NAME < ours): (re)claim another address, or
    /// defer a cannot-claim if none is available.
    fn yield_address(
        &mut self,
        source_address: u8,
        source_name: u64,
        now: Instant,
        rtxd: Duration,
    ) -> Vec<Action> {
        info!(
            "Collision on address 0x{:02X}. Source NAME 0x{:016X} < Our NAME 0x{:016X}. Yielding address.",
            source_address, source_name, self.name
        );

        if let Some(new_sa) = self.choose_new_sa(self.name, self.current_address) {
            self.current_address = new_sa;
            info!("Trying new address: 0x{:02X}", new_sa);
            vec![Action::SendClaim(new_sa)]
        } else {
            // 4.5.5: no address available. This cannot-claim is triggered by a
            // received message, so it is sent after an RTxD (4.4.2.4).
            error!("No addresses left in range; cannot claim (ISO 11783-5 4.5.5).");
            self.current_address = SAE_J1939_ADDR_NULL;
            self.schedule_cannot_claim(now, rtxd);
            Vec::new()
        }
    }

    /// Won arbitration (contender NAME > ours): defend our SA by re-announcing the
    /// claim (4.5.4.2). Only once Operational - during collection we have not yet
    /// claimed, so there is nothing to defend.
    fn defend_address(&mut self, source_address: u8, source_name: u64) -> Vec<Action> {
        info!(
            "Collision on address 0x{:02X}. Source NAME 0x{:016X} > Our NAME 0x{:016X}. Defending address.",
            source_address, source_name, self.name
        );
        if self.state == State::Operational {
            vec![Action::SendClaim(self.current_address)]
        } else {
            Vec::new()
        }
    }

    /// Process a received Request (PGN 59904) whose *requested* PGN is `requested_pgn`.
    /// ISO 4.5.3 / 4.5.5: answer a request-for-address-claimed with our claim, or a
    /// cannot-claim (after RTxD) if we hold no address.
    pub fn on_request(&mut self, requested_pgn: u32, now: Instant, rtxd: Duration) -> Vec<Action> {
        if requested_pgn != SAE_J1939_PGN_60928_ADDRESS_CLAIMED || self.state != State::Operational
        {
            return Vec::new();
        }

        if self.current_address < SAE_J1939_ADDR_NULL {
            // We hold an address: respond immediately. The 250 ms / RTxD delays do
            // not apply to request responses (4.5.2 d)).
            vec![Action::SendClaim(self.current_address)]
        } else {
            // Cannot claim: cannot-claim response after RTxD (4.4.2.4).
            self.schedule_cannot_claim(now, rtxd);
            Vec::new()
        }
    }

    /// Process a received Commanded Address (PGN 65240) targeting `target_name`.
    pub fn on_commanded_address(&mut self, target_name: u64, new_sa: u8) -> Vec<Action> {
        if target_name != self.name {
            return Vec::new();
        }

        // 4.4.2.5: adopt the commanded SA and issue an address-claimed to confirm
        // (4.5.2 a)). A commanded SA that is not a valid unicast source address
        // (NULL/Global, per 4.3.3.5/4.3.3.6) cannot be adopted: the CF, "unable to
        // change", must instead re-announce its current SA.
        if !commanded_sa_is_valid(new_sa) {
            log::warn!(
                "Commanded Address to invalid SA 0x{new_sa:02X}; keeping current 0x{:02X} (ISO 11783-5 4.3.3.5/4.3.3.6)",
                self.current_address
            );
            return vec![Action::SendClaim(self.current_address)];
        }

        info!("Commanded Address accepted: adopting SA 0x{new_sa:02X}");
        self.current_address = new_sa;
        vec![Action::SendClaim(new_sa), Action::SaveCache(new_sa)]
    }

    /// The next timer deadline the shell must wake for: the ReqPending claim
    /// deadline and/or a deferred cannot-claim. `None` if no timer is armed.
    pub fn next_deadline(&self) -> Option<Instant> {
        let mut deadline = None;
        if self.state == State::ReqPending {
            deadline = self.req_deadline;
        }
        if let Some(p) = self.pending_cannot_claim {
            deadline = Some(deadline.map_or(p, |x: Instant| x.min(p)));
        }
        deadline
    }

    /// Record a received claim: map `source_address` -> `source_name` and clear any
    /// stale slot that previously held this NAME at a different SA (a CF that moved
    /// SA), so NAME->SA stays unique.
    fn record_claim(&mut self, source_address: u8, source_name: u64) {
        if source_address >= SAE_J1939_ADDR_NULL {
            return;
        }

        if let Some(old_sa) = self.slots.iter().position(|s| s.name == source_name)
            && old_sa != source_address as usize
        {
            self.slots[old_sa].name = 0;
        }

        self.slots[source_address as usize].name = source_name;
        self.slots[source_address as usize].f_seen = true;
    }

    /// Defer a cannot-claim-source-address response by an RTxD (4.4.2.4) so
    /// simultaneous responses from multiple CFs do not repeatedly collide.
    fn schedule_cannot_claim(&mut self, now: Instant, rtxd: Duration) {
        self.pending_cannot_claim = Some(now + rtxd);
    }

    /// Select an address to (re)claim from the configured range. A
    /// self-configurable CF that loses arbitration picks another address in its
    /// range (ISO 11783-5:2018, 4.2.3, 4.3.3.3, 4.5.1); returns `None` when none is
    /// available, i.e. the CF cannot claim (4.5.5).
    fn choose_new_sa(&self, target_name: u64, current_sa: u8) -> Option<u8> {
        if current_sa < SAE_J1939_ADDR_NULL && self.slots[current_sa as usize].f_use {
            let slot = &self.slots[current_sa as usize];
            if slot.name == 0 || slot.name == target_name || slot.name > target_name {
                return Some(current_sa);
            }
        }

        for j in 0..SAE_J1939_ADDR_NULL {
            let slot = &self.slots[j as usize];
            if !slot.f_use {
                continue;
            }
            if slot.name == 0 || slot.name == target_name {
                return Some(j);
            }
        }

        let mut j = current_sa as usize + 1;
        for _ in 0..254 {
            if j >= SAE_J1939_ADDR_NULL as usize {
                j = 0;
            }
            let slot = &self.slots[j];
            if slot.f_use && target_name < slot.name {
                return Some(j as u8);
            }
            j += 1;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NULL: u8 = SAE_J1939_ADDR_NULL; // 254
    const PGN_AC: u32 = SAE_J1939_PGN_60928_ADDRESS_CLAIMED;

    /// Build a core whose claim range is exactly the listed addresses, with `pref`
    /// as the preferred/current SA and `name` as our NAME.
    fn core_with_range(name: u64, pref: u8, range: &[u8]) -> ClaimState {
        let mut slots = [AddrSlot::default(); NULL as usize];
        for &a in range {
            slots[a as usize].f_use = true;
        }
        ClaimState::new(name, pref, slots)
    }

    /// Drive a core to Operational holding `pref` (single-address range), as if the
    /// collection window had elapsed with no contenders.
    fn operational(name: u64, pref: u8) -> ClaimState {
        let mut core = core_with_range(name, pref, &[pref]);
        let t0 = Instant::now();
        core.start(t0, Duration::ZERO);
        let acts = core.poll(t0);
        assert_eq!(core.state, State::Operational);
        assert!(acts.contains(&Action::SendClaim(pref)));
        core
    }

    #[test]
    fn start_requests_and_arms_collection_window() {
        let mut core = core_with_range(0x00_00_00_00_00_00_00_10, 0x80, &[0x80]);
        let t0 = Instant::now();
        let action = core.start(t0, Duration::from_millis(250));
        assert_eq!(action, Action::SendRequest);
        assert_eq!(core.state, State::ReqPending);
        // Before the window elapses, poll does nothing.
        assert!(core.poll(t0).is_empty());
        assert_eq!(core.state, State::ReqPending);
    }

    #[test]
    fn claims_preferred_after_wait() {
        let mut core = core_with_range(0x10, 0x80, &[0x80]);
        let t0 = Instant::now();
        core.start(t0, Duration::from_millis(250));
        let acts = core.poll(t0 + Duration::from_millis(250));
        assert_eq!(
            acts,
            vec![
                Action::SetStatus(Status::Claimed(0x80)),
                Action::SendClaim(0x80),
                Action::SaveCache(0x80),
            ]
        );
        assert_eq!(core.state, State::Operational);
        assert_eq!(core.current_address, 0x80);
    }

    #[test]
    fn cannot_claim_when_range_exhausted_by_lower_names() {
        // Our only address is occupied by a lower NAME (higher priority), so we
        // cannot claim anything.
        let mut core = core_with_range(0xFF, 0x80, &[0x80]);
        core.slots[0x80].name = 0x01; // lower NAME already there
        core.slots[0x80].f_seen = true;
        let t0 = Instant::now();
        core.start(t0, Duration::ZERO);
        let acts = core.poll(t0);
        assert_eq!(
            acts,
            vec![
                Action::SetStatus(Status::CannotClaim),
                Action::SendClaim(NULL),
            ]
        );
        assert_eq!(core.current_address, NULL);
    }

    #[test]
    fn lower_contender_name_makes_us_yield_to_next_address() {
        // Range has two addresses; a lower NAME claims ours, we move to the other.
        let mut core = core_with_range(0x50, 0x80, &[0x80, 0x81]);
        core.state = State::Operational;
        core.current_address = 0x80;
        let acts = core.on_address_claimed(0x80, 0x10, Instant::now(), Duration::ZERO);
        assert_eq!(acts, vec![Action::SendClaim(0x81)]);
        assert_eq!(core.current_address, 0x81);
    }

    #[test]
    fn lower_contender_with_no_alternative_defers_cannot_claim() {
        let mut core = core_with_range(0xFF, 0x80, &[0x80]);
        core.state = State::Operational;
        core.current_address = 0x80;
        let now = Instant::now();
        // A lower NAME claims our only address: we cannot move, so a cannot-claim
        // is deferred by the RTxD, not sent immediately.
        let acts = core.on_address_claimed(0x80, 0x01, now, Duration::from_millis(10));
        assert!(acts.is_empty());
        assert_eq!(core.current_address, NULL);
        // Nothing due yet ...
        assert!(core.poll(now).is_empty());
        // ... but the cannot-claim fires once the RTxD elapses.
        assert_eq!(
            core.poll(now + Duration::from_millis(10)),
            vec![Action::SendClaim(NULL)]
        );
    }

    #[test]
    fn higher_contender_name_makes_us_defend() {
        let mut core = operational(0x10, 0x80);
        let acts = core.on_address_claimed(0x80, 0xFF, Instant::now(), Duration::ZERO);
        assert_eq!(acts, vec![Action::SendClaim(0x80)]);
        assert_eq!(core.current_address, 0x80);
    }

    #[test]
    fn contender_on_other_address_is_recorded_but_ignored() {
        let mut core = operational(0x10, 0x80);
        let acts = core.on_address_claimed(0x40, 0x05, Instant::now(), Duration::ZERO);
        assert!(acts.is_empty());
        assert_eq!(core.slots[0x40].name, 0x05);
        assert!(core.slots[0x40].f_seen);
    }

    #[test]
    fn record_claim_moves_name_to_new_slot() {
        let mut core = operational(0x10, 0x80);
        core.on_address_claimed(0x40, 0xAA, Instant::now(), Duration::ZERO);
        assert_eq!(core.slots[0x40].name, 0xAA);
        // Same NAME re-appears at a different SA: the old slot is cleared.
        core.on_address_claimed(0x41, 0xAA, Instant::now(), Duration::ZERO);
        assert_eq!(core.slots[0x40].name, 0);
        assert_eq!(core.slots[0x41].name, 0xAA);
    }

    #[test]
    fn request_for_address_claimed_when_holding_replies_immediately() {
        let mut core = operational(0x10, 0x80);
        let acts = core.on_request(PGN_AC, Instant::now(), Duration::ZERO);
        assert_eq!(acts, vec![Action::SendClaim(0x80)]);
    }

    #[test]
    fn request_when_cannot_claim_defers_response() {
        let mut core = operational(0x10, 0x80);
        core.current_address = NULL; // pretend we hold no address
        let now = Instant::now();
        let acts = core.on_request(PGN_AC, now, Duration::from_millis(5));
        assert!(acts.is_empty());
        assert_eq!(
            core.poll(now + Duration::from_millis(5)),
            vec![Action::SendClaim(NULL)]
        );
    }

    #[test]
    fn request_for_other_pgn_is_ignored() {
        let mut core = operational(0x10, 0x80);
        assert!(
            core.on_request(0x1234, Instant::now(), Duration::ZERO)
                .is_empty()
        );
    }

    #[test]
    fn request_before_operational_is_ignored() {
        let mut core = core_with_range(0x10, 0x80, &[0x80]);
        core.start(Instant::now(), Duration::from_millis(250));
        assert!(
            core.on_request(PGN_AC, Instant::now(), Duration::ZERO)
                .is_empty()
        );
    }

    #[test]
    fn commanded_address_to_valid_unicast_is_adopted() {
        let mut core = operational(0x10, 0x80);
        let acts = core.on_commanded_address(0x10, 0x42);
        assert_eq!(acts, vec![Action::SendClaim(0x42), Action::SaveCache(0x42)]);
        assert_eq!(core.current_address, 0x42);
    }

    #[test]
    fn commanded_address_to_null_or_global_is_rejected() {
        for bad in [NULL, SAE_J1939_ADDR_NULL + 1 /* global 255 */] {
            let mut core = operational(0x10, 0x80);
            let acts = core.on_commanded_address(0x10, bad);
            // Re-announce current SA, do not adopt.
            assert_eq!(acts, vec![Action::SendClaim(0x80)]);
            assert_eq!(core.current_address, 0x80);
        }
    }

    #[test]
    fn commanded_address_for_other_name_is_ignored() {
        let mut core = operational(0x10, 0x80);
        assert!(core.on_commanded_address(0x99, 0x42).is_empty());
        assert_eq!(core.current_address, 0x80);
    }

    #[test]
    fn both_at_null_address_does_nothing() {
        let mut core = core_with_range(0x10, NULL, &[]);
        core.state = State::Operational;
        core.current_address = NULL;
        assert!(
            core.on_address_claimed(NULL, 0x01, Instant::now(), Duration::ZERO)
                .is_empty()
        );
    }

    #[test]
    fn claim_preempts_higher_name_holder_when_no_free_slot() {
        // Range [0x80, 0x81], both already held - but by NAMEs numerically greater
        // than ours (so lower priority) and none free. `choose_new_sa` must fall
        // through to its preemption pass and take the first such slot (0x80).
        // Preferred 0x82 is outside the range, forcing stages 1 and 2 to miss.
        let mut core = core_with_range(0x10, 0x82, &[0x80, 0x81]);
        core.slots[0x80].name = 0x50;
        core.slots[0x80].f_seen = true;
        core.slots[0x81].name = 0x60;
        core.slots[0x81].f_seen = true;

        let t0 = Instant::now();
        core.start(t0, Duration::ZERO);
        let acts = core.poll(t0);

        assert!(acts.contains(&Action::SendClaim(0x80)), "actions: {acts:?}");
        assert_eq!(core.current_address, 0x80);
    }

    #[test]
    fn next_deadline_tracks_the_armed_timer() {
        let mut core = core_with_range(0x10, 0x80, &[0x80]);
        // Initial: nothing armed.
        assert_eq!(core.next_deadline(), None);

        // ReqPending: the collection-window deadline.
        let t0 = Instant::now();
        core.start(t0, Duration::from_millis(250));
        assert_eq!(core.next_deadline(), Some(t0 + Duration::from_millis(250)));

        // Operational with nothing pending: no deadline.
        core.poll(t0 + Duration::from_millis(250));
        assert_eq!(core.next_deadline(), None);

        // A deferred cannot-claim (here via a request while holding no address)
        // sets the deadline to its RTxD.
        core.current_address = NULL;
        assert!(
            core.on_request(PGN_AC, t0, Duration::from_millis(5))
                .is_empty()
        );
        assert_eq!(core.next_deadline(), Some(t0 + Duration::from_millis(5)));
    }

    #[test]
    fn commanded_sa_accepts_only_unicast() {
        assert!(commanded_sa_is_valid(0x00));
        assert!(commanded_sa_is_valid(0x80));
        assert!(commanded_sa_is_valid(253));
        for sa in 0u8..=255 {
            assert_eq!(commanded_sa_is_valid(sa), sa <= 253);
        }
    }

    #[test]
    fn rtxd_matches_spec_range() {
        assert_eq!(rtxd_from_random(0), Duration::ZERO);
        assert_eq!(rtxd_from_random(1), Duration::from_micros(600));
        assert_eq!(rtxd_from_random(255), Duration::from_micros(153_000)); // 153 ms
        for r in 0u8..=255 {
            assert!(rtxd_from_random(r) <= Duration::from_millis(153));
            if r > 0 {
                assert!(rtxd_from_random(r) > rtxd_from_random(r - 1));
            }
        }
    }
}
