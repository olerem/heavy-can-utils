// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! ratatui rendering of a [`ClusterState`] as a truck instrument cluster.

use cluster::ClusterState;
use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, Gauge, Paragraph, Wrap};

/// Below this service-brake pressure the cluster raises a low-air warning.
const LOW_AIR_BAR: f32 = 5.5;

/// Draw the whole dashboard. `self_test` renders the power-on lamp/gauge check
/// (all gauges swept, all tell-tales lit) instead of live data.
pub fn draw(f: &mut Frame, s: &ClusterState, self_test: bool) {
    let rows = Layout::vertical([
        Constraint::Length(1), // title
        Constraint::Length(3), // gauges
        Constraint::Length(3), // drivetrain
        Constraint::Length(4), // tell-tales
        Constraint::Min(3),    // warnings / DTCs
    ])
    .split(f.area());

    let subtitle = if self_test {
        Span::styled("— self-test  ", Style::new().fg(Color::Yellow))
    } else {
        Span::styled("— live J1939  ", Style::new().fg(Color::DarkGray))
    };
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("  MAN cluster ", Style::new().fg(Color::White).bold()),
            subtitle,
            Span::styled("[q] quit", Style::new().fg(Color::DarkGray)),
        ])),
        rows[0],
    );

    draw_gauges(f, rows[1], &s.gauges);
    draw_drivetrain(f, rows[2], s);
    draw_telltales(f, rows[3], &s.telltales);
    draw_warnings(f, rows[4], s, self_test);
}

/// A synthetic [`ClusterState`] for the power-on self-test: every gauge deflected
/// to `frac` of full scale and every tell-tale lit (the bulb check).
pub fn self_test_state(frac: f32) -> ClusterState {
    let mut s = ClusterState::new();
    let g = &mut s.gauges;
    g.engine_rpm = Some(frac * 3000.0);
    g.road_speed_kmh = Some(frac * 125.0);
    g.coolant_temp_c = Some(frac * 120.0);
    g.fuel_level_pct = Some(frac * 100.0);
    g.supply_pressure_bar = Some(frac * 12.0);
    g.air_primary_bar = Some(frac * 12.0);
    g.air_secondary_bar = Some(frac * 12.0);
    g.selected_gear = Some(0);

    let t = &mut s.telltales;
    t.turn_left = true;
    t.turn_right = true;
    t.high_beam = true;
    t.low_beam = true;
    t.parking_brake = true;
    t.pto = true;
    t.abs_tractor = true;
    t.abs_trailer = true;
    t.fuel_low = true;
    t.washer_fluid_low = true;
    t.esp_failure = true;
    t.emergency_off = true;
    t.reverse_gear = true;
    t.retarder_level = 5;
    s
}

fn draw_gauges(f: &mut Frame, area: Rect, g: &cluster::Gauges) {
    let cols = Layout::horizontal([Constraint::Ratio(1, 4); 4]).split(area);

    gauge(
        f,
        cols[0],
        "SPEED km/h",
        g.road_speed_kmh,
        125.0,
        fmt(g.road_speed_kmh, 0, ""),
        Color::Cyan,
    );
    // The tach dial carries an embedded "bar" LCD (pneumatic supply pressure);
    // show it alongside the rpm value in the tach gauge's label.
    let rpm_label = match g.supply_pressure_bar {
        Some(p) => format!("{} \u{b7} {p:.1}bar", fmt(g.engine_rpm, 0, "")),
        None => fmt(g.engine_rpm, 0, ""),
    };
    gauge(
        f,
        cols[1],
        "RPM",
        g.engine_rpm,
        3000.0, // MAN tach reads 0..3000 (0..30 x100 1/min)
        rpm_label,
        Color::Yellow,
    );
    // Coolant colored by temperature band.
    let coolant_color = match g.coolant_temp_c {
        Some(t) if t >= 100.0 => Color::Red,
        Some(t) if t < 60.0 => Color::Blue,
        _ => Color::Green,
    };
    gauge(
        f,
        cols[2],
        "COOLANT C",
        g.coolant_temp_c,
        120.0,
        fmt(g.coolant_temp_c, 0, ""),
        coolant_color,
    );
    // Fuel red when low.
    let fuel_color = match g.fuel_level_pct {
        Some(p) if p < 12.0 => Color::Red,
        _ => Color::Green,
    };
    gauge(
        f,
        cols[3],
        "FUEL %",
        g.fuel_level_pct,
        100.0,
        fmt(g.fuel_level_pct, 0, ""),
        fuel_color,
    );
}

