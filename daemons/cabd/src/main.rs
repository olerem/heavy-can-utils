#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! ISO 11783 Cab / Body Controller emulator, built on the shared
//! [`heavy_can_daemon`] skeleton.
//!
//! `cabd` transmits, at 100 ms, the standard ISO 11783 LightingCommand plus the
//! MAN proprietary turn/beam tell-tales (Indicators3), and at 1000 ms VEP1
//! (battery potential), WBSD (key-switch state in byte 8, per ISO 11783-7 A.11)
//! and the slow MAN tell-tales (Indicators2: parking brake / PTO / retarder,
//! AuxStat1: fuel-low). All of it is one physical cab state - the same lamp/gear
//! state projected onto both the standard and MAN-proprietary wire formats -
//! derived from the shared cold-start [`scenario`](scenario) and plant models,
//! so the tell-tales stay coherent with the gauges the other daemons broadcast
//! (see `source`). The cadences are expressed as [`Timer`]s and serviced from the
//! single `tokio::select!` loop, so the shared state needs no `Arc<Mutex<_>>`
//! and no spawned task (the previous design's "concurrency" was illusory on a
//! current-thread runtime with a blocking socket).

mod source;

use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use clap::Parser;
use heavy_can_cli::{CommonArgs, TelemetryArgs, setup_broadcast_socket};
use heavy_can_core::diag::init_logging;
use heavy_can_core::j1939_async::AsyncJ1939Socket;
use heavy_can_core::j1939_socket::{J1939_NO_ADDR, J1939_NO_NAME, J1939Addr};
use heavy_can_daemon::{Component, RunConfig, Timer};
use iso11783::interval::ISO_11783_INTERVAL_65089_LIGHTING_CMD_MS;
use iso11783::payloads::wbsd::Wbsd;
use iso11783::pgn::{ISO_11783_PGN_65089_LIGHTING_CMD, ISO_11783_PGN_65096_WBSD};
use iso11783::priority::ISO_11783_PRIO_65089_LIGHTING_CMD;
use j1939::interval::SAE_J1939_INTERVAL_65271_VEP1_MS;
use j1939::payloads::lighting_cmd::LightingCmd;
use j1939::payloads::vep1::Vep1;
use j1939::pgn::SAE_J1939_PGN_65271_VEP1;
use man::pgn::{
    MAN_PGN_65441_AUX_STAT_1, MAN_PGN_65442_INDICATORS_2, MAN_PGN_65443_INDICATORS_3,
    MAN_SA_BODY_CONTROLLER,
};
use man::telltales::{AuxStat1, Indicators2, Indicators3, Lamp};
use source::{CabSource, TelemetryCab};
use telemetry::SnapshotSource;

/// Map a boolean lamp state to a MAN 2-bit tell-tale status.
fn lamp(on: bool) -> Lamp {
    if on { Lamp::On } else { Lamp::Off }
}

/// Timer ids handed back in [`Component::on_tick`].
const TIMER_LIGHTING: usize = 0;
const TIMER_VEP1: usize = 1;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-cabd",
    about = "ISO 11783 Cab / Body Controller Daemon",
    arg_required_else_help = true
)]
struct Args {
    #[command(flatten)]
    common: CommonArgs,
    #[command(flatten)]
    telemetry: TelemetryArgs,
}

/// The cab/body controller component. State is owned directly (single-threaded
/// `select!` loop), so no locking is required.
struct Cabd {
    vep1: Vep1,
    wbsd: Wbsd,
    lighting: LightingCmd,
    /// MAN proprietary dashboard tell-tales, decoded by the instrument cluster.
    ind3: Indicators3,
    ind2: Indicators2,
    aux1: AuxStat1,
    dest_vep1: J1939Addr,
    dest_wbsd: J1939Addr,
    dest_lighting: J1939Addr,
    dest_ind3: J1939Addr,
    dest_ind2: J1939Addr,
    dest_aux1: J1939Addr,
    start: tokio::time::Instant,
    /// Where the cab state comes from (scripted sim today; swappable).
    source: Box<dyn CabSource>,
}

