//! Timed segments joined into chunks an agent can read, search and cite.

use pawket_core::Segment;
use serde::{Deserialize, Serialize};

/// A chunk this long ends at the next sentence end.
const LONG_ENOUGH_MS: u64 = 30_000;
/// A chunk ends before the segment that would take it past this.
const TOO_LONG_MS: u64 = 60_000;
/// When no sentence ends in the second half, an earlier end will do if the
/// chunk still has some length.
const WORTH_KEEPING_MS: u64 = 15_000;

/// About 30 to 60 seconds of what was said, and the pictures from then.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chunk {
    pub index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    /// Filenames of the key pictures taken during this chunk.
    pub frames: Vec<String>,
}

/// Join segments, which are in order of time, into chunks. Every segment is
/// in one chunk, whole. Each chunk starts later than the one before it, so a
/// start time is enough to continue from.
pub fn build(segments: &[Segment]) -> Vec<Chunk> {
    let mut chunks = Vec::new();
    let mut rest = segments;
    while let Some(length) = first_chunk(rest) {
        let (segments, later) = rest.split_at(length);
        rest = later;
        chunks.push(Chunk {
            index: chunks.len(),
            start_ms: segments[0].start_ms,
            end_ms: segments.iter().map(|s| s.end_ms).max().unwrap_or(0),
            text: segments
                .iter()
                .map(|s| s.text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            frames: Vec::new(),
        });
    }
    chunks
}

/// How many of these segments the first chunk takes. None when there are none.
fn first_chunk(segments: &[Segment]) -> Option<usize> {
    let start_ms = segments.first()?.start_ms;
    let mut end_ms = start_ms;
    // Where the chunk could end: after a sentence, or after any segment.
    let (mut sentence, mut any) = (None, None);
    for (index, segment) in segments.iter().enumerate() {
        end_ms = end_ms.max(segment.end_ms);
        let length_ms = end_ms - start_ms;
        if length_ms > TOO_LONG_MS {
            if let Some(end) = sentence.or(any) {
                return Some(end);
            }
        }
        let next = segments.get(index + 1);
        // Segments that start together stay together.
        if next.is_some_and(|next| next.start_ms <= segment.start_ms) {
            continue;
        }
        any = Some(index + 1);
        if ends_sentence(&segment.text) && length_ms >= WORTH_KEEPING_MS {
            // The first end past `LONG_ENOUGH_MS`, or the last before it.
            sentence = sentence.filter(|_| long_enough(segments, sentence)).or(any);
        }
    }
    // What is left fits in one chunk.
    Some(segments.len())
}

/// Whether the chunk that ends after `count` segments is long enough.
fn long_enough(segments: &[Segment], count: Option<usize>) -> bool {
    let ends = segments[..count.unwrap_or(0)].iter().map(|s| s.end_ms);
    ends.max()
        .is_some_and(|end| end - segments[0].start_ms >= LONG_ENOUGH_MS)
}

/// Whether the text closes a sentence, before any quote or bracket.
fn ends_sentence(text: &str) -> bool {
    text.trim_end()
        .trim_end_matches(['"', '\'', '”', '’', '»', ')', ']', '」', '』'])
        .ends_with(['.', '!', '?', '…', '。', '！', '？', '।', '؟'])
}

/// Give each picture, a filename and its time, to the chunk under way then,
/// or to the first chunk when nothing had been said yet.
pub fn place_frames<'a>(chunks: &mut [Chunk], frames: impl Iterator<Item = (&'a str, u64)>) {
    for (filename, at_ms) in frames {
        let started = chunks.partition_point(|chunk| chunk.start_ms <= at_ms);
        if let Some(chunk) = chunks.get_mut(started.saturating_sub(1)) {
            chunk.frames.push(filename.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(start_s: u64, end_s: u64, text: &str) -> Segment {
        Segment {
            start_ms: start_s * 1000,
            end_ms: end_s * 1000,
            text: text.into(),
        }
    }

    fn times(chunks: &[Chunk]) -> Vec<(u64, u64)> {
        chunks
            .iter()
            .map(|chunk| (chunk.start_ms / 1000, chunk.end_ms / 1000))
            .collect()
    }

    #[test]
    fn chunks_end_at_the_first_sentence_end_past_half_a_minute() {
        // A sentence of 12 s, three segments each, for two minutes.
        let segments: Vec<Segment> = (0..30)
            .map(|n| {
                let end = if n % 3 == 2 { "end.\u{201d}" } else { "word" };
                segment(n * 4, n * 4 + 4, end)
            })
            .collect();
        let chunks = build(&segments);
        // The last 48 s fit in one chunk, so no scrap is left over.
        assert_eq!(times(&chunks), [(0, 36), (36, 72), (72, 120)]);
        assert_eq!(chunks[1].index, 1);
    }

    #[test]
    fn a_long_sentence_ends_the_chunk_at_the_sentence_before_it() {
        let mut segments = vec![segment(0, 10, "One."), segment(10, 22, "Two.")];
        segments.extend((0..12).map(|n| segment(22 + n * 5, 27 + n * 5, "on and on")));
        assert_eq!(times(&build(&segments)), [(0, 22), (22, 82)]);
    }

    #[test]
    fn without_punctuation_chunks_end_at_a_minute() {
        let segments: Vec<Segment> = (0..40)
            .map(|n| segment(n * 4, n * 4 + 4, "words"))
            .collect();
        assert_eq!(times(&build(&segments)), [(0, 60), (60, 120), (120, 160)]);
    }

    #[test]
    fn long_segments_gaps_and_shared_starts_are_never_split() {
        let segments = [
            segment(0, 200, "one very long segment"),
            segment(200, 203, "after it."),
            segment(900, 903, "after a silence"),
            segment(960, 963, "first voice."),
            segment(960, 965, "second voice."),
        ];
        let chunks = build(&segments);
        assert_eq!(
            times(&chunks),
            [(0, 200), (200, 203), (900, 903), (960, 965)]
        );
        assert_eq!(chunks[3].text, "first voice. second voice.");
        // All at once, as in lyrics without times: one chunk.
        let together = vec![segment(0, 0, "la."); 500];
        assert_eq!(build(&together).len(), 1);
        assert_eq!(build(&[]), []);
    }

    /// Whatever the timing and punctuation: every text once, in order, and
    /// starts that only go up.
    #[test]
    fn every_segment_is_in_the_chunks_once_and_in_order() {
        let mut seed = 7u64;
        let mut random = |below: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % below
        };
        for round in 0..300 {
            let mut start_ms = 0;
            let segments: Vec<Segment> = (0..random(120))
                .map(|n| {
                    start_ms += [0, 900, 4_000, 45_000][random(4) as usize];
                    let stop = if random(3) == 0 { "." } else { "" };
                    Segment {
                        start_ms,
                        end_ms: start_ms + random(9_000),
                        text: format!("s{n}{stop}"),
                    }
                })
                .collect();
            let chunks = build(&segments);
            let all: Vec<&str> = segments.iter().map(|s| s.text.as_str()).collect();
            let read: Vec<&str> = chunks.iter().flat_map(|c| c.text.split(' ')).collect();
            assert_eq!(read, all, "round {round}");
            assert!(chunks.windows(2).all(|c| c[0].start_ms < c[1].start_ms));
        }
    }

    #[test]
    fn a_picture_goes_with_what_is_being_said() {
        let mut chunks = build(&[
            segment(5, 40, "One."),
            segment(40, 80, "Two."),
            segment(300, 340, "Three."),
        ]);
        let frames = [
            ("a", 0),
            ("b", 39_999),
            ("c", 40_000),
            ("d", 200_000),
            ("e", 999_000),
        ];
        place_frames(&mut chunks, frames.into_iter());
        let placed: Vec<_> = chunks.iter().map(|chunk| chunk.frames.join("")).collect();
        assert_eq!(placed, ["ab", "cd", "e"]);
        place_frames(&mut [], frames.into_iter());
    }
}