/// One labelled gauge, `ratio` clamped so ratatui never panics.
fn gauge(
    f: &mut Frame,
    area: Rect,
    title: &str,
    value: Option<f32>,
    full: f32,
    label: String,
    color: Color,
) {
    let ratio = value
        .map(|v| (v / full).clamp(0.0, 1.0) as f64)
        .unwrap_or(0.0);
    let style = if value.is_some() {
        Style::new().fg(color)
    } else {
        Style::new().fg(Color::DarkGray)
    };
    f.render_widget(
        Gauge::default()
            .block(Block::default().borders(Borders::ALL).title(title))
            .gauge_style(style)
            .ratio(ratio)
            .label(label),
        area,
    );
}

fn draw_drivetrain(f: &mut Frame, area: Rect, s: &ClusterState) {
    let gear = match s.gauges.selected_gear {
        Some(0) => "N".to_string(),
        Some(g) if g < 0 => format!("R{}", -g),
        Some(g) => format!("D{g}"),
        None => "-".to_string(),
    };
    let retarder = if s.telltales.retarder_level > 0 {
        format!("RET {}", s.telltales.retarder_level)
    } else {
        "RET -".to_string()
    };
    let air = |p: Option<f32>| p.map(|x| format!("{x:.1}")).unwrap_or_else(|| "--".into());
    let odo = s
        .gauges
        .odometer_km
        .map(|x| format!("{x:.0} km"))
        .unwrap_or_else(|| "-- km".into());
    let line = Line::from(vec![
        Span::styled("  GEAR ", Style::new().fg(Color::DarkGray)),
        Span::styled(format!("{gear:<4}"), Style::new().fg(Color::White).bold()),
        Span::styled("  ", Style::new()),
        Span::styled(
            format!("{retarder:<6}"),
            if s.telltales.retarder_level > 0 {
                Style::new().fg(Color::Magenta).bold()
            } else {
                Style::new().fg(Color::DarkGray)
            },
        ),
        Span::styled("  AIR ", Style::new().fg(Color::DarkGray)),
        Span::styled(
            format!(
                "{}/{} bar",
                air(s.gauges.air_primary_bar),
                air(s.gauges.air_secondary_bar)
            ),
            Style::new().fg(Color::Cyan),
        ),
        Span::styled("   ODO ", Style::new().fg(Color::DarkGray)),
        Span::styled(odo, Style::new().fg(Color::White)),
    ]);
    f.render_widget(
        Paragraph::new(line).block(Block::default().borders(Borders::ALL).title("DRIVETRAIN")),
        area,
    );
}

fn draw_telltales(f: &mut Frame, area: Rect, t: &cluster::Telltales) {
    let l1 = Line::from(vec![
        lamp(t.turn_left, "< L", Color::Green),
        lamp(t.turn_right, "R >", Color::Green),
        lamp(t.high_beam, "HIGH", Color::Blue),
        lamp(t.low_beam, "low", Color::Cyan),
        lamp(t.parking_brake, "PARK", Color::Red),
        lamp(t.pto, "PTO", Color::Yellow),
    ]);
    let l2 = Line::from(vec![
        lamp(t.abs_tractor, "ABS", Color::Yellow),
        lamp(t.abs_trailer, "ABS-T", Color::Yellow),
        lamp(t.fuel_low, "FUEL", Color::Yellow),
        lamp(t.washer_fluid_low, "WASH", Color::Yellow),
        lamp(t.esp_failure, "ESP", Color::Red),
        lamp(t.emergency_off, "E-OFF", Color::Red),
        lamp(t.reverse_gear, "REV", Color::White),
    ]);
    f.render_widget(
        Paragraph::new(vec![l1, l2])
            .block(Block::default().borders(Borders::ALL).title("TELL-TALES")),
        area,
    );
}

/// A tell-tale lamp: lit (colored background) or dim.
fn lamp<'a>(on: bool, label: &'a str, color: Color) -> Span<'a> {
    if on {
        Span::styled(
            format!(" {label} "),
            Style::new().fg(Color::Black).bg(color).bold(),
        )
    } else {
        Span::styled(format!(" {label} "), Style::new().fg(Color::DarkGray))
    }
}

