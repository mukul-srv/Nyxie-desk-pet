//! Hindi helpers. The robot's ESP32 font is ASCII-only, so Hindi lines are
//! transliterated to Latin letters for its screen ("मित्रों" -> "mitron").

pub fn has_devanagari(s: &str) -> bool {
    s.chars().any(is_deva)
}

/// Keep assistant replies in Latin script. Hindi phrases become Romanized Hinglish.
pub fn for_voice(s: &str) -> String {
    if has_devanagari(s) {
        translit(s)
    } else {
        s.to_string()
    }
}

fn is_deva(c: char) -> bool {
    ('\u{0900}'..='\u{097F}').contains(&c)
}

fn consonant(c: char) -> Option<&'static str> {
    Some(match c {
        'क' => "k",
        'ख' => "kh",
        'ग' => "g",
        'घ' => "gh",
        'ङ' => "n",
        'च' => "ch",
        'छ' => "chh",
        'ज' => "j",
        'झ' => "jh",
        'ञ' => "n",
        'ट' => "t",
        'ठ' => "th",
        'ड' => "d",
        'ढ' => "dh",
        'ण' => "n",
        'त' => "t",
        'थ' => "th",
        'द' => "d",
        'ध' => "dh",
        'न' => "n",
        'प' => "p",
        'फ' => "ph",
        'ब' => "b",
        'भ' => "bh",
        'म' => "m",
        'य' => "y",
        'र' => "r",
        'ल' => "l",
        'व' => "v",
        'श' => "sh",
        'ष' => "sh",
        'स' => "s",
        'ह' => "h",
        _ => return None,
    })
}

fn nukta(c: char) -> Option<&'static str> {
    Some(match c {
        'क' => "q",
        'ख' => "kh",
        'ग' => "gh",
        'ज' => "z",
        'ड' => "r",
        'ढ' => "rh",
        'फ' => "f",
        _ => return None,
    })
}

fn vowel(c: char) -> Option<&'static str> {
    Some(match c {
        'अ' => "a",
        'आ' => "aa",
        'इ' => "i",
        'ई' => "ee",
        'उ' => "u",
        'ऊ' => "oo",
        'ऋ' => "ri",
        'ए' => "e",
        'ऐ' => "ai",
        'ओ' => "o",
        'औ' => "au",
        _ => return None,
    })
}

/// (mid-word, word-final)
fn matra(c: char) -> Option<(&'static str, &'static str)> {
    Some(match c {
        'ा' => ("aa", "a"),
        'ि' => ("i", "i"),
        'ी' => ("ee", "i"),
        'ु' => ("u", "u"),
        'ू' => ("oo", "u"),
        'ृ' => ("ri", "ri"),
        'े' => ("e", "e"),
        'ै' => ("ai", "ai"),
        'ो' => ("o", "o"),
        'ौ' => ("au", "au"),
        _ => return None,
    })
}

/// Rough phonetic transliteration, good enough to read on a tiny screen.
pub fn translit(s: &str) -> String {
    let ch: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let word_end = |j: usize| j >= ch.len() || !is_deva(ch[j]) || ch[j] == '।';
    while i < ch.len() {
        let c = ch[i];
        if let Some(base) = consonant(c) {
            let mut j = i + 1;
            let mut s = base;
            if ch.get(j) == Some(&'\u{093C}') {
                s = nukta(c).unwrap_or(base);
                j += 1;
            }
            out.push_str(s);
            match ch.get(j).copied() {
                Some('\u{094D}') => j += 1, // virama: no vowel
                Some(m) if matra(m).is_some() => {
                    let (mid, fin) = matra(m).unwrap();
                    out.push_str(
                        if word_end(j + 1)
                            || matches!(ch.get(j + 1), Some('ं' | 'ँ')) && word_end(j + 2)
                        {
                            fin
                        } else {
                            mid
                        },
                    );
                    j += 1;
                }
                Some('ं' | 'ँ' | 'ः') => out.push('a'),
                _ => {
                    if !word_end(j) {
                        out.push('a'); // inherent vowel (dropped at word end)
                    }
                }
            }
            i = j;
            continue;
        }
        if let Some(v) = vowel(c) {
            out.push_str(v);
        } else if let Some((mid, _)) = matra(c) {
            out.push_str(mid);
        } else {
            match c {
                'ं' | 'ँ' => out.push('n'),
                'ः' => out.push('h'),
                '।' | '॥' => out.push('.'),
                '\u{094D}' | '\u{093C}' => {}
                '०'..='९' => out.push(char::from(b'0' + (c as u32 - '०' as u32) as u8)),
                _ if is_deva(c) => {}
                _ => out.push(c),
            }
        }
        i += 1;
    }
    out
}

/// Text for the robot screen: ASCII only.
pub fn for_robot(s: &str) -> String {
    let t = if has_devanagari(s) {
        translit(s)
    } else {
        s.to_string()
    };
    t.chars()
        .filter(|c| c.is_ascii())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words() {
        assert_eq!(translit("मित्रों"), "mitron");
        assert_eq!(translit("भाइयों और बहनों"), "bhaaiyon aur bahanon");
        assert_eq!(translit("संकल्प"), "sankalp");
        assert_eq!(translit("काम हो गया।"), "kaam ho gaya.");
        assert_eq!(
            for_robot("दोस्त, Claude को देखिए!"),
            "dost, Claude ko dekhie!"
        );
    }
}
