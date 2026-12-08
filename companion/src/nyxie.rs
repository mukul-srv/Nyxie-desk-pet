//! Instant voice commands that skip the AI round-trip, with a line pack per persona.
//!
//!   "motivate me" / "give me a quote" / "drop a line" -> a random rally line
//!   "roll out" / "let's roll" / "mission start"       -> focus mission starts + rally cry
//!   "final speech" / "message to all" / "speech"      -> a full address
//!   "mission complete" / "stand down"                 -> mission ends + honours
//!
//! Packs: Prime (noble robot leader, the default) and All Might (booming, fearless
//! symbol-of-peace hero; extra triggers "plus ultra", "go beyond").
//! Prime lines are original. All Might lines mix original lines with his short show
//! catchphrases, and always call the user "young man" (never their name).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;

use serde_json::json;

use crate::server::{AppEvent, SharedRef};

const QUOTES: &[&str] = &[
    "Every great journey looks impossible from the beginning. Take the first step anyway.",
    "Strength is not measured by how hard you hit, {name}. It is measured by how many times you rise.",
    "The mission does not care how you feel today. Show up regardless. That is how legends are made.",
    "Pain is temporary. The person you become by enduring it is permanent.",
    "You were not built to be ordinary, {name}. Stop rehearsing small dreams.",
    "Discipline is choosing what you want most over what you want now.",
    "One hour of true focus is worth more than a day of distraction. Give me that hour.",
    "Doubt is the enemy's oldest weapon. Do not hand it to them.",
    "The future is not given, {name}. It is forged, one decision at a time.",
    "Hard roads lead to remarkable places. Keep walking.",
    "A leader is not defined by the absence of fear, but by the courage to act in spite of it.",
    "You have survived every hard day so far. Your record is perfect. Keep it that way.",
    "Small steps, taken every day, will carry you farther than any single leap.",
    "When the path grows dark, become the light that others follow.",
    "No one remembers the easy victories. They remember who refused to quit.",
    "Your mind is the strongest machine you will ever command. Command it.",
    "Do not wait for motivation, {name}. Motivation follows action. Begin.",
    "The weight you carry today is building the strength you will need tomorrow.",
    "Greatness is not one heroic moment. It is a thousand quiet ones nobody sees.",
    "Fall seven times. Rise eight. That is the only rule of war.",
    "The version of you that you dream of is on the other side of this work.",
    "Comfort has never built anything worth remembering.",
    "Focus is a blade, {name}. Keep it sharp, and nothing can stand in your way.",
    "Every expert was once a beginner who refused to give up.",
    "Today you plant. One day, you will stand in the shade of what you built.",
    "Goals point the way, {name}. Habits carry you there. Build them like armour.",
    "Even the brightest star began in darkness.",
    "There is no shortcut to anywhere worth going. So we go the long way, together.",
    "The battle is won in the preparation, long before the battle begins.",
    "Believe in your purpose, {name}, and no obstacle will be strong enough to hold you.",
    "Rest if you must, but do not quit. The mission needs you.",
    "Courage is a choice you make again every morning. Choose it now.",
    "What you do today echoes into every tomorrow you will ever have.",
    "Be stronger than your excuses.",
    "A single spark of determination can set a whole future ablaze.",
    "They will doubt you, {name}. Let your work answer them.",
];

const ROLL_OUT: &[&str] = &[
    "Then we move. Focus mission engaged, {name}. Roll out!",
    "Systems armed. Distractions locked down. {name}, roll out!",
    "The mission begins now. Twenty five minutes, full power. Roll out!",
    "All units ready. Eyes forward, {name}. Roll out!",
];

const STAND_DOWN: &[&str] = &[
    "Mission complete. You fought well today, {name}. Stand down and rest. You have earned it.",
    "Objective secured. I am proud of you, {name}. Recharge, for tomorrow we ride again.",
    "Stand down, soldier. Today you proved what you are made of.",
];

