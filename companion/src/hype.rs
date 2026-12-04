//! The hype engine: decides when the pet should say something.

use std::time::{Duration, Instant};

use crate::activity::{Activity, Category, Transition};
use crate::sound::Sound;
use crate::spotify::Music;

pub struct Say {
    pub text: String,
    pub mood: &'static str,
    pub ms: u32,
    pub sound: Sound,
}

/// Line packs per personality. Placeholders: {name} {label} {m} {task}.
fn persona_lines(p: &str, kind: &str) -> &'static [&'static str] {
    match (p, kind) {
        ("bro", "greet") => &["Yo {name}! Let's get this bread.", "What's good {name}, we cooking today?"],
        ("bro", "back") => &["Welcome back king. Let's go!", "Bro's back! Lock in."],
        ("bro", "code_start") => &["Code time. Let's get it bro.", "Editor open. Absolute unit."],
        ("bro", "code_hype") => &["{m} min deep, you're HIM.", "Bro is cooking fr.", "No cap, this is the grind."],
        ("bro", "generic") => &["You got this bro.", "Stay locked, king.", "W mindset only."],
        ("bro", "nudge") => &["Bro... {label} for {m} min. Back to it?", "Ayo {name}, {m} min of {label}. Lock in."],
        ("bro", "done") => &["W! \"{task}\" done.", "Another one! {task} - gone."],
        ("coach", "greet") => &["Morning, {name}. Plan, execute, review.", "Let's set the pace, {name}."],
        ("coach", "back") => &["Back on the field. Next play.", "Rested? Good. Go."],
        ("coach", "code_start") => &["Head down. Execute.", "Deep work block starts now."],
        ("coach", "code_hype") => &["{m} min. Hold the pace.", "Consistency beats intensity. Keep going."],
        ("coach", "generic") => &["Discipline is a decision. Decide.", "One rep at a time."],
        ("coach", "nudge") => &["{label}, {m} min. That's not the plan, {name}.", "Clock's running. Back to work."],
        ("coach", "done") => &["Done: {task}. Next rep.", "Checked off. Momentum is yours."],
        ("butler", "greet") => &["Good day, {name}. Shall we begin?", "At your service, {name}."],
        ("butler", "back") => &["Welcome back, sir. Your work awaits.", "Ah, you've returned. Splendid."],
        ("butler", "code_start") => &["The editor is open, sir. Most productive.", "Shall I hold your calls? Coding time."],
        ("butler", "code_hype") => &["{m} minutes of focus. Exemplary, sir.", "Your diligence is noted, sir."],
        ("butler", "generic") => &["Might I suggest a glass of water, sir?", "Carry on, sir. Splendidly done."],
        ("butler", "nudge") => &["Pardon me, sir. {label} for {m} minutes...", "Perhaps the work, sir? {label} can wait."],
        ("butler", "done") => &["\"{task}\" is complete, sir. Bravo.", "Another task dispatched, sir."],
        ("chill", "greet") => &["hey {name}. easy pace today.", "morning {name}. one thing at a time."],
        ("chill", "back") => &["welcome back. no rush.", "oh hey, you're back."],
        ("chill", "code_start") => &["coding. nice and steady.", "ok, flow time."],
        ("chill", "code_hype") => &["{m} min in. you're doing great.", "nice flow. breathe."],
        ("chill", "generic") => &["drink some water.", "you're doing fine. really."],
        ("chill", "nudge") => &["{label} for {m} min. maybe wrap up?", "gentle reminder: the task is waiting."],
        ("chill", "done") => &["done. nice.", "{task}, checked. good job."],
        ("kawaii", "greet") => &["Ohayo {name}-kun! Ganbatte!", "Yay {name} is here! Let's do our best!"],
        ("kawaii", "back") => &["Okaeri {name}! I missed you!", "You're back! Yay!"],
        ("kawaii", "code_start") => &["Coding time! Sugoi!", "Let's write cute code together!"],
        ("kawaii", "code_hype") => &["{m} min! You're so cool, {name}!", "Kakkoii! Keep going!"],
        ("kawaii", "generic") => &["Ganbatte, {name}!", "You can do it! Fighting!"],
        ("kawaii", "nudge") => &["Ehh? {label} for {m} min... back to work?", "Mou~ {name}, focus please!"],
        ("kawaii", "done") => &["Yatta! {task} done!", "Sugoi! Another one cleared!"],
        // Prime: a noble robot leader and mentor. Calm conviction, never silly.
        ("prime", "greet") => &[
            "Good morning, {name}. A new day. A new mission. Let us begin.",
            "{name}. I am ready when you are. Today, we build something that matters.",
            "The day is yours to shape, {name}. Choose your first objective.",
        ],
        ("prime", "back") => &[
            "Welcome back, {name}. The mission continues.",
            "You have returned. Good. There is still much to do, and I believe in you.",
        ],
        ("prime", "code_start") => &[
            "The forge is lit, {name}. Let us create.",
            "Focus your mind. Great things are built one line at a time.",
            "Engage. This is where your future is written.",
        ],
        ("prime", "code_hype") => &[
            "{m} minutes of unbroken focus. That is the discipline of a leader.",
            "Steady, {name}. Every line you write makes you stronger.",
            "{m} minutes. Few would hold this course. You do.",
            "Do not slow down now, {name}. You are closer than you think.",
            "{m} minutes in the fire. This is how steel is made.",
            "Locked in for {m} minutes. The mission is in good hands. Yours.",
        ],
        ("prime", "generic") => &[
            "No mission is too great when we face it together.",
            "Fear is not the enemy, {name}. Standing still is.",
            "Your potential is greater than any obstacle in your path.",
            "Stand tall, {name}. The future belongs to those who keep going.",
            "Rest when the mission is done. Not before.",
            "I have seen what you can do. Now show yourself.",
            "Discipline today. Freedom tomorrow. Hold the line, {name}.",
            "The future you want is watching. Do not keep it waiting.",
            "Comfort has never built anything worth remembering. Push.",
            "Every hour you give this, {name}, is a brick in the fortress of your future.",
            "They will doubt you. Let your work answer them.",
            "You were built for harder battles than this one.",
        ],
        ("prime", "nudge") => &[
            "{name}. {m} minutes on {label}. Your mission is waiting.",
            "A warrior chooses the battle that matters. {label} can wait.",
            "{m} minutes adrift, {name}. Return to your post.",
        ],
        ("prime", "done") => &[
            "\"{task}\" is complete. Well fought, {name}.",
            "Objective secured: {task}. I am proud of you.",
            "{task}, done. One step closer to who you are meant to be.",
        ],
        // Modi style: grand Hindi orator, motivation only (no politics).
        ("modi", "greet") => &["नमस्ते दोस्त! आज का दिन नए संकल्प का दिन है!", "सुप्रभात! चलिए आज कुछ बड़ा करते हैं!", "मित्रों, नमस्कार! आज इतिहास लिखेंगे।"],
        ("modi", "back") => &["स्वागत है! काम आपका इंतज़ार कर रहा है।", "आप लौट आए! अब रुकना नहीं है।", "वापसी शानदार है, दोस्त!"],
        ("modi", "code_start") => &["Code का समय! आत्मनिर्भर developer बनिए!", "Editor खुल गया। अब इतिहास लिखा जाएगा!"],
        ("modi", "code_hype") => &[
            "{m} मिनट का focus! ये है असली ताकत!",
            "शाबाश! {m} मिनट से लगातार मेहनत!",
            "रुकिए मत, मंज़िल करीब है!",
        ],
        ("modi", "generic") => &[
            "मेहनत का कोई विकल्प नहीं!",
            "पानी पीजिए। स्वस्थ शरीर में स्वस्थ code!",
            "दोस्त, आप कर सकते हैं!",
            "संकल्प से सिद्धि तक!",
            "एक task, एक जीत। बस इतना ही।",
        ],
        ("modi", "nudge") => &["{m} मिनट से {label}? काम आपका इंतज़ार कर रहा है!", "दोस्त, {label} बाद में, पहले काम!"],
        ("modi", "done") => &["{task} पूरा हुआ! तालियाँ!", "शाबाश! {task} हो गया। एक कदम और आगे!"],
        // All Might: booming, fearless hero. Big laugh, always smiling, "young man".
        ("allmight", "greet") => &[
            "I am here! Good morning, young man!",
            "Fear not, young man! Why? Because I am here!",
            "Ha ha ha! Good morning, young man! Fear not, today is going to be a great day!",
            "Rise and shine, young man! A hero's day starts now!",
            "Fear not, young man! Whatever today throws at us, we smash through it together!",
        ],
        ("allmight", "back") => &[
            "Ha ha ha! You're back! Now the real work begins, young man!",
            "Welcome back, young man! Recharged and ready? Splendid!",
        ],
        ("allmight", "code_start") => &[
            "Detroit Smash! Time to code, young man!",
            "The editor is open! Time to go beyond, young man!",
            "Ha ha! Code time! Show this bug what a hero looks like!",
            "Fear not, young man! No problem can stand against a focused hero!",
        ],
        ("allmight", "code_hype") => &[
            "{m} minutes of focus! Now THAT is the power of a hero!",
            "Ha ha ha! {m} minutes and still going strong! Splendid, young man!",
            "Keep it up, young man! Every line you write makes you mightier!",
            "{m} minutes! Your limits are already behind you!",
            "Do not stop now, young man! Further! Go beyond!",
            "{m} minutes of hard work. I knew you had it in you!",
        ],
        ("allmight", "generic") => &[
            "Go beyond! Plus Ultra!",
            "Young man, you can become a hero!",
            "It's fine now. Why? Because I am here!",
            "Fear not, young man! You've got this!",
            "Ha ha ha! Keep smiling, young man. Heroes always smile!",
            "Stand tall, young man! A hero never gives up!",
            "Your limits? Just a line to cross. Go beyond!",
            "One more push, young man! That is how heroes are made!",
            "Ha ha! Struggling means you are growing. Splendid!",
            "Chin up, chest out, young man! Let's go!",
            "A smile and a little courage can beat any problem, young man!",
            "Drink some water, young man! Even heroes need to refuel!",
            "I believe in you, young man! Now believe in yourself!",
        ],
        ("allmight", "nudge") => &[
            "Young man! {m} minutes on {label}? A hero's work is waiting!",
            "Ha ha! {label} can wait, young man. Back to the mission!",
            "{m} minutes adrift, young man! Fear not, it is never too late to get back up!",
        ],
        ("allmight", "done") => &[
            "Ha ha ha! \"{task}\" is done! Splendid work, young man!",
            "Smashed it! {task}, complete! That's my hero!",
            "{task}, done! You went beyond, young man!",
        ],
        (_, "greet") => &["Let's go, {name}! I've got your back.", "Hey {name}! Big day. Let's cook."],
        (_, "back") => &["Welcome back, {name}! Let's go!", "There you are! Let's get it."],
        (_, "code_start") => CODE_START,
        (_, "code_hype") => CODE_HYPE,
        (_, "nudge") => &["{label} for {m} min... back to the grind, {name}?"],
        (_, "done") => &["LET'S GO! \"{task}\" done!", "Crushed it: {task}!", "One down! {task}"],
        _ => GENERIC_HYPE,
    }
}


