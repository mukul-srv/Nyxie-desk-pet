//! The hype engine: decides when the pet should say something.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::activity::{Activity, Category, Transition};
use crate::sound::Sound;
use crate::spotify::Music;

pub struct Say {
    pub text: String,
    pub mood: &'static str,
    pub ms: u32,
    /// None for idle chatter, which stays silent.
    pub sound: Option<Sound>,
}

/// Idle speech bubbles, grouped under `[section]` headers.
const CHATTER: &str = include_str!("../assets/nyxie/lines.txt");
/// How many recent bubbles may not repeat; every pool is larger than this.
const REMEMBERED: usize = 45;

fn section(name: &str) -> impl Iterator<Item = &'static str> + '_ {
    let mut current = "";
    CHATTER.lines().map(str::trim).filter(move |line| {
        if let Some(header) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = header;
            return false;
        }
        current == name && !line.is_empty() && !line.starts_with('#')
    })
}

fn time_of_day(hour: u32) -> &'static str {
    match hour {
        5..=11 => "morning",
        12..=16 => "afternoon",
        17..=21 => "evening",
        _ => "night",
    }
}

/// Nyxie's short, typed reactions. Placeholders: {name} {label} {m} {task}.
fn nyxie_lines(kind: &str) -> &'static [&'static str] {
    match kind {
        "greet" => &[
            "Nyah, hey {name}! Ready to make today a little easier? :3",
            "Meworning, {name}. What shall we tackle first?",
        ],
        "back" => &[
            "Welcome back, {name}! I kept your spot warm >w<",
            "There you are, {name}. One step at a time, nyah.",
        ],
        "code_start" => &[
            "Coding time, {name}. I'll keep watch for the tricky bits :3",
            "Paws ready. Let's make this build behave, nyah.",
        ],
        "nudge" => &[
            "{label} has had your attention for {m} minutes, {name}. Ready to switch back?",
            "Tiny reminder, {name}: {label} is waiting, nyah.",
        ],
        "done" => &[
            "{task} is done! Victory wiggle for {name} >w<",
            "Purrfect, {name}. {task} is checked off :3",
        ],
        _ => &["I'm here if you need a paw, nyah :3"],
    }
}

pub struct Hype {
    name: String,
    rng: u64,
    started: bool,
    last_say: Option<Instant>,
    next_random: Instant,
    recent: VecDeque<&'static str>,
    milestones_hit: Vec<u64>,
    last_nudge_min: Option<u64>,
    last_track: String,
    late_night_day: u32,
    /// 0 chill, 1 normal, 2 max (set from the pet's web app).
    level: u8,
}