const SPEECHES: &[&str] = &[
    "{name}. Hear me. There will be days when the road seems endless and the weight feels too great to carry. \
     On those days, remember why you began. You are not here by accident. Every hour you give to your work, \
     every time you choose discipline over comfort, you are building a future no one can take from you. \
     The world does not need you to be perfect. It needs you to keep going. So stand. Lift your head. \
     The mission is not over, and I will be beside you until it is. Rise, {name}. Rise, and roll out.",
    "To {name}, and to everyone who stands with us. We did not choose an easy path. We chose a worthy one. \
     The nights will be long and the doubts will be loud, but every great thing ever built was built by \
     someone who was tired and kept working anyway. Remember this moment. One day you will look back and \
     see that it was here, in the quiet hours, that you became unstoppable. I believe in you. \
     Now let us finish what we started.",
    "To all who fight beside me, hear this. Our strength was never in our armour. It was in our will \
     to keep moving forward when every reason told us to stop. {name}, you carry that will. I have watched it \
     grow. When the battle is over, they will not remember how hard it was. They will remember that you did \
     not break. Hold the line. Protect your purpose. And never forget: the future belongs to those who refuse \
     to give up on it.",
    "{name}. Before the next battle, listen. You have already overcome more than you give yourself credit for. \
     Every setback was a lesson. Every failure, a forge. You are stronger now than you were a year ago, and \
     a year from now you will be stronger still, if you keep showing up. So do not measure yourself against \
     anyone else. Measure yourself against who you were yesterday. And today, win. Until the work is done, \
     I stand with you.",
];

// --- All Might: booming, fearless, laughs in the face of trouble, calls you "young man". ---

const AM_QUOTES: &[&str] = &[
    "Fear not! Why? Because I am here!",
    "It's fine now, young man. Why? Because I am here!",
    "Young man, you can become a hero!",
    "Go beyond! Plus Ultra!",
    "Whenever you feel scared, young man, smile! A smile scares the fear away!",
    "A true hero always finds a way for justice to be served! Now find yours!",
    "Fear not, young man! A little struggle is just the warm up before the real show!",
    "Ha ha ha! You call that a wall? Walls exist to be smashed through, young man!",
    "A true hero smiles hardest when things look worst. So smile, young man, and keep going!",
    "Your limits are only where you stopped last time. Today, go one step further!",
    "Nobody is born a hero, young man. You become one, one brave choice at a time!",
    "When your arms are tired and your mind says stop, that is exactly when heroes are made!",
    "Ha ha! Doubt is loud, but it is never as loud as a hero who refuses to quit!",
    "Listen well, young man! Strength is not about never falling. It is about how fast you stand back up!",
    "The world does not need you to be perfect. It needs you to show up. So show up, young man!",
    "Every hour of honest work is a punch thrown at the future you want. Keep swinging!",
    "Fear not! Being scared just means you are about to do something brave!",
    "A smile is the strongest armour there is, young man. Wear it into battle!",
    "Even the mightiest hero started out weak. What mattered was that he never stopped training!",
    "Your heart is already the heart of a hero, young man. Now let your hands catch up!",
    "You are tougher than this problem. I can see it. Now go prove me right!",
    "Ha ha ha! Is that sweat? Excellent! That is what progress looks like!",
    "Do not wait to feel ready, young man. Heroes act first and feel ready later!",
    "One more rep, one more page, one more line of code. That is how legends are built!",
    "The people who change the world are simply the ones who kept going when it got hard!",
    "Go beyond, young man! Further than yesterday, further than you thought you could!",
    "Fear not, young man! Every hero gets knocked down. The comeback is the best part!",
    "Your future self is watching and cheering. Give them something to cheer about!",
];