impl Cabd {
    /// Recompute all transmitted payloads for the current point in the cycle.
    /// Called on the lighting cadence (the fast one); the VEP1 cadence simply
    /// transmits the most recently computed payloads.
    fn update_state(&mut self) {
        let s = self.source.sample(self.start.elapsed());

        let mut vep1 = Vep1::new();
        let mut wbsd = Wbsd::new();
        let mut lighting = LightingCmd::new();

        wbsd.set_key_switch_state(u8::from(s.key_switch_on));
        lighting.set_marker_lights(u8::from(s.marker_lights));
        lighting.set_left_turn_signal_lights(u8::from(s.left_turn));
        lighting.set_right_turn_signal_lights(u8::from(s.right_turn));
        lighting.set_left_stop_light(u8::from(s.left_stop));
        lighting.set_right_stop_light(u8::from(s.right_stop));
        lighting.set_rear_work_light(u8::from(s.rear_work_light));

        // SPN 168 Battery Potential lives in VEP1 bytes 5-6 (16-bit LE, 0.05
        // V/bit); the encoder keeps the value in the valid measured range.
        vep1.set_battery_potential(s.battery_volts);

        // The same physical cab state, projected onto the MAN proprietary
        // tell-tale frames the instrument cluster reads. Undriven fields stay
        // "not available" (the frame's all-ones fill).
        let ind3 = Indicators3 {
            turn_left: lamp(s.left_turn),
            turn_right: lamp(s.right_turn),
            high_beam: lamp(s.high_beam),
            low_beam: lamp(s.low_beam),
            ..Default::default()
        };
        let ind2 = Indicators2 {
            parking_brake: lamp(s.parking_brake),
            pto1: lamp(s.pto),
            retarder_level: s.retarder_level,
            ..Default::default()
        };
        let aux1 = AuxStat1 {
            fuel_low: lamp(s.fuel_low),
            ..Default::default()
        };

        self.vep1 = vep1;
        self.wbsd = wbsd;
        self.lighting = lighting;
        self.ind3 = ind3;
        self.ind2 = ind2;
        self.aux1 = aux1;
    }
}

#[async_trait]
impl Component for Cabd {
    fn timers(&self) -> Vec<Timer> {
        vec![
            Timer::new(
                TIMER_LIGHTING,
                Duration::from_millis(ISO_11783_INTERVAL_65089_LIGHTING_CMD_MS),
            ),
            Timer::new(
                TIMER_VEP1,
                Duration::from_millis(SAE_J1939_INTERVAL_65271_VEP1_MS),
            ),
        ]
    }

