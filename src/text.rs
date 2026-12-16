//! Local text transformations and explicit browser handoffs.
use base64::{Engine, engine::general_purpose::STANDARD};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Copy)]
pub(super) enum Transform {
    Upper,
    Lower,
    Title,
    Sentence,
    Swap,
    Camel,
    Pascal,
    Snake,
    LoudSnake,
    Kebab,
    Train,
    Dot,
    Trim,
    Collapse,
    RemoveBlankLines,
    RemoveBreaks,
    JoinLines,
    UniqueLines,
    SortLines,
    ReverseLines,
    Normalize,
    UrlEncode,
    UrlDecode,
    HtmlEscape,
    HtmlUnescape,
    Base64Encode,
    Base64Decode,
}

pub(super) const TRANSFORMS: &[(Transform, &str, &str)] = &[
    (Transform::Upper, "BÜYÜK HARF", "UPPERCASE"),
    (Transform::Lower, "küçük harf", "lowercase"),
    (Transform::Title, "Başlık Biçimi", "Title Case"),
    (Transform::Sentence, "Cümle biçimi", "Sentence case"),
    (
        Transform::Swap,
        "Harf büyüklüğünü tersine çevir",
        "Invert letter case",
    ),
    (Transform::Camel, "camelCase", "camelCase"),
    (Transform::Pascal, "PascalCase", "PascalCase"),
    (Transform::Snake, "snake_case", "snake_case"),
    (
        Transform::LoudSnake,
        "SCREAMING_SNAKE_CASE",
        "SCREAMING_SNAKE_CASE",
    ),
    (Transform::Kebab, "kebab-case", "kebab-case"),
    (Transform::Train, "Train-Case", "Train-Case"),
    (Transform::Dot, "dot.case", "dot.case"),
    (
        Transform::Trim,
        "Kenar boşluklarını temizle",
        "Trim whitespace",
    ),
    (
        Transform::Collapse,
        "Tekrarlanan boşlukları temizle",
        "Collapse repeated whitespace",
    ),
    (
        Transform::RemoveBlankLines,
        "Boş satırları kaldır",
        "Remove blank lines",
    ),
    (
        Transform::RemoveBreaks,
        "Satır sonlarını kaldır",
        "Remove line breaks",
    ),
    (Transform::JoinLines, "Satırları birleştir", "Join lines"),
    (
        Transform::UniqueLines,
        "Tekrarlanan satırları kaldır",
        "Remove duplicate lines",
    ),
    (Transform::SortLines, "Satırları sırala", "Sort lines"),
    (
        Transform::ReverseLines,
        "Satır sırasını tersine çevir",
        "Reverse line order",
    ),
    (
        Transform::Normalize,
        "Unicode normalizasyonu (NFC)",
        "Normalize Unicode (NFC)",
    ),
    (Transform::UrlEncode, "URL kodla", "URL encode"),
    (Transform::UrlDecode, "URL kodunu çöz", "URL decode"),
    (Transform::HtmlEscape, "HTML kodla", "HTML escape"),
    (Transform::HtmlUnescape, "HTML kodunu çöz", "HTML unescape"),
    (Transform::Base64Encode, "Base64 kodla", "Base64 encode"),
    (
        Transform::Base64Decode,
        "Base64 kodunu çöz",
        "Base64 decode",
    ),
];

fn case(character: char, upper: bool, tr: bool) -> String {
    match (tr, upper, character) {
        (true, true, 'i') => "İ".into(),
        (true, true, 'ı') => "I".into(),
        (true, false, 'I') => "ı".into(),
        (true, false, 'İ') => "i".into(),
        (_, true, _) => character.to_uppercase().collect(),
        _ => character.to_lowercase().collect(),
    }
}

fn change_case(text: &str, upper: bool, tr: bool) -> String {
    text.chars().map(|c| case(c, upper, tr)).collect()
}

fn capitalize(text: &str, tr: bool) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        case(first, true, tr) + &change_case(chars.as_str(), false, tr)
    })
}

fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut last = None::<char>;
    for character in text.chars() {
        if !character.is_alphanumeric()
            && unicode_normalization::char::canonical_combining_class(character) == 0
        {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            last = None;
            continue;
        }
        if character.is_uppercase() && last.is_some_and(char::is_lowercase) {
            words.push(std::mem::take(&mut word));
        }
        word.push(character);
        last = Some(character);
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

fn sentence(text: &str, tr: bool) -> String {
    let mut start = true;
    let mut result = String::new();
    for c in text.chars() {
        if c.is_alphabetic() {
            result.push_str(&case(c, start, tr));
            start = false;
        } else {
            result.push(c);
            if matches!(c, '.' | '!' | '?') {
                start = true;
            }
        }
    }
    result
}

pub(super) fn transform(op: Transform, text: &str, tr: bool) -> Option<String> {
    use Transform::*;
    Some(match op {
        Upper => change_case(text, true, tr),
        Lower => change_case(text, false, tr),
        Title => text
            .split_word_bounds()
            .map(|part| capitalize(part, tr))
            .collect(),
        Sentence => sentence(text, tr),
        Swap => text
            .chars()
            .map(|c| case(c, c.is_lowercase(), tr))
            .collect(),
        Camel | Pascal | Snake | LoudSnake | Kebab | Train | Dot => {
            let separator = match op {
                Snake | LoudSnake => "_",
                Kebab | Train => "-",
                Dot => ".",
                _ => "",
            };
            words(text)
                .iter()
                .enumerate()
                .map(|(index, word)| match op {
                    Pascal | Train => capitalize(word, tr),
                    Camel if index > 0 => capitalize(word, tr),
                    LoudSnake => change_case(word, true, tr),
                    _ => change_case(word, false, tr),
                })
                .collect::<Vec<_>>()
                .join(separator)
        }
        Trim => text.trim().into(),
        Collapse => text
            .lines()
            .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
            .join("\n"),
        RemoveBlankLines => text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        RemoveBreaks => text.replace(['\r', '\n'], ""),
        JoinLines => text.lines().map(str::trim).collect::<Vec<_>>().join(" "),
        UniqueLines => {
            let mut seen = std::collections::HashSet::new();
            text.lines()
                .filter(|line| seen.insert(*line))
                .collect::<Vec<_>>()
                .join("\n")
        }
        SortLines => {
            let mut lines = text.lines().collect::<Vec<_>>();
            lines.sort_unstable();
            lines.join("\n")
        }
        ReverseLines => text.lines().rev().collect::<Vec<_>>().join("\n"),
        Normalize => text.nfc().collect(),
        UrlEncode => url_encode(text),
        UrlDecode => url_decode(text)?,
        HtmlEscape => html_escape::encode_text(text).into_owned(),
        HtmlUnescape => html_escape::decode_html_entities(text).into_owned(),
        Base64Encode => STANDARD.encode(text),
        Base64Decode => String::from_utf8(STANDARD.decode(text.trim()).ok()?).ok()?,
    })
}

use unicode_segmentation::UnicodeSegmentation;

pub(super) fn url_encode(text: &str) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            result.push(char::from(byte));
        } else {
            let _ = write!(result, "%{byte:02X}");
        }
    }
    result
}

fn url_decode(text: &str) -> Option<String> {
    let mut bytes = text.bytes();
    let mut result = Vec::with_capacity(text.len());
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let first = char::from(bytes.next()?).to_digit(16)?;
            let second = char::from(bytes.next()?).to_digit(16)?;
            result.push((first * 16 + second) as u8);
        } else {
            result.push(byte);
        }
    }
    String::from_utf8(result).ok()
}

pub(super) fn browser_url(engine: usize, text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.len() > 2000 {
        return None;
    }
    let encoded = url_encode(text);
    let url = match engine {
        1 => format!("https://www.google.com/search?q={encoded}"),
        2 => format!("https://www.bing.com/search?q={encoded}"),
        3 => format!("https://duckduckgo.com/?q={encoded}"),
        11 => format!("https://translate.google.com/?sl=auto&tl=tr&text={encoded}&op=translate"),
        12 => format!("https://translate.google.com/?sl=auto&tl=en&text={encoded}&op=translate"),
        13 => format!("https://www.deepl.com/translator#auto/tr/{encoded}"),
        14 => format!("https://www.deepl.com/translator#auto/en/{encoded}"),
        _ => return None,
    };
    Some(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_unicode_and_honors_turkish_case() {
        assert_eq!(
            transform(Transform::Upper, "izmir ılık", true).as_deref(),
            Some("İZMİR ILIK")
        );
        assert_eq!(
            transform(Transform::Normalize, "e\u{301} 🦀", false).as_deref(),
            Some("é 🦀")
        );
    }

    #[test]
    fn transforms_match_the_toolbar_examples() {
        assert_eq!(
            transform(Transform::Camel, "merhaba dünya", true).as_deref(),
            Some("merhabaDünya")
        );
        assert_eq!(
            transform(Transform::Kebab, "Merhaba Dünya", true).as_deref(),
            Some("merhaba-dünya")
        );
        assert_eq!(
            transform(Transform::Title, "merhaba dünya", true).as_deref(),
            Some("Merhaba Dünya")
        );
    }

    #[test]
    fn query_values_cannot_change_browser_parameters() {
        assert_eq!(
            browser_url(1, "İ & x=#").as_deref(),
            Some("https://www.google.com/search?q=%C4%B0%20%26%20x%3D%23")
        );
        assert_eq!(url_decode("%C4%B0%20%26").as_deref(), Some("İ &"));
        assert!(url_decode("%FF").is_none());
        assert!(url_decode("%0").is_none());
    }
}
