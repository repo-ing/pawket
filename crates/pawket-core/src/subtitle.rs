//! WebVTT and SRT text, read into timed segments.
//!
//! Captions are a site's text: every number is bounded, unknown markup is
//! kept as text rather than guessed at, and the file is read lazily so a
//! page of transcript never needs the whole file in segments.

use crate::captions::{CaptionTrack, Segment, Transcript};
use std::fmt::Write;

/// The most text one page of transcript carries, in bytes.
pub const MAX_TRANSCRIPT_BYTES: usize = 60_000;
/// The most segments one page of transcript carries.
pub const MAX_SEGMENTS: usize = 2_000;
/// Digits allowed in one part of a timestamp: bounds the arithmetic.
const MAX_TIME_DIGITS: usize = 9;
/// Longest `&name;` entity read.
const MAX_ENTITY_CHARS: usize = 10;

/// One page of a transcript, from the first segment starting at `from_ms`.
pub fn transcript(track: &CaptionTrack, data: &str, from_ms: u64) -> Transcript {
    let data = data.replace("\r\n", "\n").replace('\r', "\n");
    let mut kept: Vec<Segment> = Vec::new();
    let mut bytes = 0;
    let mut next_from_ms = None;
    for segment in segments(&data, track.automatic).filter(|s| s.start_ms >= from_ms) {
        let size = segment.text.len() + 1;
        if kept.len() < MAX_SEGMENTS && bytes + size <= MAX_TRANSCRIPT_BYTES {
            bytes += size;
            kept.push(segment);
            continue;
        }
        if kept.is_empty() {
            // One cue longer than a page: keep its start rather than nothing.
            next_from_ms = Some(segment.start_ms + 1);
            kept.push(Segment {
                text: cut_at_boundary(&segment.text, MAX_TRANSCRIPT_BYTES).to_string(),
                ..segment
            });
        } else {
            next_from_ms = Some(segment.start_ms);
        }
        break;
    }
    let text = kept
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    Transcript {
        lang: track.lang.clone(),
        automatic: track.automatic,
        text,
        segments: kept,
        truncated: next_from_ms.is_some(),
        next_from_ms,
    }
}

/// Every segment of a caption file, in order of time.
pub(crate) fn every_segment(track: &CaptionTrack, data: &str) -> Vec<Segment> {
    let data = data.replace("\r\n", "\n").replace('\r', "\n");
    let mut found: Vec<Segment> = segments(&data, track.automatic).collect();
    // Stable, so segments that share a start keep the file's order.
    found.sort_by_key(|segment| segment.start_ms);
    found
}

/// The same as an SRT file. One caption is gone by the time the next one
/// comes: players show overlapping ones on top of each other.
pub(crate) fn to_srt(segments: &[Segment]) -> String {
    let time = |ms: u64| {
        let (seconds, ms) = (ms / 1000, ms % 1000);
        let (minutes, seconds) = (seconds / 60, seconds % 60);
        format!(
            "{:02}:{:02}:{seconds:02},{ms:03}",
            minutes / 60,
            minutes % 60
        )
    };
    let mut file = String::new();
    let mut count = 0;
    for (n, segment) in segments.iter().enumerate() {
        let next = segments[n + 1..]
            .iter()
            .map(|it| it.start_ms)
            .find(|start| *start > segment.start_ms);
        let end = next.map_or(segment.end_ms, |next| segment.end_ms.min(next));
        if end <= segment.start_ms {
            continue;
        }
        count += 1;
        let _ = write!(
            file,
            "{count}\n{} --> {}\n{}\n\n",
            time(segment.start_ms),
            time(end),
            segment.text
        );
    }
    file
}

/// Segments in order. For automatic captions, a cue that follows straight on
/// from the previous one drops the lines it repeats: that is how rolling
/// captions show each line twice. Uploaded captions keep every line, so a
/// chorus or a repeated "No." stays.
fn segments(data: &str, rolling: bool) -> impl Iterator<Item = Segment> + '_ {
    cues(data)
        .scan((0u64, Vec::<String>::new()), move |previous, cue| {
            let lines: Vec<String> = cue
                .lines
                .iter()
                .map(|line| clean_line(line))
                .filter(|line| !line.is_empty())
                .collect();
            let follows_on = rolling && cue.start_ms <= previous.0;
            let fresh: Vec<&String> = lines
                .iter()
                .filter(|line| !(follows_on && previous.1.contains(line)))
                .collect();
            let segment = (!fresh.is_empty()).then(|| Segment {
                start_ms: cue.start_ms,
                end_ms: cue.end_ms,
                text: fresh
                    .iter()
                    .map(|line| line.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            });
            if !lines.is_empty() {
                *previous = (cue.end_ms, lines);
            }
            Some(segment)
        })
        .flatten()
}