    // Pure emitter for now.
    fn wants_rx(&self) -> bool {
        false
    }

    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        log::info!(
            "Cab/Body controller started (Lighting + MAN Indicators3 {} ms, VEP1 + WBSD + MAN \
             Indicators2/AuxStat1 {} ms; cab state from the shared start-up scenario)",
            ISO_11783_INTERVAL_65089_LIGHTING_CMD_MS,
            SAE_J1939_INTERVAL_65271_VEP1_MS
        );
        Ok(())
    }

    async fn on_tick(&mut self, timer_id: usize, socket: &AsyncJ1939Socket) -> Result<()> {
        match timer_id {
            TIMER_LIGHTING => {
                // The fast cadence advances the simulation, then transmits. The
                // turn/beam tell-tales (Indicators3) ride here too so a blinking
                // turn signal updates at the lighting rate, not the 1 s rate.
                self.update_state();
                let payload = self.lighting.to_bytes();
                if let Err(e) = socket.send(&payload, &self.dest_lighting).await {
                    log::warn!("LightingCmd send error: {}. Retrying on next tick.", e);
                }
                let payload = self.ind3.to_bytes();
                if let Err(e) = socket.send(&payload, &self.dest_ind3).await {
                    log::warn!("Indicators3 send error: {}. Retrying on next tick.", e);
                }
            }
            TIMER_VEP1 => {
                let payload = self.vep1.to_bytes();
                if let Err(e) = socket.send(&payload, &self.dest_vep1).await {
                    log::warn!("VEP1 send error: {}. Retrying on next tick.", e);
                }
                // Key-switch state rides in WBSD byte 8 (ISO 11783-7 A.11).
                let payload = self.wbsd.to_bytes();
                if let Err(e) = socket.send(&payload, &self.dest_wbsd).await {
                    log::warn!("WBSD send error: {}. Retrying on next tick.", e);
                }
                // Slow-changing tell-tales: parking brake / PTO / retarder
                // (Indicators2) and fuel-low (AuxStat1).
                let payload = self.ind2.to_bytes();
                if let Err(e) = socket.send(&payload, &self.dest_ind2).await {
                    log::warn!("Indicators2 send error: {}. Retrying on next tick.", e);
                }
                let payload = self.aux1.to_bytes();
                if let Err(e) = socket.send(&payload, &self.dest_aux1).await {
                    log::warn!("AuxStat1 send error: {}. Retrying on next tick.", e);
                }
            }
            other => log::warn!("unexpected timer id {}", other),
        }
        Ok(())
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();

    let verbosity = args.common.verbosity();
    init_logging(verbosity);

    // cabd multiplexes several PGNs on one socket: the standard LightingCommand
    // (65089, prio 3), WBSD (65096, prio 3) and VEP1 (65271, prio 6), plus the
    // MAN proprietary tell-tale frames (65441/65442/65443). A socket carries one
    // send priority, so use the most urgent (3) - the lighting command is never
    // under-prioritized; the others ride at 3, higher than their spec priority
    // (the safe direction). The cluster keys tell-tales off PGN + source address,
    // not priority. Per-message priority would be needed to emit each at its
    // exact default.
    let (socket, ifindex) = setup_broadcast_socket(
        &args.common,
        "hcan-cabd",
        MAN_SA_BODY_CONTROLLER,
        ISO_11783_PRIO_65089_LIGHTING_CMD,
    )
    .await?;

    // All frames are proprietary-B / broadcast: global destination, no name.
    let broadcast_dest = |pgn: u32| {
        J1939Addr::new(ifindex, pgn)
            .with_address(J1939_NO_ADDR)
            .with_name(J1939_NO_NAME)
    };

    let snapshot_source = SnapshotSource::from_cli(
        &args.telemetry.source,
        &args.telemetry.instance,
        args.telemetry.snapshot_path.as_deref(),
    )?;
    log::info!("hcan-cabd telemetry source: {}", snapshot_source.describe());

    let component = Cabd {
        vep1: Vep1::new(),
        wbsd: Wbsd::new(),
        lighting: LightingCmd::new(),
        ind3: Indicators3::default(),
        ind2: Indicators2::default(),
        aux1: AuxStat1::default(),
        dest_vep1: broadcast_dest(SAE_J1939_PGN_65271_VEP1),
        dest_wbsd: broadcast_dest(ISO_11783_PGN_65096_WBSD),
        dest_lighting: broadcast_dest(ISO_11783_PGN_65089_LIGHTING_CMD),
        dest_ind3: broadcast_dest(MAN_PGN_65443_INDICATORS_3),
        dest_ind2: broadcast_dest(MAN_PGN_65442_INDICATORS_2),
        dest_aux1: broadcast_dest(MAN_PGN_65441_AUX_STAT_1),
        start: tokio::time::Instant::now(),
        source: Box::new(TelemetryCab::new(snapshot_source)),
    };

    heavy_can_daemon::run(component, socket, RunConfig::new("hcan-cabd", verbosity)).await
}
