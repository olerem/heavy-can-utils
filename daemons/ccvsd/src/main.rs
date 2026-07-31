#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! J1939 Cruise Control / Vehicle Speed (CCVS1) emulator, built on the shared
//! [`heavy_can_daemon`] skeleton.
//!
//! The road speed comes from the shared [`vehicle_model::VehicleModel`] via the
//! [`source::SpeedSource`] seam, so it is the *same* speed `vdhrd` integrates for
//! the odometer and `etc2d` reads for its gear - one vehicle, one coherent
//! motion state across CFs. Swapping the source for a real sensor or a bridge
//! leaves the loop and the [`Ccvs1`] encoder untouched.

mod source;

use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use clap::Parser;
use heavy_can_cli::{CommonArgs, TelemetryArgs, setup_broadcast_emitter};
use heavy_can_core::diag::init_logging;
use heavy_can_core::j1939_async::AsyncJ1939Socket;
use heavy_can_core::j1939_socket::J1939Addr;
use heavy_can_daemon::{Component, RunConfig, Timer};
use j1939::address::SAE_J1939_ADDR_ENGINE_1;
use j1939::interval::SAE_J1939_INTERVAL_65265_CCVS1_MS;
use j1939::payloads::ccvs1::Ccvs1;
use j1939::pgn::SAE_J1939_PGN_65265_CCVS1;
use j1939::priority::SAE_J1939_PRIO_65265_CCVS1;
use j1939::spn::SAE_J1939_SPN_STATE_NOT_AVAILABLE;
use source::{SpeedSource, TelemetrySpeed};
use telemetry::SnapshotSource;
use vehicle_model::MotionPhase;

const TIMER_CCVS1: usize = 0;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-ccvsd",
    about = "J1939 Cruise Control/Vehicle Speed (CCVS) module emulator",
    arg_required_else_help = true
)]
struct Args {
    #[command(flatten)]
    common: CommonArgs,
    #[command(flatten)]
    telemetry: TelemetryArgs,
}

struct Ccvsd {
    payload: Ccvs1,
    /// Where the road speed comes from (scripted sim today; swappable).
    source: Box<dyn SpeedSource>,
    dest_addr: J1939Addr,
    start: tokio::time::Instant,
    phase: Option<MotionPhase>,
}

#[async_trait]
impl Component for Ccvsd {
    fn timers(&self) -> Vec<Timer> {
        vec![Timer::new(
            TIMER_CCVS1,
            Duration::from_millis(SAE_J1939_INTERVAL_65265_CCVS1_MS),
        )]
    }

    fn wants_rx(&self) -> bool {
        false
    }

    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        log::info!(
            "CCVS1 emulator started (PGN {}, {} ms cadence)",
            SAE_J1939_PGN_65265_CCVS1,
            SAE_J1939_INTERVAL_65265_CCVS1_MS
        );
        Ok(())
    }

    async fn on_tick(&mut self, _timer_id: usize, socket: &AsyncJ1939Socket) -> Result<()> {
        let s = self.source.sample(self.start.elapsed());
        self.payload.set_vehicle_speed_kmh(s.speed_kmh as f64);

        // SPN 70 Parking Brake Switch states (CCVS1 byte 1, bits 3-4).
        const PARK_BRAKE_NOT_SET: u8 = 0b00;
        const PARK_BRAKE_SET: u8 = 0b01;

        // The brake/clutch discretes track the motion phase.
        match s.phase {
            MotionPhase::Parked => {
                // Parking brake set, service brake depressed.
                self.payload.set_parking_brake_switch(PARK_BRAKE_SET);
                self.payload.set_brake_switch(0x1);
                self.payload
                    .set_clutch_switch(SAE_J1939_SPN_STATE_NOT_AVAILABLE);
            }
            MotionPhase::Accelerating
            | MotionPhase::Cruising
            | MotionPhase::Reversing
            | MotionPhase::Working => {
                // Moving under power (including reverse and field creep): parking
                // brake released, no service brake.
                self.payload.set_parking_brake_switch(PARK_BRAKE_NOT_SET);
                self.payload.set_brake_switch(0x0);
                self.payload
                    .set_clutch_switch(SAE_J1939_SPN_STATE_NOT_AVAILABLE);
            }
            MotionPhase::Braking => {
                // Moving stop via service brake and clutch; parking brake not set.
                self.payload.set_parking_brake_switch(PARK_BRAKE_NOT_SET);
                self.payload.set_brake_switch(0x1);
                self.payload.set_clutch_switch(0x1);
            }
        }

        if self.phase != Some(s.phase) {
            log::debug!("vehicle phase -> {}", s.phase.label());
            self.phase = Some(s.phase);
        }

        let bytes = self.payload.to_bytes();
        if let Err(e) = socket.send(&bytes, &self.dest_addr).await {
            log::warn!("Send error: {}. Retrying on next tick.", e);
        }
        Ok(())
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();

    let verbosity = args.common.verbosity();
    init_logging(verbosity);

    let (socket, dest_addr) = setup_broadcast_emitter(
        &args.common,
        "hcan-ccvsd",
        SAE_J1939_ADDR_ENGINE_1,
        SAE_J1939_PGN_65265_CCVS1,
        SAE_J1939_PRIO_65265_CCVS1,
    )
    .await?;

    let snapshot_source = SnapshotSource::from_cli(
        &args.telemetry.source,
        &args.telemetry.instance,
        args.telemetry.snapshot_path.as_deref(),
    )?;
    log::info!(
        "hcan-ccvsd telemetry source: {}",
        snapshot_source.describe()
    );

    let component = Ccvsd {
        payload: Ccvs1::new(),
        source: Box::new(TelemetrySpeed::new(snapshot_source)),
        dest_addr,
        start: tokio::time::Instant::now(),
        phase: None,
    };

    heavy_can_daemon::run(component, socket, RunConfig::new("hcan-ccvsd", verbosity)).await
}