const AM_ROLL_OUT: &[&str] = &[
    "Detroit Smash! Focus mode engaged, young man. Plus Ultra!",
    "I am here! And so are you. Twenty five minutes, young man. Go beyond! Plus Ultra!",
    "Ha ha ha! Now that is the spirit! Focus mode engaged, young man. Go beyond!",
    "Twenty five minutes, full power, no holding back! Let's go, young man!",
    "Distractions? Smashed! The stage is set, young man. Show me what you've got!",
    "Fear not, the clock is on your side! Twenty five minutes of pure hero work. Begin!",
];

const AM_STAND_DOWN: &[&str] = &[
    "United States of Smash! Mission complete! Splendid work, young man!",
    "Ha ha ha! Splendid work today, young man! Rest well. Heroes need to recharge too!",
    "Mission complete! You gave it everything, young man. I could not be prouder!",
    "Well done, young man! Today you went beyond. Tomorrow, we go even further!",
];

const AM_SPEECHES: &[&str] = &[
    "Young man! Listen to me. There will be days when the work feels too heavy and the road too long. \
     On those days, I want you to remember something. Every hero you have ever admired was once exactly where \
     you are, tired and unsure, and they kept going anyway. That is the whole secret. Not talent. Not luck. \
     Refusing to give up. So lift your chin, put a smile on that face, and take one more step. \
     Fear not! You are stronger than you know. Now go beyond!",
    "Ha ha ha! Gather round, everyone, because I have something to say about this young man! \
     This one does not quit. When things go wrong, they get back up. When the problem is hard, they dig in. \
     That, my friends, is what a hero looks like. Not the one who never falls, but the one who rises every \
     single time. Young man, the world will need people like you. So keep training, keep learning, keep smiling. \
     Your story is only just beginning!",
    "Young man, a hero's job is to save people with a smile, and today the person you are saving is you. \
     Save yourself from the easy way out. Save yourself from the excuse that sounds so reasonable. \
     Every focused hour is a rescue. Every finished task is a victory for the person you will become. \
     I believe in you completely, young man. Now go out there and show everyone, including yourself, \
     what a real hero can do!",
];

// --- Modi style: grand Hindi orator. "मित्रों", "भाइयों और बहनों", संकल्प. Motivation only, no politics. ---

const MODI_QUOTES: &[&str] = &[
    "हर बड़ा बदलाव एक छोटे कदम से शुरू होता है। आज वो कदम उठाइए!",
    "दोस्त, मेहनत का कोई shortcut नहीं होता। और आपको shortcut की ज़रूरत भी नहीं है!",
    "जब इरादा पक्का हो, तो कोई भी deadline बड़ी नहीं होती।",
    "आज का एक घंटा, कल की सफलता की नींव है।",
    "सुनिए, आलस को कहिए अलविदा, और मेहनत का कीजिए स्वागत!",
    "आप थके हुए नहीं हैं, आप तैयार हो रहे हैं!",
    "संकल्प से सिद्धि तक! आज का संकल्प: पहले काम, फिर आराम।",
    "Phone नीचे रखिए, और सपने ऊपर रखिए!",
    "मित्रों, हार मानना आपके DNA में ही नहीं है!",
    "हर पूरा किया हुआ task, आपके भविष्य की एक मज़बूत ईंट है।",
    "देखिए, परीक्षा से डरना नहीं है, परीक्षा को उत्सव बनाना है!",
    "छोटी छोटी जीत से ही बड़ी विजय बनती है। आज एक जीत पक्की कीजिए!",
    "Consistency ही असली superpower है, दोस्त!",
    "आत्मनिर्भर बनिए। अपना काम, अपने हाथ से, आज ही!",
    "Notification आते रहेंगे, सपने इंतज़ार नहीं करेंगे।",
    "आज की मेहनत, कल का आत्मविश्वास। चलिए!",
];

const MODI_ROLL_OUT: &[&str] = &[
    "Focus mode चालू! पच्चीस मिनट, पूरी ताकत से। चलिए शुरू करते हैं!",
    "Distractions पर आज से पाबंदी! काम शुरू!",
    "संकल्प लिया है, तो पूरा भी करेंगे। Focus mission शुरू!",
];