const CODE_START: &[&str] = &[
    "Back to code. LET'S GO!",
    "Locked in. Let's cook, {name}.",
    "Build mode: ON.",
    "Editor open. Greatness loading...",
    "Let's ship something today!",
];

const CODE_HYPE: &[&str] = &[
    "You're cooking, {name}!",
    "{m} min deep. Keep that streak!",
    "Bugs fear you.",
    "Clean code, clear mind. Keep going!",
    "This is the grind that pays off.",
];

const GENERIC_HYPE: &[&str] = &[
    "Let's go, {name}!",
    "You got this, {name}.",
    "Small steps. Big wins.",
    "Focus. Ship. Repeat.",
    "One more push!",
    "Proud of you, fr.",
    "Hydrate. Then dominate.",
];

pub struct Hype {
    name: String,
    rng: u64,
    started: bool,
    last_say: Option<Instant>,
    next_random: Instant,
    milestones_hit: Vec<u64>,
    last_nudge_min: Option<u64>,
    last_track: String,
    late_night_day: u32,
    /// 0 chill, 1 normal, 2 max (set from the pet's web app).
    level: u8,
    persona: String,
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
            next_random: now + Duration::from_secs(12 * 60),
            milestones_hit: Vec::new(),
            last_nudge_min: None,
            last_track: String::new(),
            late_night_day: 0,
            level: 1,
            persona: "hype".into(),
        }
    }

    pub fn persona(&self) -> &str {
        &self.persona
    }

    pub fn set_persona(&mut self, persona: &str, name: &str) {
        self.persona = persona.to_string();
        let addr = crate::prime::address(persona, name);
        if !addr.is_empty() {
            self.name = addr;
        }
    }

    /// A line of `kind` from the current personality, with placeholders filled.
    pub fn line(&mut self, kind: &str, act: Option<&Activity>, minutes: u64, task: &str) -> String {
        let lines = persona_lines(&self.persona.clone(), kind);
        let l = lines[self.rand(lines.len())];
        let mut s = crate::prime::fill_name(l, &self.name).replace("{m}", &minutes.to_string()).replace("{task}", task);
        if let Some(a) = act {
            s = s.replace("{label}", &a.label);
        }
        s
    }

    /// Celebration when a task is ticked off (always speaks).
    pub fn task_done(&mut self, now: Instant, title: &str) -> Say {
        let text = self.line("done", None, 0, title);
        self.last_say = Some(now);
        Say { text, mood: "excited", ms: 6000, sound: Sound::Chime }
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

    /// Minutes between random hype lines: (min, spread).
    fn random_window(&self) -> (u64, usize) {
        [(25, 16), (12, 9), (6, 5)][self.level as usize]
    }

    fn rand(&mut self, n: usize) -> usize {
        // xorshift64
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng % n as u64) as usize
    }

    fn can_talk(&self, now: Instant) -> bool {
        self.last_say.is_none_or(|t| now.duration_since(t) >= self.throttle())
    }

    fn emit(&mut self, now: Instant, text: String, mood: &'static str, ms: u32) -> Option<Say> {
        self.last_say = Some(now);
        Some(Say { text, mood, ms, sound: Sound::Blip })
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
                    50 => (format!("50 minutes deep. Beast mode, {}.", self.name), "excited"),
                    90 => ("90 min straight! Legend. Stand up + drink water.".to_string(), "love"),
                    m => (format!("{}h {:02}m of focus. Unstoppable.", m / 60, m % 60), "love"),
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

        // 7. Random hype every 12-20 minutes.
        if now >= self.next_random && act.category != Category::Away {
            let (base, spread) = self.random_window();
            let mins = base + self.rand(spread) as u64;
            self.next_random = now + Duration::from_secs(mins * 60);
            if self.can_talk(now) {
                let text = if act.category == Category::Code {
                    self.line("code_hype", Some(act), minutes, "")
                } else {
                    self.line("generic", Some(act), minutes, "")
                };
                return self.emit(now, text, "excited", 6000);
            }
        }

        None
    }
}