struct Cue<'a> {
    start_ms: u64,
    end_ms: u64,
    lines: Vec<&'a str>,
}

/// Cues of WebVTT or SRT with `\n` line ends, read one block at a time.
/// Blocks are separated by lines that are blank or only spaces.
fn cues(data: &str) -> impl Iterator<Item = Cue<'_>> + '_ {
    let mut lines = data.lines();
    std::iter::from_fn(move || loop {
        let block: Vec<&str> = lines
            .by_ref()
            .skip_while(|line| line.trim().is_empty())
            .take_while(|line| !line.trim().is_empty())
            .collect();
        if block.is_empty() {
            return None;
        }
        if let Some(cue) = cue(&block) {
            return Some(cue);
        }
    })
}

/// A block's timing line and the text after it; ids, NOTE, STYLE and REGION
/// blocks have no timing and are skipped.
fn cue<'a>(block: &[&'a str]) -> Option<Cue<'a>> {
    let at = block.iter().position(|line| line.contains("-->"))?;
    let (start_ms, end_ms) = timing(block[at])?;
    Some(Cue {
        start_ms,
        end_ms,
        lines: block[at + 1..].to_vec(),
    })
}

/// `00:01:02.500 --> 00:01:04.000 align:start` (or SRT's commas).
pub(crate) fn timing(line: &str) -> Option<(u64, u64)> {
    let (start, rest) = line.split_once("-->")?;
    let end = rest.split_whitespace().next()?;
    Some((timestamp(start.trim())?, timestamp(end)?))
}

/// `mm:ss.ttt` or `hh:mm:ss.ttt`, digits only and few enough of them that
/// the sums can't overflow.
fn timestamp(text: &str) -> Option<u64> {
    let (clock, fraction) = text.split_once(['.', ',']).unwrap_or((text, "0"));
    let number = |part: &str| -> Option<u64> {
        let digits = !part.is_empty()
            && part.len() <= MAX_TIME_DIGITS
            && part.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| part.parse().ok()).flatten()
    };
    let parts: Vec<u64> = clock.split(':').map(number).collect::<Option<_>>()?;
    let seconds = match parts.as_slice() {
        [m, s] => m * 60 + s,
        [h, m, s] => h * 3600 + m * 60 + s,
        _ => return None,
    };
    number(fraction)?;
    let millis: u64 = format!("{fraction:0<3}").get(..3)?.parse().ok()?;
    Some(seconds * 1000 + millis)
}

