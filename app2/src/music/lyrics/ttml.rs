use std::collections::HashMap;

use roxmltree::{Document, Node, ParsingOptions};

use crate::model::LyricTranslation;

use super::{Line, Lyrics, MAX_LINE_BYTES, MAX_TEXT_BYTES, Source, Word};

const TTML_METADATA: &str = "http://www.w3.org/ns/ttml#metadata";
const ITUNES_EXTENSIONS: &str = "http://itunes.apple.com/lyric-ttml-extensions";
const ITUNES_METADATA: &str = "http://music.apple.com/lyric-ttml-internal";
const ITUNES_NAMESPACES: [&str; 2] = [ITUNES_EXTENSIONS, ITUNES_METADATA];
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const MAX_TRANSLATIONS_PER_LINE: usize = 8;

pub(super) fn parse(text: &str) -> Option<Lyrics> {
    parse_with_source(text, Source::Local)
}

pub(super) fn parse_with_source(text: &str, source: Source) -> Option<Lyrics> {
    if text.len() > MAX_TEXT_BYTES {
        return None;
    }
    let document = Document::parse_with_options(
        text.trim_start_matches('\u{feff}'),
        ParsingOptions {
            nodes_limit: 20_000,
            ..Default::default()
        },
    )
    .ok()?;
    let root = document.root_element();
    if !root.has_tag_name("tt") {
        return None;
    }
    let body = root.children().find(|node| node.has_tag_name("body"))?;
    let clock = if source == Source::LrcRed
        || ITUNES_NAMESPACES
            .into_iter()
            .any(|namespace| root.lookup_prefix(namespace).is_some())
        || body
            .descendants()
            .any(|node| node.has_tag_name("p") && itunes_key(node).is_some())
    {
        Clock::Absolute
    } else {
        Clock::Relative
    };
    let mut sidecar = sidecar_romanizations(root);
    let lines = body
        .descendants()
        .filter(|node| node.has_tag_name("p"))
        .filter_map(|node| line(node, clock, &mut sidecar))
        .collect();
    let mut lyrics = Lyrics {
        source,
        lines,
        instrumental: false,
        attribution: None,
    };
    lyrics.prepare();
    lyrics.usable().then_some(lyrics)
}

fn sidecar_romanizations<'a>(root: Node<'a, '_>) -> HashMap<&'a str, String> {
    let mut romanizations = HashMap::new();
    let tracks = root
        .children()
        .filter(|node| node.has_tag_name("head"))
        .flat_map(|head| head.children())
        .filter(|node| node.has_tag_name("metadata"))
        .flat_map(|metadata| {
            metadata
                .children()
                .find(|node| matches_metadata(*node, "iTunesMetadata", root))
                .unwrap_or(metadata)
                .children()
        })
        .filter(|node| matches_metadata(*node, "transliterations", root))
        .flat_map(|tracks| tracks.children())
        .filter(|node| {
            matches_metadata(*node, "transliteration", root)
                && node.attribute((XML_NS, "lang")).is_some_and(latin_script)
        });
    for text in tracks
        .flat_map(|track| track.children())
        .filter(|node| matches_metadata(*node, "text", root))
    {
        if let Some(key) = text.attribute("for")
            && !key.is_empty()
            && !romanizations.contains_key(key)
            && let Some(value) = auxiliary_text(text)
        {
            romanizations.insert(key, value);
        }
    }
    romanizations
}

fn matches_metadata(node: Node<'_, '_>, name: &str, root: Node<'_, '_>) -> bool {
    let namespace = node.tag_name().namespace();
    node.has_tag_name(name)
        && (namespace == Some(ITUNES_METADATA) || namespace == root.tag_name().namespace())
}

fn role<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    node.attribute((TTML_METADATA, "role"))
}

fn itunes_key<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    ITUNES_NAMESPACES
        .into_iter()
        .find_map(|namespace| node.attribute((namespace, "key")))
}

fn latin_script(lang: &str) -> bool {
    lang.split('-')
        .skip(1)
        .take_while(|part| part.len() > 1)
        .find(|part| part.len() == 4 && part.bytes().all(|byte| byte.is_ascii_alphabetic()))
        .is_some_and(|script| script.eq_ignore_ascii_case("Latn"))
}

