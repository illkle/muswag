use crate::songs::sort_key;

/// Normalize separators, retaining symbols in names made entirely of punctuation.
pub(super) fn phrase(text: &str) -> String {
    join_words(&sort_key(text))
}

pub(super) fn join_words(folded: &str) -> String {
    let mut result = String::with_capacity(folded.len());
    for word in words(folded) {
        if !result.is_empty() {
            result.push(' ');
        }
        result.push_str(word);
    }
    if result.is_empty() {
        folded.to_owned()
    } else {
        result
    }
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}

// AC/DC gets ac, dc and acdc. Avoid concatenating entire multi-word titles.
pub(super) fn tokens(text: &str, mut emit: impl FnMut(&str)) {
    for chunk in text.split_whitespace() {
        let mut parts = words(chunk);
        if let Some(first) = parts.next() {
            emit(first);
            if let Some(second) = parts.next() {
                emit(second);
                let mut joined = format!("{first}{second}");
                for part in parts {
                    emit(part);
                    joined.push_str(part);
                }
                emit(&joined);
            }
        }
    }
}

const MAX_INITIALS: usize = 12;

pub(super) fn initials(title: &str) -> Option<String> {
    if !title.contains(' ') {
        return None;
    }
    let short: String = title
        .split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(MAX_INITIALS + 1)
        .collect();
    can_abbreviate(&short).then_some(short)
}

pub(super) fn can_abbreviate(s: &str) -> bool {
    (2..=MAX_INITIALS).contains(&s.chars().count())
        && s.chars().all(char::is_alphanumeric)
        && s.chars().any(char::is_alphabetic)
}

pub(super) fn can_correct(word: &str) -> bool {
    // Never "correct" a release year into every other year of the decade.
    word.chars().nth(3).is_some() && word.chars().any(char::is_alphabetic)
}

const KEYS: &str = "`qwertyuiop[]asdfghjkl;'zxcvbnm,.";
const RU: &str = "ёйцукенгшщзхъфывапролджэячсмитьбю";
const LETTERS: &[(&str, char)] = &[
    ("shch", 'щ'),
    ("sch", 'щ'),
    ("yo", 'ё'),
    ("zh", 'ж'),
    ("kh", 'х'),
    ("ts", 'ц'),
    ("ch", 'ч'),
    ("sh", 'ш'),
    ("yu", 'ю'),
    ("ya", 'я'),
    ("a", 'а'),
    ("b", 'б'),
    ("v", 'в'),
    ("g", 'г'),
    ("d", 'д'),
    ("e", 'е'),
    ("z", 'з'),
    ("i", 'и'),
    ("j", 'й'),
    ("k", 'к'),
    ("l", 'л'),
    ("m", 'м'),
    ("n", 'н'),
    ("o", 'о'),
    ("p", 'п'),
    ("r", 'р'),
    ("s", 'с'),
    ("t", 'т'),
    ("u", 'у'),
    ("f", 'ф'),
    ("h", 'х'),
    ("c", 'ц'),
    ("y", 'ы'),
    ("w", 'в'),
    ("e", 'э'),
    ("", 'ъ'),
    ("", 'ь'),
];

/// Convert one script at a time so mixed queries keep the other half.
pub(super) fn alternatives(input: &str, literal: &str) -> Vec<String> {
    let lower = input.trim().to_lowercase();
    let latin = lower.chars().any(|c| c.is_ascii_alphabetic());
    let russian = lower.chars().any(|c| RU.contains(c));
    let mut variants = Vec::new();
    for (enabled, from_latin) in [(latin, true), (russian, false)] {
        if enabled {
            for variant in convert(&lower, from_latin) {
                if variant != literal
                    && super::valid_query(&variant)
                    && !variants.contains(&variant)
                {
                    variants.push(variant);
                }
            }
        }
    }
    variants
}

fn convert(lower: &str, latin: bool) -> Vec<String> {
    let (from, to) = if latin { (KEYS, RU) } else { (RU, KEYS) };
    let layout: String = lower
        .chars()
        .map(|c| {
            from.chars()
                .zip(to.chars())
                .find(|(k, _)| *k == c)
                .map_or(c, |(_, v)| v)
        })
        .collect();
    let mut translit = String::new();
    let mut tail = lower;
    while let Some(c) = tail.chars().next() {
        if latin {
            if let Some(&(pair, letter)) = LETTERS
                .iter()
                .find(|(p, _)| !p.is_empty() && tail.starts_with(p))
            {
                // In common spellings like Tsoy and Moy, y follows a vowel.
                let after_vowel =
                    translit.ends_with(['а', 'е', 'ё', 'и', 'о', 'у', 'ы', 'э', 'ю', 'я']);
                translit.push(if letter == 'ы' && after_vowel {
                    'й'
                } else {
                    letter
                });
                tail = &tail[pair.len()..];
                continue;
            }
            translit.push(c);
        } else if let Some(&(pair, _)) = LETTERS.iter().find(|(_, letter)| *letter == c) {
            translit.push_str(pair);
        } else {
            translit.push(c);
        }
        tail = &tail[c.len_utf8()..];
    }
    vec![phrase(&layout), phrase(&translit)]
}