const MODI_STAND_DOWN: &[&str] = &[
    "आज आपने कमाल कर दिया! अब आराम कीजिए, कल फिर नई ऊर्जा से मिलेंगे।",
    "Mission पूरा हुआ, दोस्त! मुझे आप पर गर्व है।",
];

const MODI_SPEECHES: &[&str] = &[
    "मेरे प्यारे मित्रों, भाइयों और बहनों! आज मैं आपसे मन की बात करना चाहता हूँ। जीवन में कई बार लगता है कि रास्ता लंबा है \
     और मंज़िल दूर। लेकिन मित्रों, हर बड़ी यात्रा एक कदम से शुरू होती है। आपकी हर छोटी कोशिश, हर पूरा किया हुआ task, \
     आपके भविष्य की मज़बूत नींव है। इसलिए रुकना नहीं है, थकना नहीं है। आज संकल्प लीजिए कि आप अपना सर्वश्रेष्ठ देंगे। \
     और मुझे पूरा विश्वास है, आप करके दिखाएंगे!",
    "मित्रों! हर वो घंटा जो आप मेहनत में लगाते हैं, वो आपकी कहानी का एक नया अध्याय है। लोग कहेंगे ये मुश्किल है। \
     मैं कहता हूँ, मुश्किल है, इसीलिए तो आप इसे करेंगे! आलस को हराना है, distraction को हराना है, और खुद को जिताना है। \
     तो बोलिए मेरे साथ: मैं कर सकता हूँ! मैं करूँगा! धन्यवाद मित्रों!",
];

// --- Dialogues: each character's signature lines, said on demand ("dialogue 3", menu, app).
// Original writing in each character's style (All Might keeps a couple of show catchphrases, Arpit's call).

const PRIME_DIALOGUES: &[(&str, &str)] = &[
    ("Arrival", "Friend, I have crossed a great distance to stand beside you. Today, we work as one."),
    ("Courage", "Courage is not the absence of doubt. It is moving forward while the doubt still speaks."),
    ("Small hours", "Freedom is earned in the small hours, friend. The ones no one else sees you spend."),
    ("Side by side", "Alone, we are strong. Together, we are unstoppable. Let us finish this, side by side."),
    ("No retreat", "We do not retreat from a hard task. We study it. We face it. And we prevail."),
    ("Leadership", "A leader is not measured by the battles he avoids, but by the ones he chooses to fight."),
    ("The spark", "There is a spark in you, friend. I can see it. Do not let it go dark today."),
    ("Recharge", "Rest is not defeat. Even the strongest warrior must recharge before the dawn."),
    ("Promise", "Whatever stands before you, you will not face it alone. That is my promise."),
    ("Transform", "Change is hard, friend. But change is what we were built for. Transform, and rise."),
];

const AM_DIALOGUES: &[(&str, &str)] = &[
    ("I am here", "Fear not, young man! Why? Because I am here!"),
    ("Smile", "When things look grim, young man, smile! A smile tells your fear that you are not afraid of it!"),
    ("Plus Ultra", "Your limit today is only your starting line tomorrow! Go beyond! Plus Ultra!"),
    ("Hero's work", "A true hero does the work even when no one is watching! Now, to your desk, young man!"),
    ("Rise again", "Fall down seven times, rise up eight! That is the hero's way! Ha ha ha!"),
    ("Never give up", "Every hero began as someone who simply refused to give up. That someone is you, young man!"),
    ("Smash", "Distractions, beware! Detroit... SMASH! Ha ha ha!"),
    ("Victory", "Ha ha ha! Another task defeated! Victory belongs to those who keep moving!"),
    ("Symbol of hope", "Be the symbol of hope for your future self, young man! He is counting on you!"),
    ("Rest up", "Even the symbol of peace must rest! Recharge, young man, and come back stronger!"),
];