fn draw_warnings(f: &mut Frame, area: Rect, s: &ClusterState, self_test: bool) {
    let d = &s.diag;
    let mut lines = Vec::new();

    if self_test {
        lines.push(Line::from(Span::styled(
            " SELF-TEST — lamp & gauge check ",
            Style::new().fg(Color::Black).bg(Color::Yellow).bold(),
        )));
        f.render_widget(
            Paragraph::new(lines)
                .block(Block::default().borders(Borders::ALL).title("DIAGNOSTICS"))
                .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }

    // Low air pressure: derived from the service-brake gauge, not a bus lamp.
    let low_air = s
        .gauges
        .air_primary_bar
        .map(|p| p < LOW_AIR_BAR)
        .unwrap_or(false);
    if low_air {
        lines.push(Line::from(Span::styled(
            " !! LOW AIR PRESSURE !! ",
            Style::new().fg(Color::White).bg(Color::Red).bold(),
        )));
    }
    if d.check_engine_red {
        lines.push(Line::from(Span::styled(
            " !! CHECK ENGINE (STOP) !! ",
            Style::new().fg(Color::White).bg(Color::Red).bold(),
        )));
    } else if d.check_engine_amber {
        lines.push(Line::from(Span::styled(
            " ! CHECK ENGINE ! ",
            Style::new().fg(Color::Black).bg(Color::Yellow).bold(),
        )));
    }
    if d.gearbox_red {
        lines.push(Line::from(Span::styled(
            " !! GEARBOX (STOP) !! ",
            Style::new().fg(Color::White).bg(Color::Red).bold(),
        )));
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            "no active warnings",
            Style::new().fg(Color::Green),
        )));
    }
    for (sa, dtc) in &d.dtcs {
        lines.push(Line::from(Span::styled(
            format!(
                "  DTC SA={sa:#04X} SPN={} FMI={} OC={}",
                dtc.spn, dtc.fmi, dtc.occurrence_count
            ),
            Style::new().fg(Color::Gray),
        )));
    }
    let title = format!("DIAGNOSTICS ({} active DTC)", d.dtcs.len());
    f.render_widget(
        Paragraph::new(lines)
            .block(Block::default().borders(Borders::ALL).title(title))
            .wrap(Wrap { trim: true }),
        area,
    );
}

/// Format an optional gauge value, or "--" when not available.
fn fmt(v: Option<f32>, decimals: usize, unit: &str) -> String {
    match v {
        Some(x) => format!("{x:.decimals$}{unit}"),
        None => "--".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;

    /// Flatten the rendered buffer into a searchable string.
    fn render(state: &ClusterState) -> String {
        render_mode(state, false)
    }

    fn render_mode(state: &ClusterState, self_test: bool) -> String {
        let mut terminal = Terminal::new(TestBackend::new(90, 20)).unwrap();
        terminal.draw(|f| draw(f, state, self_test)).unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    }

    #[test]
    fn renders_the_dashboard_sections() {
        let out = render(&ClusterState::new());
        for section in [
            "SPEED",
            "RPM",
            "COOLANT",
            "FUEL",
            "DRIVETRAIN",
            "TELL-TALES",
            "DIAGNOSTICS",
        ] {
            assert!(out.contains(section), "missing section {section}");
        }
        // Fresh state: no gauge values, no warnings.
        assert!(out.contains("--"));
        assert!(out.contains("no active warnings"));
    }

    #[test]
    fn renders_values_and_check_engine_banner() {
        let mut s = ClusterState::new();
        s.gauges.fuel_level_pct = Some(90.0);
        s.gauges.air_primary_bar = Some(9.0);
        s.gauges.air_secondary_bar = Some(9.0);
        s.gauges.supply_pressure_bar = Some(8.5);
        s.gauges.odometer_km = Some(79619.0);
        s.telltales.low_beam = true;
        s.diag.check_engine_red = true;
        let out = render(&s);
        assert!(out.contains("90")); // fuel gauge value label (unit is in the title)
        assert!(out.contains("CHECK ENGINE"));
        assert!(out.contains("low")); // low-beam tell-tale label
        assert!(out.contains("9.0/9.0 bar")); // dual air pressure
        assert!(out.contains("79619 km")); // odometer
        assert!(out.contains("8.5bar")); // tach supply-pressure LCD readout
    }

    #[test]
    fn self_test_lights_everything() {
        let swept = self_test_state(1.0);
        let out = render_mode(&swept, true);
        assert!(out.contains("self-test")); // title
        assert!(out.contains("SELF-TEST")); // diagnostics banner
        // A couple of tell-tales are lit rather than dim; their labels render.
        assert!(out.contains("PARK"));
        assert!(out.contains("ABS"));
    }

    #[test]
    fn low_air_pressure_raises_a_warning() {
        let mut s = ClusterState::new();
        s.gauges.air_primary_bar = Some(4.0); // below 5.5 bar
        s.gauges.air_secondary_bar = Some(4.0);
        let out = render(&s);
        assert!(out.contains("LOW AIR"));
    }
}
