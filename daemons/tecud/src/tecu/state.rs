// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

use iso11783::payloads::language::LanguageCommand;

#[derive(Debug, Clone, Copy)]
pub struct TractorState {
    pub engine_speed_rpm: f32,
    pub wheel_speed_kmh: f32,
    pub wheel_distance_m: f32,
    /// Wheel-based machine direction (A.10). 3 = not available.
    pub wheel_direction: u8,

    /// Ground-based speed (A.5), km/h. `NaN` = no ground-speed source seen.
    pub ground_speed_kmh: f32,
    /// Ground-based distance (A.6), metres.
    pub ground_distance_m: f32,
    /// Ground-based machine direction (A.7). 3 = not available.
    pub ground_direction: u8,

    pub pto_speed_rpm: f32,
    pub pto_engaged: u8,

    pub hitch_position: f32,
    pub hitch_in_work: u8,
    /// Rear draft (A.19.8), newtons. `NaN` = not available.
    pub hitch_draft_n: f32,
    /// Rear nominal lower link force (A.19.10), percent. `NaN` = not available.
    pub hitch_nominal_force_pct: f32,

    pub key_switch: u8,

    /// Maximum time of tractor power (A.12), minutes. Config; `0xFF` = not set.
    pub max_power_time_min: u8,
    /// Last maintain-ECU-power request from an implement (A.13). 3 = don't care.
    pub maintain_ecu_power_req: u8,
    /// Last maintain-actuator-power request from an implement (A.14). 3 = don't care.
    pub maintain_actuator_power_req: u8,

    /// The full lighting command (ISO 11783-7 B.18, all 32 fields), forwarded
    /// verbatim. `0xFF`x8 = every lamp "don't care" until a command is seen.
    pub lighting: [u8; 8],

    /// Auxiliary valve 0 estimated (B.11) and measured (B.12) flow, forwarded
    /// verbatim. `0xFF`x8 = not available until a valve controller reports.
    pub aux_valve0_estimated: [u8; 8],
    pub aux_valve0_measured: [u8; 8],

    /// Stored language/units parameters (ISO 11783-7 B.21), served and broadcast
    /// by the TECU. Set from config at startup; "no action" until then.
    pub language: LanguageCommand,
}

impl Default for TractorState {
    fn default() -> Self {
        Self {
            // Engine speed unknown until an EEC1 is seen on the PT bus; NaN keeps
            // the emitted EEC1 field at its 0xFFFF "not available" default
            // (guard-on-emit), not a value clamped into the data range.
            engine_speed_rpm: f32::NAN,

            // SPN 84 (Wheel-Based Vehicle Speed): 0xFFFF is Not Available. 65535 * 0.00390625 =
            // 255.996
            wheel_speed_kmh: 255.996,
            wheel_distance_m: 0.0,
            wheel_direction: 3, // not available

            // Ground speed unknown until a GBSD is seen on the PT bus; NaN keeps
            // the emitted field at its "not available" default.
            ground_speed_kmh: f32::NAN,
            ground_distance_m: 0.0,
            ground_direction: 3, // not available

            // Rear PTO speed unknown until a rear-PTO message is seen on the PT
            // bus; NaN keeps the emitted field at its 0xFFFF "not available"
            // default rather than a value clamped into the data range.
            pto_speed_rpm: f32::NAN,
            pto_engaged: 3, // 3 = Not Available

            // Rear hitch position unknown until an AHR1 is seen on the PT bus;
            // NaN keeps the emitted field at its 0xFF "not available" default
            // rather than a value clamped into the 0..100 % data range.
            hitch_position: f32::NAN,
            hitch_in_work: 3,
            // Draft/force unknown until an AHR1 is seen on the PT bus; NaN keeps
            // the emitted field at its 0xFF/0xFFFF "not available" default.
            hitch_draft_n: f32::NAN,
            hitch_nominal_force_pct: f32::NAN,

            key_switch: 3,

            // Max power time comes from config; requests default to "don't care".
            max_power_time_min: 0xFF,
            maintain_ecu_power_req: 3,
            maintain_actuator_power_req: 3,

            // No lighting command seen yet: every lamp "don't care".
            lighting: [0xFF; 8],

            // No aux-valve controller seen yet: not available.
            aux_valve0_estimated: [0xFF; 8],
            aux_valve0_measured: [0xFF; 8],

            // No language configured yet: all "no action".
            language: LanguageCommand::new(),
        }
    }
}