impl Hype {
    pub fn new(name: String, now: Instant) -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E3779B97F4A7C15)
            | 1;
        Self {
            name,
            rng: seed,
            started: false,
            last_say: None,
            next_random: now + Duration::from_secs(4 * 60),
            recent: VecDeque::new(),
            milestones_hit: Vec::new(),
            last_nudge_min: None,
            last_track: String::new(),
            late_night_day: 0,
            level: 1,
        }
    }

    pub fn set_name(&mut self, name: &str) {
        if !name.trim().is_empty() {
            self.name = name.trim().to_string();
        }
    }

    /// Choose a Nyxie line for `kind` and fill in its task and user details.
    pub fn line(&mut self, kind: &str, act: Option<&Activity>, minutes: u64, task: &str) -> String {
        let lines = nyxie_lines(kind);
        let l = lines[self.rand(lines.len())];
        let mut s = crate::nyxie::fill_name(l, &self.name)
            .replace("{m}", &minutes.to_string())
            .replace("{task}", task);
        if let Some(a) = act {
            s = s.replace("{label}", &a.label);
        }
        s
    }

    /// Types a celebration and plays a short meow when a task is ticked off.
    pub fn task_done(&mut self, now: Instant, title: &str) -> Say {
        let text = self.line("done", None, 0, title);
        self.last_say = Some(now);
        Say {
            text,
            mood: "excited",
            ms: 6000,
            sound: Some(Sound::Meow),
        }
    }

    pub fn set_level(&mut self, level: u8, name: &str) {
        self.level = level.min(2);
        if !name.is_empty() {
            self.name = name.to_string();
        }
    }

    /// Minimum gap between non-urgent lines so it never gets annoying.
    fn throttle(&self) -> Duration {
        Duration::from_secs([180, 60, 30][self.level as usize])
    }

    /// Seconds between idle bubbles: (min, spread). The default level is 3-6 minutes.
    fn random_window(&self) -> (u64, usize) {
        [(600, 481), (180, 181), (90, 91)][self.level as usize]
    }

    /// An idle bubble for what the user is doing or for the time of day.
    fn chatter(&mut self, category: Category, hour: u32) -> &'static str {
        let pool: Vec<&'static str> = section(category.as_str())
            .chain(section(time_of_day(hour)))
            .filter(|line| !self.recent.contains(line))
            .collect();
        let line = pool[self.rand(pool.len())];
        self.recent.push_back(line);
        if self.recent.len() > REMEMBERED {
            self.recent.pop_front();
        }
        line
    }

    fn rand(&mut self, n: usize) -> usize {
        // xorshift64
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng % n as u64) as usize
    }

    fn can_talk(&self, now: Instant) -> bool {
        self.last_say
            .is_none_or(|t| now.duration_since(t) >= self.throttle())
    }

    fn emit(&mut self, now: Instant, text: String, mood: &'static str, ms: u32) -> Option<Say> {
        self.last_say = Some(now);
        Some(Say {
            text,
            mood,
            ms,
            sound: Some(crate::sound::for_mood(mood)),
        })
    }

    /// Suggested resting mood for the pet given what the user is doing.
    pub fn mood_for(act: &Activity, minutes: u64) -> &'static str {
        match act.category {
            Category::Code => "focus",
            Category::Chat => "happy",
            Category::Music => "music",
            Category::Game => "excited",
            Category::Away => "sleepy",
            Category::Video | Category::Social if minutes >= 20 => "sus",
            _ => "idle",
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        now: Instant,
        act: &Activity,
        minutes: u64,
        transition: Option<&Transition>,
        music: &Music,
        hour: u32,
        day: u32,
        may_chat: bool,
    ) -> Option<Say> {
        // 1. Greeting on startup (always).
        if !self.started {
            self.started = true;
            self.last_track = music.track.clone();
            let text = self.line("greet", Some(act), minutes, "");
            return self.emit(now, text, "excited", 6000);
        }

        // 2. Category changes.
        if let Some(t) = transition {
            if t.from == Category::Away && t.to != Category::Away {
                let text = self.line("back", Some(act), minutes, "");
                return self.emit(now, text, "happy", 5000);
            }
            if t.to == Category::Code {
                self.milestones_hit.clear();
                if t.from != Category::Code && self.can_talk(now) {
                    let text = self.line("code_start", Some(act), minutes, "");
                    return self.emit(now, text, "excited", 5000);
                }
            }
            if matches!(t.to, Category::Video | Category::Social | Category::Game) {
                self.last_nudge_min = None;
            }
        }

        // 3. Focus milestones while coding.
        if act.category == Category::Code {
            let next_milestone = match self.milestones_hit.last().copied() {
                None => 25,
                Some(25) => 50,
                Some(50) => 90,
                Some(m) => m + 30,
            };
            if minutes >= next_milestone {
                self.milestones_hit.push(next_milestone);
                let (text, mood) = match next_milestone {
                    25 => ("25 min locked in. You're on fire!".to_string(), "excited"),
                    50 => (
                        format!("50 minutes deep. Beast mode, {}.", self.name),
                        "excited",
                    ),
                    90 => (
                        "90 min straight! Legend. Stand up + drink water.".to_string(),
                        "love",
                    ),
                    m => (
                        format!("{}h {:02}m of focus. Unstoppable.", m / 60, m % 60),
                        "love",
                    ),
                };
                return self.emit(now, text, mood, 7000);
            }
        }

        // 4. Gentle nudges when distracted for a while.
        let nudge_after = match act.category {
            Category::Video | Category::Social => Some(20),
            Category::Game => Some(60),
            _ => None,
        };
        if let Some(after) = nudge_after {
            let due = match self.last_nudge_min {
                None => minutes >= after,
                Some(last) => minutes >= last + 15,
            };
            if due && self.can_talk(now) {
                self.last_nudge_min = Some(minutes);
                let text = self.line("nudge", Some(act), minutes, "");
                return self.emit(now, text, "sus", 7000);
            }
        }

        // 5. New song.
        if music.playing && !music.track.is_empty() && music.track != self.last_track {
            self.last_track = music.track.clone();
            if self.level > 0 && self.can_talk(now) {
                let text = format!("Now vibing: {}", music.track);
                return self.emit(now, text, "music", 5000);
            }
        }

        // 6. Late night, once per night.
        if (1..=4).contains(&hour) && act.category != Category::Away && self.late_night_day != day {
            self.late_night_day = day;
            let text = format!("It's {} AM... sleep is a feature too, {}.", hour, self.name);
            return self.emit(now, text, "sleepy", 7000);
        }

        // 7. Idle chatter: typed only, and never over something else.
        if now >= self.next_random {
            if !may_chat || !self.can_talk(now) {
                self.next_random = now + Duration::from_secs(10);
                return None;
            }
            let (base, spread) = self.random_window();
            let wait = base + self.rand(spread) as u64;
            self.next_random = now + Duration::from_secs(wait);
            self.last_say = Some(now);
            let text = self.chatter(act.category, hour).to_string();
            let ms = (2500 + text.len() as u32 * 60).min(8000);
            return Some(Say { text, mood: "idle", ms, sound: None });
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECTIONS: [&str; 13] = [
        "code", "browse", "video", "social", "chat", "music", "game", "away", "other",
        "morning", "afternoon", "evening", "night",
    ];

    #[test]
    fn chatter_lines_are_plentiful_short_and_unique() {
        let mut all = std::collections::HashSet::new();
        for name in SECTIONS {
            let lines: Vec<_> = section(name).collect();
            assert!(lines.len() >= 25, "{name}: {}", lines.len());
            for line in lines {
                assert!(line.chars().count() <= 60 && !line.contains('{'), "{line}");
                assert!(all.insert(line), "repeated: {line}");
            }
        }
        assert!(all.len() >= 350, "{}", all.len());
        // Two sections of at least 25 always leave something unsaid.
        const { assert!(REMEMBERED < 50) };
    }

    #[test]
    fn bubbles_match_the_moment_and_do_not_repeat_soon() {
        let mut hype = Hype::new(String::new(), Instant::now());
        let mut said = Vec::new();
        for _ in 0..300 {
            let line = hype.chatter(Category::Game, 23);
            assert!(section("game").chain(section("night")).any(|l| l == line), "{line}");
            assert!(!said.iter().rev().take(REMEMBERED).any(|&l| l == line), "{line}");
            said.push(line);
        }
    }

    #[test]
    fn idle_bubbles_come_every_three_to_six_minutes_and_wait_when_blocked() {
        let start = Instant::now();
        let mut hype = Hype::new(String::new(), start);
        hype.started = true;
        let act = crate::activity::classify(None, Duration::ZERO);
        let music = Music::default();
        let mut times = Vec::new();
        for second in 0..3600 {
            let now = start + Duration::from_secs(second);
            let blocked = (1000..1600).contains(&second);
            if let Some(say) = hype.tick(now, &act, 0, None, &music, 14, 1, !blocked) {
                assert!(say.sound.is_none() && !blocked);
                times.push(second);
            }
        }
        assert!(times.len() >= 8, "{times:?}");
        for pair in times.windows(2) {
            let gap = pair[1] - pair[0];
            assert!(gap >= 180 && (gap <= 370 || pair[0] < 1600 && pair[1] >= 1600), "{times:?}");
        }
    }
}