fn inline_romanization(node: Node<'_, '_>) -> Option<String> {
    match node.attribute((XML_NS, "lang")) {
        Some(lang) if latin_script(lang) => auxiliary_text(node),
        Some(_) => None,
        None => auxiliary_text(node).filter(|text| {
            let mut letters = text.chars().filter(|ch| ch.is_alphabetic()).peekable();
            letters.peek().is_some()
                && letters.all(|ch| {
                    matches!(
                        ch,
                        'A'..='Z' | 'a'..='z'
                            | '\u{00aa}' | '\u{00ba}' | '\u{00c0}'..='\u{024f}'
                            | '\u{1e00}'..='\u{1eff}' | '\u{2c60}'..='\u{2c7f}'
                            | '\u{a720}'..='\u{a7ff}' | '\u{fb00}'..='\u{fb06}'
                            | '\u{ff21}'..='\u{ff3a}' | '\u{ff41}'..='\u{ff5a}'
                    )
                })
        }),
    }
}

fn auxiliary_text(node: Node<'_, '_>) -> Option<String> {
    let mut text = String::new();
    collect(node, &mut text, &mut Vec::new(), 0, None)?;
    let text = text.trim();
    (!text.is_empty() && text.len() <= MAX_LINE_BYTES).then(|| text.to_owned())
}

fn inline_translations(node: Node<'_, '_>, original: &str) -> Vec<LyricTranslation> {
    let mut translations: Vec<LyricTranslation> = Vec::new();
    for span in node
        .children()
        .filter(|child| child.has_tag_name("span") && role(*child) == Some("x-translation"))
    {
        let Some(language) = span
            .attribute((XML_NS, "lang"))
            .and_then(translation_language)
        else {
            continue;
        };
        if translations.iter().any(|entry| entry.language == language) {
            continue;
        }
        let Some(text) = auxiliary_text(span).filter(|text| text != original) else {
            continue;
        };
        translations.push(LyricTranslation { language, text });
        if translations.len() == MAX_TRANSLATIONS_PER_LINE {
            break;
        }
    }
    translations
}

