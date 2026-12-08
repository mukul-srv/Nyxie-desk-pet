//! What Nyxie notices about the pointer and about typing. Only the pointer
//! position and the time of the last input are used; keys are never read.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sense {
    /// The pointer rushed past her.
    Duck,
    /// Rubbed back and forth over her.
    Stroke,
    /// A burst of input while the pointer rests.
    Typing,
}

#[derive(Default)]
pub struct Senses {
    last: Option<(f32, (f32, f32))>,
    /// Stroke: current direction, its furthest x, and when the last turns happened.
    heading: f32,
    extreme: f32,
    turns: Vec<f32>,
    /// Typing: when the burst began, its latest input and how many were seen.
    burst: Option<(f32, f32, u32)>,
    quiet_until: [f32; 3],
}

/// Distance from the origin to the segment `a`-`b`.
fn passes_by(a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (-(a.0 * dx + a.1 * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    (a.0 + dx * t).hypot(a.1 + dy * t)
}

impl Senses {
    /// `pointer` is relative to her face in 96-dpi pixels; `idle` is ms since
    /// the last input; `over` means the pointer is on her.
    pub fn sense(&mut self, now: f32, pointer: (f32, f32), over: bool, pressed: bool, idle: f32) -> Option<Sense> {
        let (then, from) = self.last.replace((now, pointer)).unwrap_or((now, pointer));
        let dt = now - then;
        let moved = (pointer.0 - from.0).hypot(pointer.1 - from.1);

        if moved > 0.5 || pressed {
            self.burst = None;
        } else {
            let input_at = now - idle;
            match self.burst {
                Some((began, latest, count)) if input_at - latest < 900.0 && now - latest < 900.0 => {
                    let new = input_at > latest + 30.0;
                    self.burst = Some((began, latest.max(input_at), count + u32::from(new)));
                }
                _ => self.burst = (idle < 200.0).then_some((now, input_at, 1)),
            }
        }

        let mut sense = None;
        if over && !pressed {
            let x = pointer.0;
            if (x - self.extreme) * self.heading > 0.0 {
                self.extreme = x;
            } else if (x - self.extreme).abs() >= 10.0 {
                if self.heading != 0.0 {
                    self.turns.push(now);
                }
                self.heading = (x - self.extreme).signum();
                self.extreme = x;
            }
            self.turns.retain(|&at| now - at < 1500.0);
            if self.turns.len() >= 3 {
                self.turns.clear();
                sense = Some(Sense::Stroke);
            }
        } else {
            self.heading = 0.0;
            self.extreme = pointer.0;
            self.turns.clear();
            // 2.5 px/ms is a flick, well above ordinary aiming.
            if !pressed && (1.0..150.0).contains(&dt) && moved / dt > 2.5 && passes_by(from, pointer) < 110.0 {
                sense = Some(Sense::Duck);
            }
        }
        if sense.is_none() && self.burst.is_some_and(|(began, _, count)| now - began >= 3000.0 && count >= 10) {
            sense = Some(Sense::Typing);
        }

        let sense = sense?;
        let (slot, rest) = match sense {
            Sense::Duck => (0, 12_000.0),
            Sense::Stroke => (1, 2500.0),
            Sense::Typing => (2, 120_000.0),
        };
        if now < self.quiet_until[slot] {
            return None;
        }
        self.quiet_until[slot] = now + rest;
        Some(sense)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(senses: &mut Senses, frames: impl IntoIterator<Item = ((f32, f32), bool, f32)>, start: f32) -> Vec<Sense> {
        frames.into_iter().enumerate()
            .filter_map(|(i, (at, over, idle))| senses.sense(start + i as f32 * 40.0, at, over, false, idle))
            .collect()
    }

    #[test]
    fn a_rushing_pointer_ducks_her_once() {
        let rush = || (-3..4).map(|i| ((i as f32 * 160.0, 30.0), false, 0.0));
        let mut senses = Senses::default();
        assert_eq!(run(&mut senses, rush(), 0.0), [Sense::Duck]);
        assert_eq!(run(&mut senses, rush(), 1000.0), []);
        let slow = (-30..30).map(|i| ((i as f32 * 12.0, 30.0), false, 0.0));
        assert_eq!(run(&mut Senses::default(), slow, 0.0), []);
        let far = (-3..4).map(|i| ((i as f32 * 160.0, 500.0), false, 0.0));
        assert_eq!(run(&mut Senses::default(), far, 0.0), []);
    }

    #[test]
    fn rubbing_back_and_forth_is_a_stroke() {
        let rub = (0..40).map(|i| (([-30.0, -10.0, 10.0, 30.0, 10.0, -10.0][i % 6], 0.0), true, 0.0));
        assert_eq!(run(&mut Senses::default(), rub, 0.0), [Sense::Stroke]);
        let pass = (-10..11).map(|i| ((i as f32 * 8.0, 0.0), true, 0.0));
        assert_eq!(run(&mut Senses::default(), pass, 0.0), []);
    }

    #[test]
    fn steady_typing_perks_her_up_but_silence_and_mouse_use_do_not() {
        // A key every 160 ms, sampled each 40 ms frame.
        let typing = (0..150).map(|i| ((400.0, 400.0), false, (i % 4) as f32 * 40.0));
        assert_eq!(run(&mut Senses::default(), typing, 0.0), [Sense::Typing]);
        let silent = (0..150).map(|i| ((400.0, 400.0), false, i as f32 * 40.0));
        assert_eq!(run(&mut Senses::default(), silent, 0.0), []);
        let mousing = (0..150).map(|i| ((400.0 + i as f32 * 3.0, 400.0), false, 0.0));
        assert_eq!(run(&mut Senses::default(), mousing, 0.0), []);
    }
}
