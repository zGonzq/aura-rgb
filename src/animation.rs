use crate::profile::{Color, Config, Effect, Light};
use std::f32::consts::TAU;
use std::time::Duration;

#[derive(Clone, Copy)]
pub enum Target {
    Board,
    Memory,
}

pub fn streamed(light: Light, sync: bool) -> bool {
    match light.effect {
        Effect::Fixed | Effect::Off | Effect::Key(_) => false,
        Effect::Rainbow => sync,
        _ => true,
    }
}

pub const FRAME_PERIOD: Duration = Duration::from_nanos(33_333_333);
const STEP_FADE: Duration = Duration::from_millis(800);

fn step_phase(seconds: u8, elapsed: Duration) -> Duration {
    Duration::from_nanos((elapsed.as_nanos() % (u128::from(seconds) * 1_000_000_000)) as u64)
}

pub fn next_frame(cfg: &Config, elapsed: Duration) -> Option<Duration> {
    let lights = [Some(cfg.board), cfg.ram.then(|| cfg.memory_light())];
    let mut effects = lights
        .into_iter()
        .flatten()
        .filter(|light| streamed(*light, cfg.sync))
        .map(|light| light.effect)
        .peekable();
    effects.peek()?;
    let period = FRAME_PERIOD.as_nanos();
    let remaining = Duration::from_nanos((period - elapsed.as_nanos() % period) as u64);
    Some(if effects.all(|effect| effect == Effect::Sequence) {
        let step = Duration::from_secs(u64::from(cfg.seconds));
        let phase = step_phase(cfg.seconds, elapsed);
        let fade_start = step - STEP_FADE;
        elapsed
            + if phase < fade_start {
                fade_start - phase
            } else if step - phase <= remaining + Duration::from_millis(1) {
                step - phase
            } else {
                remaining
            }
    } else {
        elapsed + remaining
    })
}

fn scale(rgb: Color, gain: f32) -> Color {
    rgb.map(|v| (f32::from(v) * gain.clamp(0.0, 1.0)).round() as u8)
}

fn blend(a: Color, b: Color, progress: f32) -> Color {
    std::array::from_fn(|i| {
        (f32::from(a[i]) * (1.0 - progress) + f32::from(b[i]) * progress).round() as u8
    })
}

fn hue(turn: f32) -> Color {
    let wheel = [
        [255, 0, 0],
        [255, 255, 0],
        [0, 255, 0],
        [0, 255, 255],
        [0, 0, 255],
        [255, 0, 255],
    ];
    let step = turn.rem_euclid(1.0) * wheel.len() as f32;
    let i = step.floor() as usize % wheel.len();
    blend(wheel[i], wheel[(i + 1) % wheel.len()], step.fract())
}

fn pulse(turn: f32) -> f32 {
    0.5 - 0.5 * (turn * TAU).cos()
}

pub fn sample(
    cfg: &Config,
    target: Target,
    elapsed: Duration,
    pixel: usize,
    count: usize,
) -> Color {
    let board = matches!(target, Target::Board) || cfg.sync;
    let light = if board { cfg.board } else { cfg.memory };
    let turn = (elapsed.as_secs_f64() / f64::from(cfg.seconds) % cfg.steps.len() as f64) as f32;
    // A normalized position lets devices with different LED counts share the same phase.
    let pos = pixel as f32 / count.max(1) as f32;
    match light.effect {
        Effect::Fixed | Effect::Key(_) => light.rgb,
        Effect::Off => [0; 3],
        Effect::Breath => scale(light.rgb, pulse(turn)),
        Effect::Strobe => scale(light.rgb, if turn.fract() < 0.06 { 1.0 } else { 0.0 }),
        Effect::Cycle => hue(turn),
        Effect::Rainbow => hue(turn - pos),
        Effect::Stars => {
            let phase = pos * 7.41 + (pos * 59.27).sin();
            scale(light.rgb, 0.08 + 0.92 * pulse(turn + phase).powi(8))
        }
        Effect::Star => {
            let phase = turn + pos * 11.75;
            scale(
                hue(pos + phase.floor() * 0.21),
                0.025 + 0.975 * pulse(phase).powi(6),
            )
        }
        Effect::Comet => {
            let tail = (turn - pos).rem_euclid(1.0);
            let trailing = (1.0 - tail / 0.42).max(0.0).powi(2);
            let leading = (1.0 - (1.0 - tail) / 0.14).max(0.0).powi(2);
            scale(light.rgb, trailing.max(leading).max(0.01))
        }
        Effect::Tide => scale(light.rgb, 0.15 + 0.85 * pulse(turn - pos)),
        Effect::Sequence | Effect::Blend => {
            let a = turn.floor() as usize % cfg.steps.len();
            let color = |i: usize| {
                if board {
                    cfg.steps[i].board
                } else {
                    cfg.steps[i].ram
                }
            };
            let first = color(a);
            let progress = if light.effect == Effect::Blend {
                turn.fract()
            } else {
                let onset = Duration::from_secs(u64::from(cfg.seconds)) - STEP_FADE;
                let t = step_phase(cfg.seconds, elapsed)
                    .saturating_sub(onset)
                    .as_secs_f32()
                    / STEP_FADE.as_secs_f32();
                t * t * (3.0 - 2.0 * t)
            };
            blend(first, color((a + 1) % cfg.steps.len()), progress)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sync_mirrors_the_board_palette_and_phase() {
        let mut c = Config::default();
        c.board.effect = Effect::Blend;
        c.sync = true;
        let mut c = Config::parse(&c.to_text()).unwrap();
        let time = Duration::from_millis(2500);
        let a = sample(&c, Target::Board, time, 0, 16);
        let b = sample(&c, Target::Memory, time, 0, 6);
        assert_eq!(a, b);
        assert_ne!(a, c.steps[0].board);
        assert_ne!(a, c.steps[1].board);
        c.sync = false;
        assert_eq!(sample(&c, Target::Memory, time, 0, 6), c.memory.rgb);
    }

    #[test]
    fn static_devices_do_not_schedule_frames() {
        let mut c = Config::default();
        c.board.effect = Effect::Rainbow;
        assert_eq!(next_frame(&c, Duration::ZERO), None);
        c.sync = true;
        assert_eq!(next_frame(&c, Duration::ZERO), Some(FRAME_PERIOD));
        c.board.effect = Effect::Sequence;
        assert_eq!(
            next_frame(&c, Duration::ZERO),
            Some(Duration::from_millis(4200))
        );
    }

    #[test]
    fn sequence_holds_then_fades_and_rolls_over() {
        let mut c = Config::default();
        c.board.effect = Effect::Sequence;
        let color = |millis| sample(&c, Target::Board, Duration::from_millis(millis), 0, 16);
        assert_eq!(color(4190), c.steps[0].board);
        assert_eq!(color(4600), blend(c.steps[0].board, c.steps[1].board, 0.5));
        assert_eq!(color(5000), c.steps[1].board);
        assert_eq!(color(10000), c.steps[0].board);
        assert_eq!(
            next_frame(&c, Duration::from_millis(4999)),
            Some(Duration::from_millis(5000))
        );
    }
}