fn translation_language(value: &str) -> Option<String> {
    if value.len() > 35 {
        return None;
    }
    let mut parts = value.split('-');
    let language = parts.next()?;
    if !(2..=8).contains(&language.len())
        || !language.bytes().all(|byte| byte.is_ascii_alphabetic())
        || ["und", "mul", "zxx"]
            .iter()
            .any(|code| language.eq_ignore_ascii_case(code))
        || !parts.all(|part| {
            (1..=8).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
    {
        return None;
    }
    Some(value.to_ascii_lowercase())
}

fn line(node: Node<'_, '_>, clock: Clock, sidecar: &mut HashMap<&str, String>) -> Option<Line> {
    let time_ms = match clock {
        Clock::Absolute if node.attribute("begin").is_none() => None,
        _ => Some(begin(node, clock)?),
    };
    let mut text = String::new();
    let mut spans = Vec::new();
    collect(node, &mut text, &mut spans, 0, Some(clock))?;
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_LINE_BYTES {
        return None;
    }
    let trim = text.len() - text.trim_start().len();
    let words: Vec<_> = spans
        .into_iter()
        .filter_map(|(span, start, end)| {
            let first = span.start.max(trim).min(trim + trimmed.len()) - trim;
            let last = span.end.max(trim).min(trim + trimmed.len()) - trim;
            Word::in_line(trimmed, first..last, start, end)
        })
        .collect();
    let time_ms = time_ms.or_else(|| words.iter().map(|word| word.time_ms).min());
    let linked_romanization = itunes_key(node).and_then(|key| sidecar.remove(key));
    let romanization = node
        .children()
        .filter(|child| child.has_tag_name("span") && role(*child) == Some("x-roman"))
        .find_map(inline_romanization)
        .or(linked_romanization);
    Some(Line {
        time_ms,
        text: trimmed.to_owned(),
        romanization,
        translations: inline_translations(node, trimmed),
        words,
    })
}

type Span = (std::ops::Range<usize>, u64, Option<u64>);

#[derive(Clone, Copy)]
enum Clock {
    Absolute,
    Relative,
}

fn collect(
    node: Node<'_, '_>,
    text: &mut String,
    spans: &mut Vec<Span>,
    depth: u8,
    clock: Option<Clock>,
) -> Option<()> {
    if depth >= 32 || text.len() > MAX_LINE_BYTES {
        return None;
    }
    for child in node
        .children()
        .filter(|child| child.is_text() || child.is_element())
    {
        if child.is_text() {
            text.push_str(child.text().unwrap_or_default());
        } else if matches!(role(child), Some("x-roman" | "x-translation")) {
            continue;
        } else if child.has_tag_name("br") {
            text.push('\n');
        } else {
            let first = text.len();
            let existing = spans.len();
            collect(child, text, spans, depth + 1, clock)?;
            if child.has_tag_name("span")
                && spans.len() == existing
                && child.attribute("begin").is_some()
                && let Some(clock) = clock
                && let Some(start) = begin(child, clock)
            {
                let end = child
                    .attribute("dur")
                    .and_then(milliseconds)
                    .and_then(|duration| start.checked_add(duration))
                    .or_else(|| {
                        let end = milliseconds(child.attribute("end")?)?;
                        match clock {
                            Clock::Absolute => Some(end),
                            Clock::Relative => {
                                begin(child.parent_element()?, clock)?.checked_add(end)
                            }
                        }
                    });
                spans.push((first..text.len(), start, end));
            }
        }
    }
    Some(())
}

fn begin(node: Node<'_, '_>, clock: Clock) -> Option<u64> {
    match clock {
        Clock::Absolute => milliseconds(node.attribute("begin")?),
        Clock::Relative => node
            .ancestors()
            .filter_map(|parent| parent.attribute("begin"))
            .try_fold(0_u64, |sum, offset| sum.checked_add(milliseconds(offset)?)),
    }
}

fn milliseconds(value: &str) -> Option<u64> {
    let steps: Vec<_> = value.split(':').collect();
    let seconds = match steps.as_slice() {
        [hours, minutes, seconds] => {
            hours.parse::<u64>().ok()? as f64 * 3600.0
                + minutes.parse::<u64>().ok()? as f64 * 60.0
                + seconds.parse::<f64>().ok()?
        }
        [minutes, seconds] => {
            minutes.parse::<u64>().ok()? as f64 * 60.0 + seconds.parse::<f64>().ok()?
        }
        [single] => {
            let (number, factor) = [("ms", 0.001), ("s", 1.0), ("m", 60.0), ("h", 3600.0)]
                .iter()
                .find_map(|(suffix, factor)| {
                    single.strip_suffix(suffix).map(|number| (number, *factor))
                })
                .unwrap_or((single, 1.0));
            number.parse::<f64>().ok()? * factor
        }
        _ => return None,
    };
    (seconds.is_finite() && (0.0..u64::MAX as f64 / 1000.0).contains(&seconds))
        .then(|| (seconds * 1000.0).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::Source;

    #[test]
    fn ttml_inherits_position_and_keeps_syllable_ranges() {
        let lyrics = super::parse(r#"<tt xmlns="http://www.w3.org/ns/ttml"><body begin="1s"><div><p begin="2s"><span begin="250ms" dur="300ms">🎵</span> <span begin="0.550s">Тест</span></p></div></body></tt>"#).unwrap();
        assert_eq!(lyrics.active_line(2999), None);
        assert_eq!(lyrics.active_line(3000), Some(0));
        assert_eq!(lyrics.lines[0].text, "🎵 Тест");
        let words = &lyrics.lines[0].words;
        assert_eq!(words[0].end_ms, Some(3550));
        assert_eq!(words[1].start_utf16, 3);
    }

    #[test]
    fn apple_metadata_attaches_latin_text_to_the_matching_line_key() {
        let lyrics = super::parse(
            r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:apple="http://itunes.apple.com/lyric-ttml-extensions">
<head><metadata><iTunesMetadata xmlns="http://music.apple.com/lyric-ttml-internal"><transliterations>
<transliteration xml:lang="ja-Kana"><text for="L2">ほし</text></transliteration>
<transliteration xml:lang="ja-Latn"><text for="L2"><span begin="2.1s">ho</span><span begin="2.3s">shi</span>!</text><text for="L3">   </text><text for="L4">wrong line</text></transliteration>
</transliterations></iTunesMetadata></metadata></head>
<body><div begin="2s">
<p apple:key="L1" begin="4s">海</p>
<p apple:key="L2" begin="2s"><span begin="2.1s" end="2.6s">星</span></p>
<p apple:key="L3" begin="3s">山</p>
<p apple:key="L2" begin="5s">空</p>
</div></body></tt>"#,
        )
        .unwrap();
        let line = &lyrics.lines[0];
        assert_eq!(lyrics.active_line(1999), None);
        assert_eq!(lyrics.active_line(2000), Some(0));
        assert_eq!(line.text, "星");
        assert_eq!(line.romanization.as_deref(), Some("hoshi!"));
        assert_eq!(line.words.len(), 1);
        assert_eq!(line.words[0].time_ms, 2100);
        assert_eq!(line.words[0].end_ms, Some(2600));
        assert!(
            lyrics.lines[1..]
                .iter()
                .all(|line| line.romanization.is_none())
        );
    }

    #[test]
    fn internal_apple_namespace_uses_absolute_times_and_links_romanization() {
        let lyrics = super::parse(
            r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:apple="http://music.apple.com/lyric-ttml-internal">
<head><metadata><apple:iTunesMetadata><apple:transliterations><apple:transliteration xml:lang="zh-Latn-pinyin">
<apple:text for="verse">xīng</apple:text>
</apple:transliteration></apple:transliterations></apple:iTunesMetadata></metadata></head>
<body><div begin="2s"><p begin="2s" apple:key="verse"><span begin="2.3s" end="2.5s">星</span></p></div></body></tt>"#,
        )
        .unwrap();
        assert_eq!(lyrics.active_line(1999), None);
        assert_eq!(lyrics.active_line(2000), Some(0));
        let line = &lyrics.lines[0];
        assert_eq!(line.romanization.as_deref(), Some("xīng"));
        assert_eq!(line.words[0].time_ms, 2300);
        assert_eq!(line.words[0].end_ms, Some(2500));
    }

    #[test]
    fn inline_romanization_does_not_change_original_text_or_word_offsets() {
        let lyrics = super::parse(
            r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:m="http://www.w3.org/ns/ttml#metadata">
<body><div><p begin="1s"><span begin="0s">🎵</span> <span m:role="x-translation" xml:lang="en" begin="100ms">Hello</span><span m:role="x-roman" xml:lang="ko-Latn" begin="150ms">annyeong</span><span begin="250ms" end="700ms">안녕</span></p></div></body></tt>"#,
        )
        .unwrap();
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "🎵 안녕");
        assert_eq!(line.romanization.as_deref(), Some("annyeong"));
        assert_eq!(line.words.len(), 2);
        let word = &line.words[1];
        assert_eq!((word.time_ms, word.end_ms), (1250, Some(1700)));
        assert_eq!((word.start_utf16, word.end_utf16), (3, 5));
    }

    #[test]
    fn untagged_inline_romanization_accepts_latin_letters_with_diacritics() {
        let lyrics = super::parse(
            r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:m="http://www.w3.org/ns/ttml#metadata">
<body><div>
<p begin="1s">星<span m:role="x-roman">xīng — 2</span></p>
<p begin="2s">月<span m:role="x-roman">yuè 月</span></p>
<p begin="3s">海<span m:role="x-roman" xml:lang="ja-Kana-x-Latn">umi</span></p>
<p begin="4s">山<span m:role="x-roman">♪</span></p>
</div></body></tt>"#,
        )
        .unwrap();
        assert_eq!(lyrics.lines[0].text, "星");
        assert_eq!(lyrics.lines[0].romanization.as_deref(), Some("xīng — 2"));
        assert!(
            lyrics.lines[1..]
                .iter()
                .all(|line| line.romanization.is_none())
        );
    }

    #[test]
    fn absolute_ttml_requires_a_timed_line_or_timed_words() {
        let lyrics = super::parse_with_source(
            r#"<tt xmlns="http://www.w3.org/ns/ttml"><body><div begin="2s">
<p>First line</p><p><span begin="2.5s" end="3s">Timed</span></p><p>Last line</p>
</div></body></tt>"#,
            Source::LrcRed,
        )
        .unwrap();
        assert_eq!(lyrics.source, Source::LrcRed);
        assert_eq!(lyrics.active_line(2499), None);
        assert_eq!(lyrics.active_line(2500), Some(0));
        assert_eq!(lyrics.lines[0].words[0].end_ms, Some(3000));
        assert!(lyrics.lines[1..].iter().all(|line| line.time_ms.is_none()));
    }
}
