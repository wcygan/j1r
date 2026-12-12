//! Opt-in offline frame timing on real content, including texture upload,
//! presentation backpressure and the event loop between frame starts.
use super::*;
const SCENES: [&str; 5] = ["jobs", "reader", "divider", "collections", "sources"];
const WARM: usize = 30;
const N: usize = 240;

#[derive(Default)]
pub(super) struct Probe {
    frame: usize,
    last: Option<Instant>,
    intervals: Vec<f64>,
    cpu: Vec<f64>,
}
fn percentile(v: &mut [f64], pct: usize) -> f64 {
    v.sort_by(f64::total_cmp);
    v[(v.len() * pct).div_ceil(100) - 1]
}
impl Desktop {
    pub(super) fn probe(&mut self, ctx: &Context, input: &mut RawInput) {
        let Some(p) = self.probe.as_mut() else { return };
        let t = Instant::now();
        let scene = p.frame / (WARM + N);
        let n = p.frame % (WARM + N);
        if n == 0 && scene > 0 {
            let fps = p.intervals.len() as f64 * 1000. / p.intervals.iter().sum::<f64>();
            let slow = p.intervals.iter().filter(|&&x| x > 12.5).count();
            println!(
                "{} fps={fps:.2} median={:.3}ms p95={:.3}ms p99={:.3}ms >12.5ms={slow}/{} ui_p95={:.3}ms",
                SCENES[scene - 1],
                percentile(&mut p.intervals, 50),
                percentile(&mut p.intervals, 95),
                percentile(&mut p.intervals, 99),
                p.intervals.len(),
                percentile(&mut p.cpu, 95)
            );
            p.intervals.clear();
            p.cpu.clear();
        }
        if scene >= SCENES.len() {
            self.probe = None;
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if n >= WARM
            && let Some(last) = p.last
        {
            p.intervals
                .push(t.duration_since(last).as_secs_f64() * 1000.);
        }
        p.last = Some(t);
        p.frame += 1;
        if n == 0 {
            self.change_tab(match scene {
                3 => Tab::Collections,
                4 => Tab::Sources,
                _ => Tab::Search,
            });
        }
        if scene == 2 {
            self.split_fraction = 0.41 + 0.08 * (n as f32 * 0.052).sin();
        } else {
            let x = if scene == 1 { 890. } else { 280. };
            input.events.push(Event::PointerMoved(pos2(x, 440.)));
            let speed = match scene {
                0 => 35.,
                1 => 10.,
                3 => 14.,
                _ => 70.,
            };
            input.events.push(Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0., -speed),
                modifiers: Modifiers::NONE,
            });
        }
        ctx.request_repaint();
    }
    pub(super) fn record(&mut self) {
        if let Some(p) = &mut self.probe
            && let Some(last) = p.last
            && (p.frame - 1) % (WARM + N) >= WARM
        {
            p.cpu.push(last.elapsed().as_secs_f64() * 1000.);
        }
    }
}

// On macOS winit turns precise trackpad input (including inertia) into
// points, and physical wheel notches into lines. egui smooths both above
// eight points. Use the native deltas through the end of each gesture,
// preserving egui's axis remapping, wheel smoothing and zoom handling.
#[cfg(target_os = "macos")]
pub(super) fn native_scroll(input: &mut InputState, precise: &mut bool) {
    for event in &input.events {
        if let Event::MouseWheel {
            unit, modifiers, ..
        } = event
        {
            *precise =
                matches!(unit, MouseWheelUnit::Point) && !modifiers.command && !modifiers.ctrl;
        }
    }
    if *precise {
        input.smooth_scroll_delta = input.raw_scroll_delta;
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn precise_motion_has_no_extra_tail_but_wheel_and_zoom_keep_egui_behavior() {
        let mut precise = false;
        let mut input = InputState::default();
        let delta = vec2(0., -35.);
        let wheel = |unit, modifiers| Event::MouseWheel {
            unit,
            delta,
            modifiers,
        };
        input
            .events
            .push(wheel(MouseWheelUnit::Point, Modifiers::NONE));
        input.raw_scroll_delta = delta;
        input.smooth_scroll_delta = delta * 0.2;
        native_scroll(&mut input, &mut precise);
        assert_eq!(input.smooth_scroll_delta, delta);
        input.events.clear();
        input.raw_scroll_delta = Vec2::ZERO;
        native_scroll(&mut input, &mut precise);
        assert_eq!(input.smooth_scroll_delta, Vec2::ZERO);
        input
            .events
            .push(wheel(MouseWheelUnit::Line, Modifiers::NONE));
        input.smooth_scroll_delta = delta * 0.2;
        native_scroll(&mut input, &mut precise);
        assert_eq!(input.smooth_scroll_delta, delta * 0.2);
        input.events = vec![wheel(MouseWheelUnit::Point, Modifiers::COMMAND)];
        input.raw_scroll_delta = delta;
        input.smooth_scroll_delta = Vec2::ZERO;
        native_scroll(&mut input, &mut precise);
        assert_eq!(input.smooth_scroll_delta, Vec2::ZERO);
    }
}