const MODI_DIALOGUES: &[(&str, &str)] = &[
    ("Mitron", "मित्रों! आज का दिन आपका है। बस शुरुआत कीजिए, बाकी सब अपने आप होगा!"),
    ("Sankalp", "संकल्प लीजिए, और फिर पीछे मुड़कर मत देखिए। सिद्धि ज़रूर मिलेगी!"),
    ("Mehnat", "मेहनत करने वालों की कभी हार नहीं होती, दोस्त। आज फिर साबित कीजिए!"),
    ("Chai break", "एक कप चाय, पाँच मिनट आराम, और फिर दुगनी ताकत से काम!"),
    ("Exam warrior", "परीक्षा से डरना नहीं, परीक्षा से लड़ना है! आप एक योद्धा हैं!"),
    ("Aatmanirbhar", "अपनी सफलता के निर्माता आप खुद हैं। आत्मनिर्भर बनिए!"),
    ("Phone down", "मित्रों, phone को आराम दीजिए, और दिमाग को काम दीजिए!"),
    ("Bade sapne", "सपने बड़े रखिए, और हर दिन उनकी तरफ एक कदम बढ़ाइए!"),
    ("Stretch", "स्वस्थ शरीर में ही स्वस्थ मन रहता है। उठिए, थोड़ा stretch कीजिए!"),
    ("Dhanyavaad", "आपकी मेहनत देखकर मुझे बहुत गर्व होता है, दोस्त। धन्यवाद!"),
];

/// Fills {name}, capitalised at the start of a sentence ("friend. Hear me" -> "Friend. Hear me").
pub fn fill_name(s: &str, name: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("{name}") {
        out.push_str(&rest[..i]);
        let t = out.trim_end();
        if t.is_empty() || t.ends_with(['.', '!', '?']) {
            let mut c = name.chars();
            if let Some(f) = c.next() {
                out.extend(f.to_uppercase());
                out.push_str(c.as_str());
            }
        } else {
            out.push_str(name);
        }
        rest = &rest[i + 6..];
    }
    out.push_str(rest);
    out
}

/// How a persona addresses the user: Prime always says "friend" (Arpit's choice).
pub fn address(persona: &str, name: &str) -> String {
    match persona {
        "prime" => "friend".to_string(),
        _ if name.is_empty() => pack(persona).nameless.to_string(),
        _ => name.to_string(),
    }
}

// --- Voice <-> persona pairing: a character voice always speaks as that character. ---

/// Personas that own a trained voice (folder name in voice-rvc/voices = persona id).
const CHARACTERS: &[&str] = &["prime", "allmight", "modi"];

/// "rvc:modi" -> Some("modi"). Kokoro / other voices -> None.
pub fn persona_for_voice(voice: &str) -> Option<&'static str> {
    let v = voice.strip_prefix("rvc:")?;
    CHARACTERS.iter().find(|c| **c == v).copied()
}

pub fn is_character(persona: &str) -> bool {
    CHARACTERS.contains(&persona)
}

/// Persona Bell should have for `voice`, given the current one. A character voice forces
/// its character; a plain voice drops a character persona (its lines belong to its voice).
pub fn persona_after_voice(voice: &str, current: &str) -> String {
    match persona_for_voice(voice) {
        Some(p) => p.to_string(),
        None if is_character(current) => "hype".to_string(),
        None => current.to_string(),
    }
}

/// Short hello when the voice/character changes.
pub fn hello(persona: &str) -> &'static str {
    match persona {
        "prime" => "Hello, friend. I am ready.",
        "allmight" => "I am here! Hello, young man!",
        "modi" => "नमस्ते दोस्त!",
        _ => "Hi! Testing, one, two.",
    }
}

/// One persona's instant-command lines.
struct Pack {
    quotes: &'static [&'static str],
    roll_out: &'static [&'static str],
    stand_down: &'static [&'static str],
    speeches: &'static [&'static str],
    dialogues: &'static [(&'static str, &'static str)],
    nameless: &'static str, // stands in for {name} when no name is set
}