/// A caption line without markup or extra spaces. `<` starts a tag only
/// when a tag can follow (`<i>`, `</c>`, `<00:00:01.000>`, `<v Name>`);
/// a bare `<`, as in "a < b", is text.
fn clean_line(line: &str) -> String {
    let mut text = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find('<') {
        text.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let starts_tag = after
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '/' || c == '.');
        match after.find('>').filter(|_| starts_tag) {
            Some(end) => rest = &after[end + 1..],
            None => {
                text.push('<');
                rest = after;
            }
        }
    }
    text.push_str(rest);
    decode_entities(&text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Named and numeric entities, in one pass so `&amp;lt;` stays `&lt;`.
/// Direction marks are dropped; unknown entities are kept as written.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let entity = after
            .find(';')
            .filter(|end| *end <= MAX_ENTITY_CHARS)
            .and_then(|end| entity(&after[..end]).map(|c| (c, end)));
        match entity {
            Some((decoded, end)) => {
                out.extend(decoded);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.retain(|c| !is_direction_mark(c));
    out
}

/// The character an entity stands for; `Some(None)` for one to drop.
fn entity(name: &str) -> Option<Option<char>> {
    let named = match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        "lrm" | "rlm" => return Some(None),
        _ => None,
    };
    if named.is_some() {
        return Some(named);
    }
    let code = match name.strip_prefix('#')? {
        hex if hex.starts_with(['x', 'X']) => u32::from_str_radix(&hex[1..], 16).ok()?,
        decimal => decimal.parse().ok()?,
    };
    let c = char::from_u32(code).filter(|c| !c.is_control())?;
    Some((!is_direction_mark(c)).then_some(c))
}

fn is_direction_mark(c: char) -> bool {
    matches!(c, '\u{200E}' | '\u{200F}')
}

/// The longest start of `text` within `limit` bytes, on a character edge.
fn cut_at_boundary(text: &str, limit: usize) -> &str {
    let end = (0..=limit.min(text.len()))
        .rev()
        .find(|at| text.is_char_boundary(*at))
        .unwrap_or(0);
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(automatic: bool) -> CaptionTrack {
        CaptionTrack {
            lang: "en".into(),
            automatic,
            ..CaptionTrack::default()
        }
    }

    fn read(data: &str) -> Transcript {
        transcript(&track(false), data, 0)
    }

    #[test]
    fn reads_uploaded_webvtt_with_styling_and_settings() {
        let vtt = "WEBVTT\nKind: captions\nLanguage: en\n\n00:00:01.200 --> 00:00:03.360 align:start position:0%\n<v Jawed>All right, so here we are, in front of the\nelephants\n\nNOTE a comment\n\nSTYLE\n::cue { color: red }\n\n1\n00:01:05.318 --> 00:01:07.974\nthe cool thing &amp; <c.yellow>trunks</c>\n";
        let result = read(vtt);
        assert_eq!(
            result.segments[0],
            Segment {
                start_ms: 1200,
                end_ms: 3360,
                text: "All right, so here we are, in front of the elephants".into(),
            }
        );
        assert_eq!(result.segments[1].start_ms, 65_318);
        assert_eq!(result.segments[1].text, "the cool thing & trunks");
        assert_eq!(result.segments.len(), 2);
        assert!(!result.truncated);
    }

    #[test]
    fn reads_srt_with_any_line_ends_and_space_only_separators() {
        let srt = "1\r\n00:00:00,500 --> 00:00:02,000\r\nHello there\r\n\r\n2\r\n01:00:02,000 --> 01:00:04,250\r\n<i>General Kenobi</i>\r\n";
        let result = read(srt);
        assert_eq!(result.text, "Hello there\nGeneral Kenobi");
        assert_eq!(
            (result.segments[1].start_ms, result.segments[1].end_ms),
            (3_602_000, 3_604_250)
        );
        let spaced =
            "1\n00:00:01,000 --> 00:00:02,000\nhello\n \n2\n00:00:03,000 --> 00:00:04,000\nworld\n";
        assert_eq!(read(spaced).text, "hello\nworld");
        let old_mac = "WEBVTT\r\r00:00:01.000 --> 00:00:02.000\rhello\r\r00:00:03.000 --> 00:00:04.000\rworld\r";
        assert_eq!(read(old_mac).text, "hello\nworld");
    }

    #[test]
    fn rolling_automatic_captions_are_not_repeated() {
        let vtt = "WEBVTT\n\n00:00:00.000 --> 00:00:02.000\nhello everyone<00:00:01.000><c> and</c>\n\n00:00:02.000 --> 00:00:02.010\nhello everyone and\n\n00:00:02.010 --> 00:00:04.000\nhello everyone and\nwelcome back\n\n00:00:04.000 --> 00:00:06.000\nwelcome back\nto the show\n";
        let result = transcript(&track(true), vtt, 0);
        assert_eq!(result.text, "hello everyone and\nwelcome back\nto the show");
        assert!(result.automatic);
    }

    #[test]
    fn writes_srt_without_overlaps() {
        let data = "WEBVTT\n\n00:01.000 --> 00:04.000\nOne\n\n00:03.500 --> 01:00:05.250\nTwo\n";
        assert_eq!(
            to_srt(&every_segment(&track(false), data)),
            "1\n00:00:01,000 --> 00:00:03,500\nOne\n\n2\n00:00:03,500 --> 01:00:05,250\nTwo\n\n"
        );
        assert_eq!(to_srt(&[]), "");
    }

    #[test]
    fn real_repeats_are_kept() {
        let chorus = "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nla la la\n\n00:00:02.000 --> 00:00:03.000\nla la la\n\n00:00:04.000 --> 00:00:05.000\nNo.\n\n00:00:05.000 --> 00:00:06.000\nNo.\n";
        assert_eq!(read(chorus).segments.len(), 4);
        // Automatic captions with a pause between them are separate lines too.
        let paused =
            "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nno\n\n00:00:03.000 --> 00:00:04.000\nno\n";
        assert_eq!(transcript(&track(true), paused, 0).segments.len(), 2);
    }

    #[test]
    fn long_transcripts_come_in_pages() {
        let vtt: String = (0..400u64)
            .map(|n| {
                format!(
                    "00:{:02}:{:02}.000 --> 00:{:02}:{:02}.500\n{}{n}\n\n",
                    n / 60,
                    n % 60,
                    n / 60,
                    n % 60,
                    "word ".repeat(60)
                )
            })
            .collect();
        let first = read(&vtt);
        assert!(first.truncated && first.text.len() <= MAX_TRANSCRIPT_BYTES);
        let next = first.next_from_ms.unwrap();
        assert_eq!(next, first.segments.last().unwrap().start_ms + 1000);
        let second = transcript(&track(false), &vtt, next);
        assert_eq!(second.segments[0].start_ms, next);
        let mut from = 0;
        let mut pages = 0;
        let mut total = 0;
        loop {
            let page = transcript(&track(false), &vtt, from);
            total += page.segments.len();
            pages += 1;
            match page.next_from_ms {
                Some(next) => from = next,
                None => break,
            }
        }
        assert_eq!((total, pages > 1), (400, true));
    }

    #[test]
    fn segments_are_capped_per_page() {
        let vtt: String = (0..5000u64)
            .map(|n| {
                format!(
                    "00:00:{:02}.{:03} --> 00:00:{:02}.{:03}\n{}\n\n",
                    n / 1000,
                    n % 1000,
                    n / 1000,
                    n % 1000,
                    ["a", "b", "c"][n as usize % 3]
                )
            })
            .collect();
        let page = read(&vtt);
        assert_eq!(page.segments.len(), MAX_SEGMENTS);
        assert!(page.truncated);
    }

    #[test]
    fn one_huge_cue_is_cut_not_lost() {
        let vtt = format!(
            "00:00:01.000 --> 00:00:02.000\n{}\n\n00:00:03.000 --> 00:00:04.000\nafter\n",
            "é".repeat(MAX_TRANSCRIPT_BYTES)
        );
        let page = read(&vtt);
        assert_eq!(page.segments.len(), 1);
        assert!(page.text.len() <= MAX_TRANSCRIPT_BYTES && page.text.starts_with('é'));
        assert_eq!(read(&vtt).next_from_ms, Some(1001));
        assert_eq!(transcript(&track(false), &vtt, 1001).text, "after");
    }

    #[test]
    fn timestamps_are_bounded_and_digits_only() {
        assert_eq!(timestamp("100:00:01.000"), Some(360_001_000));
        assert_eq!(timestamp("01:02.5"), Some(62_500));
        for bad in [
            "99999999999999999:00:00.000",
            "18446744073709551:00",
            "+5:00.000",
            "1:2:3:4.000",
            "00:01.x",
            "",
        ] {
            assert_eq!(timestamp(bad), None, "{bad}");
        }
        let vtt = "WEBVTT\n\n99999999999999999:00:00.000 --> 00:00:02.000\nbad\n\n00:00:01.000 --> 00:00:02.000\nkept\n\nnot --> a time\ntext\n";
        assert_eq!(read(vtt).text, "kept");
    }

    #[test]
    fn markup_is_removed_and_text_kept() {
        assert_eq!(clean_line("if a < b then c"), "if a < b then c");
        assert_eq!(clean_line("a <3 b"), "a <3 b");
        assert_eq!(clean_line("<v.loud Bob>Hi</v> <i>there</i>"), "Hi there");
        assert_eq!(clean_line("tail <"), "tail <");
        assert_eq!(
            clean_line("it&#39;s &#x27;x&#X27; &#8217;y&rlm;&lrm;"),
            "it's 'x' \u{2019}y"
        );
        assert_eq!(
            clean_line("&amp;lt; &unknown; & alone &#0; &#xZZ;"),
            "&lt; &unknown; & alone &#0; &#xZZ;"
        );
        assert_eq!(clean_line("a&nbsp;&nbsp;b \u{200F}"), "a b");
    }
}
