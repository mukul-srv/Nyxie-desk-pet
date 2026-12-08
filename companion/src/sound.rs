//! Nyxie's local expression sounds, synthesized without recordings or TTS.

use std::f32::consts::PI;
use std::sync::OnceLock;

use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum Sound {
    Meow,
    Purr,
    Hiss,
    Trill,
    Mrrp,
    Chirp,
    Yawn,
    Grumble,
}

/// Pick a cat sound that fits Nyxie's current expression.
pub fn for_mood(mood: &str) -> Sound {
    match mood {
        "angry" => Sound::Hiss,
        "sus" => Sound::Grumble,
        "sleepy" => Sound::Yawn,
        "happy" | "sad" | "love" => Sound::Purr,
        "curious" | "surprised" => Sound::Mrrp,
        "excited" => Sound::Chirp,
        "focus" => Sound::Trill,
        _ => Sound::Meow,
    }
}

pub fn reply_mood(text: &str) -> &'static str {
    let reply = text.trim_start().to_ascii_lowercase();
    if reply.starts_with("i couldn't") || reply.starts_with("i stopped")
        || reply.starts_with("nyah, i couldn't")
    {
        "sus"
    } else if reply.starts_with("finished ") || reply.starts_with("done,") {
        "excited"
    } else if reply.contains('?') {
        "curious"
    } else {
        "happy"
    }
}

const RATE: u32 = 22_050;

fn render(sound: Sound) -> Vec<u8> {
    let duration = match sound {
        Sound::Meow => 0.62,
        Sound::Purr => 1.10,
        Sound::Hiss => 0.48,
        Sound::Trill => 0.32,
        Sound::Mrrp => 0.25,
        Sound::Chirp => 0.42,
        Sound::Yawn => 0.77,
        Sound::Grumble => 0.49,
    };
    let len = (duration * RATE as f32) as usize;
    let mut samples = Vec::with_capacity(len);
    let mut phase = 0.0f32;
    let mut noise = 0.0f32;
    let mut rng = 0xA341_316Cu32;
    for i in 0..len {
        let t = i as f32 / RATE as f32;
        let attack = (t / 0.025).clamp(0.0, 1.0);
        let release = ((duration - t) / 0.12).clamp(0.0, 1.0);
        let env = attack * release;
        let sample = match sound {
            Sound::Meow | Sound::Trill | Sound::Mrrp | Sound::Chirp | Sound::Yawn => {
                let sweep = (t / duration).clamp(0.0, 1.0);
                let arch = (sweep * PI).sin();
                let (f0, pulse, gain) = match sound {
                    Sound::Trill => (455.0 + arch * 385.0, 0.60 + 0.40 * (2.0 * PI * 34.0 * t).sin().abs(), 0.15),
                    Sound::Mrrp => (335.0 + sweep * sweep * 570.0, 0.82 + arch * 0.18, 0.15),
                    Sound::Chirp => (680.0 + (2.0 * PI * sweep).sin().abs() * 330.0,
                        0.18 + 0.82 * (2.0 * PI * sweep).sin().abs(), 0.16),
                    Sound::Yawn => (460.0 + arch * 230.0 - sweep * 225.0, 0.75 + arch * 0.25, 0.12),
                    _ => (610.0 + arch * 260.0 - sweep * 130.0, 0.92, 0.19),
                };
                phase += 2.0 * PI * f0 / RATE as f32;
                let voiced = phase.sin() + 0.35 * (phase * 2.0).sin() + 0.12 * (phase * 3.0).sin();
                voiced * (pulse + (t * 2.0 * PI * 3.0).sin() * 0.08) * env * gain
            }
            Sound::Purr => {
                phase += 2.0 * PI * 36.0 / RATE as f32;
                let flutter = 0.45 + 0.55 * (2.0 * PI * 24.0 * t).sin().abs();
                (phase.sin() * 0.48 + (phase * 2.0).sin() * 0.28 + (phase * 3.0).sin() * 0.10)
                    * flutter
                    * env
                    * 0.22
            }
            Sound::Hiss => {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                let white = (rng as i32 as f32) / i32::MAX as f32;
                noise = noise * 0.72 + white * 0.28;
                noise * env * 0.24
            }
            Sound::Grumble => {
                phase += 2.0 * PI * (145.0 - 50.0 * t / duration) / RATE as f32;
                (phase.sin() + 0.33 * (3.0 * phase).sin()) * (0.60 + 0.40 * (2.0 * PI * 28.0 * t).sin().abs()) * env * 0.13
            }
        };
        samples.push(sample.clamp(-1.0, 1.0));
    }
    wav(&samples)
}

fn wav(samples: &[f32]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32000.0) as i16).to_le_bytes());
    }
    out
}

static BANK: [OnceLock<Vec<u8>>; Sound::Grumble as usize + 1] = [const { OnceLock::new() }; Sound::Grumble as usize + 1];

/// Plays asynchronously (a new sound cuts the previous one).
pub fn play(s: Sound) {
    {
        let data = BANK[s as usize].get_or_init(|| render(s));
        // The buffer lives in a static, so it outlives the async playback.
        unsafe {
            PlaySoundW(
                data.as_ptr() as *const u16,
                std::ptr::null_mut(),
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            );
        }
    }
}