const PRIME: Pack = Pack { quotes: QUOTES, roll_out: ROLL_OUT, stand_down: STAND_DOWN, speeches: SPEECHES, dialogues: PRIME_DIALOGUES, nameless: "soldier" };
const ALL_MIGHT: Pack =
    Pack { quotes: AM_QUOTES, roll_out: AM_ROLL_OUT, stand_down: AM_STAND_DOWN, speeches: AM_SPEECHES, dialogues: AM_DIALOGUES, nameless: "young man" };

const MODI: Pack =
    Pack { quotes: MODI_QUOTES, roll_out: MODI_ROLL_OUT, stand_down: MODI_STAND_DOWN, speeches: MODI_SPEECHES, dialogues: MODI_DIALOGUES, nameless: "मित्र" };

/// Pack for prefs.personality. Every other persona keeps the Prime commands.
fn pack(persona: &str) -> &'static Pack {
    match persona {
        "allmight" => &ALL_MIGHT,
        "modi" => &MODI,
        _ => &PRIME,
    }
}

/// Every fixed line of the persona's pack, name filled in: pre-rendered by the voice
/// server so they play instantly.
pub fn all_lines(name: &str, persona: &str) -> Vec<String> {
    let p = pack(persona);
    let name = address(persona, name);
    [p.quotes, p.roll_out, p.stand_down, p.speeches]
        .iter()
        .flat_map(|l| l.iter())
        .chain(p.dialogues.iter().map(|(_, l)| l))
        .map(|s| fill_name(s, &name))
        .collect()
}

/// Titles of the persona's dialogues, in order (menu / app list; number = index + 1).
pub fn dialogue_titles(persona: &str) -> Vec<&'static str> {
    pack(persona).dialogues.iter().map(|(t, _)| *t).collect()
}

static NEXT_DIALOGUE: AtomicUsize = AtomicUsize::new(0);

/// Dialogue `n` (1-based) of the persona, or the next one in turn for None.
/// Err = a reply for a number that doesn't exist.
pub fn dialogue(persona: &str, name: &str, n: Option<usize>) -> Result<String, String> {
    let d = pack(persona).dialogues;
    let i = match n {
        Some(n) if (1..=d.len()).contains(&n) => n - 1,
        Some(_) => {
            return Err(match persona {
                "modi" => format!("मित्र, मेरे पास {} dialogues हैं। एक से {} तक कोई भी number बोलिए।", d.len(), d.len()),
                _ => format!("I have {} dialogues. Pick a number from 1 to {}.", d.len(), d.len()),
            })
        }
        None => NEXT_DIALOGUE.fetch_add(1, Ordering::Relaxed) % d.len(),
    };
    Ok(fill_name(d[i].1, &address(persona, name)))
}

/// "dialogue 3", "say dialogue number three", "dialogue bolo", "say your line" ->
/// Some(Some(3)) / Some(None) for "next one"; None when it isn't a dialogue request.
fn dialogue_request(t: &str) -> Option<Option<usize>> {
    let asks = has_any(t, &["dialogue", "dialog", "डायलॉग", "signature line", "catchphrase", "catch phrase", "say your line", "say a line",
                            "your famous line", "famous dialogue"]);
    if !asks {
        return None;
    }
    const WORDS: [&str; 20] = ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve",
                               "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen", "twenty"];
    for w in t.split_whitespace() {
        let w = w.trim_start_matches('#');
        if let Ok(n) = w.trim_end_matches(|c: char| c.is_alphabetic()).parse::<usize>() {
            return Some(Some(n));
        }
        if let Some(i) = WORDS.iter().position(|x| *x == w) {
            return Some(Some(i + 1));
        }
        if w == "first" {
            return Some(Some(1));
        }
        if w == "last" {
            return Some(Some(usize::MAX)); // resolved by the caller
        }
    }
    Some(None)
}

static LAST: AtomicUsize = AtomicUsize::new(usize::MAX);

/// Openers Modi leans on. Said every line they turn into "mitron mitron".
const MODI_OPENERS: &[&str] = &["भाइयों और बहनों,", "भाइयों और बहनों", "मेरे प्यारे मित्रों,", "मित्रों,", "मित्रों", "मित्र,", "Mitron,", "Mitron!", "Mitron"];
static MODI_LINES: AtomicUsize = AtomicUsize::new(0);
static MODI_LAST_OPENED: AtomicUsize = AtomicUsize::new(usize::MAX / 2);

/// Strips Modi's stock opener unless it's been 4+ lines since the last one. Other personas untouched.
pub fn vary_opener(persona: &str, text: &str) -> String {
    if persona != "modi" {
        return text.to_string();
    }
    let n = MODI_LINES.fetch_add(1, Ordering::Relaxed);
    let t = text.trim();
    let Some(op) = MODI_OPENERS.iter().find(|o| t.starts_with(**o)) else { return t.to_string() };
    let last = MODI_LAST_OPENED.load(Ordering::Relaxed);
    if n.wrapping_sub(last) >= 4 {
        MODI_LAST_OPENED.store(n, Ordering::Relaxed);
        return t.to_string();
    }
    let rest = t[op.len()..].trim_start_matches([' ', ',', '!']).trim_start();
    let mut c = rest.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => t.to_string(),
    }
}

/// A random motivational line from the persona's own pack (fallback when the AI misfires).
pub fn quote(persona: &str, name: &str) -> String {
    let p = pack(persona);
    fill_name(pick(p.quotes), &address(persona, name))
}

/// Random pick that never repeats the previous line.
fn pick<'a>(list: &[&'a str]) -> &'a str {
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mut i = ((seed ^ (seed >> 17)) as usize).wrapping_mul(2654435761) % list.len();
    if list.len() > 1 && i == LAST.load(Ordering::Relaxed) {
        i = (i + 1) % list.len();
    }
    LAST.store(i, Ordering::Relaxed);
    list[i]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modi_no_mitron_loop() {
        // 12 lines that all open with an opener: at most 3 keep it, never two in a row.
        let lines: Vec<String> = (0..12).map(|i| vary_opener("modi", if i % 2 == 0 { "मित्रों, काम हो गया!" } else { "Mitron, keep going." })).collect();
        let opened: Vec<bool> = lines.iter().map(|l| l.starts_with("मित्रों") || l.starts_with("Mitron")).collect();
        assert!(opened.iter().filter(|o| **o).count() <= 3, "{lines:?}");
        assert!(!opened.windows(2).any(|w| w[0] && w[1]), "{lines:?}");
        assert_eq!(vary_opener("prime", "Mitron, hi."), "Mitron, hi.");
        assert!(lines.contains(&"Keep going.".to_string()));
    }

    #[test]
    fn dialogues() {
        assert_eq!(dialogue_request(&norm("Say dialogue 3")), Some(Some(3)));
        assert_eq!(dialogue_request(&norm("dialogue number five please")), Some(Some(5)));
        assert_eq!(dialogue_request(&norm("dialogue bolo")), Some(None));
        assert_eq!(dialogue_request(&norm("say your line")), Some(None));
        assert_eq!(dialogue_request(&norm("add a task")), None);
        for p in CHARACTERS {
            assert_eq!(dialogue_titles(p).len(), 10);
            assert!(dialogue(p, "Arpit", Some(1)).is_ok());
            assert!(dialogue(p, "Arpit", Some(11)).is_err());
        }
        assert!(dialogue("modi", "", Some(4)).unwrap().contains("चाय"));
    }

    #[test]
    fn pairing() {
        assert_eq!(persona_after_voice("rvc:prime", "modi"), "prime");
        assert_eq!(persona_after_voice("am_onyx", "modi"), "hype");
        assert_eq!(persona_after_voice("am_onyx", "bro"), "bro");
        assert_eq!(persona_after_voice("rvc:myvoice", "kawaii"), "kawaii");
    }

    #[test]
    fn friend_fill() {
        assert_eq!(fill_name("{name}. Hear me.", "friend"), "Friend. Hear me.");
        assert_eq!(fill_name("Stand tall, {name}.", "friend"), "Stand tall, friend.");
        assert!(all_lines("Arpit", "prime").iter().all(|l| !l.contains("Arpit")));
    }
}

fn has_any(t: &str, keys: &[&str]) -> bool {
    keys.iter().any(|k| t.contains(k))
}

fn norm(t: &str) -> String {
    t.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn gesture(name: &str) {
    crate::device::post_async("/api/anim", json!({ "name": name }));
}

fn robot(path: &str, body: serde_json::Value) {
    crate::device::post_async(path, body);
}

/// If `text` is an instant command, carries it out and returns the persona's line to say.
pub fn quick(shared: &SharedRef, _tx: &Sender<AppEvent>, text: &str) -> Option<String> {
    let t = norm(text);
    if t.is_empty() || t.split_whitespace().count() > 14 {
        return None; // long messages are real questions: let the AI think
    }
    let (name, persona) = {
        let sh = shared.lock().ok()?;
        (sh.store.prefs.name.clone(), sh.store.prefs.personality.clone())
    };
    let p = pack(&persona);
    let addr = address(&persona, &name);
    let fill = |s: &str| fill_name(s, &addr);

    if has_any(&t, &["list dialogue", "list your dialogue", "what dialogues", "which dialogues", "dialogues do you have", "all dialogues", "all your dialogues"]) {
        let titles = dialogue_titles(&persona);
        let list = titles.iter().enumerate().map(|(i, t)| format!("{} {t}", i + 1)).collect::<Vec<_>>().join(", ");
        return Some(match persona.as_str() {
            "modi" => format!("मेरे dialogues: {list}। कोई भी number बोलिए!"),
            _ => format!("My dialogues: {list}. Say a number!"),
        });
    }
    if let Some(n) = dialogue_request(&t) {
        let n = n.map(|n| if n == usize::MAX { dialogue_titles(&persona).len() } else { n });
        gesture("nod");
        return Some(dialogue(&persona, &name, n).unwrap_or_else(|e| e));
    }
    if has_any(&t, &["roll out", "rollout", "let's roll", "lets roll", "mission start", "start the mission", "begin the mission", "move out",
                     "plus ultra", "go beyond"]) {
        shared.lock().ok()?.live.focus_until = crate::server::unix_now() + 25 * 60;
        robot("/api/pomodoro", json!({ "action": "start" }));
        gesture("nod");
        return Some(fill(pick(p.roll_out)));
    }
    if has_any(&t, &["mission complete", "mission accomplished", "stand down", "end the mission", "we're done for today", "done for today"]) {
        shared.lock().ok()?.live.focus_until = 0;
        robot("/api/pomodoro", json!({ "action": "stop" }));
        gesture("laugh");
        return Some(fill(pick(p.stand_down)));
    }
    if has_any(&t, &["speech", "message to all", "your message", "message to the", "message for", "address the troops", "rally the troops", "final words", "last words", "bhashan", "mann ki baat", "mitron"]) {
        gesture("nod");
        return Some(fill(pick(p.speeches)));
    }
    if has_any(
        &t,
        &["motivat", "inspire me", "quote", "pump me up", "hype me", "drop a line", "drop something", "give me a drop", "words of wisdom",
          "encourage me", "i need strength", "i feel like giving up", "i want to give up", "i'm tired", "im tired"],
    ) {
        gesture("nod");
        return Some(fill(pick(p.quotes)));
    }
    None
}
