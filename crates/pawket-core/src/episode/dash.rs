//! Restricted, static DASH. Only explicit VOD resources are resolved. No
//! general-purpose MPD player, entity resolver or external clock is involved.

use super::*;
use roxmltree::{Document, Node, ParsingOptions};

type Element<'a> = Node<'a, 'a>;
fn only<'a>(n: Element<'a>, tag: &str) -> Result<Option<Element<'a>>> {
    let mut children = n.children().filter(|c| c.has_tag_name(tag));
    let first = children.next();
    if children.next().is_some() {
        return Err(Error::Unsupported);
    }
    Ok(first)
}
fn number(value: Option<&str>, fallback: u64) -> Result<u64> {
    value
        .map(|v| v.parse::<u64>().map_err(|_| Error::Unsupported))
        .unwrap_or(Ok(fallback))
}
fn duration(raw: &str) -> Result<f64> {
    let mut rest = raw.strip_prefix("PT").ok_or(Error::Unsupported)?;
    let mut seconds = 0.;
    for (unit, factor) in [('H', 3600.), ('M', 60.), ('S', 1.)] {
        if let Some((head, tail)) = rest.split_once(unit) {
            if !head.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                return Err(Error::Unsupported);
            }
            seconds += head.parse::<f64>().map_err(|_| Error::Unsupported)? * factor;
            rest = tail;
        }
    }
    if !rest.is_empty() || raw == "PT" {
        return Err(Error::Unsupported);
    }
    if !seconds.is_finite() || seconds > MAX_SECONDS {
        return Err(Error::Limit);
    }
    Ok(seconds)
}
fn span(text: Option<&str>) -> Result<Option<(u64, u64)>> {
    let Some(text) = text else { return Ok(None) };
    let (a, b) = text.split_once('-').ok_or(Error::Unsupported)?;
    let (a, b) = (number(Some(a), 0)?, number(Some(b), 0)?);
    if b < a || b >= MAX_BYTES {
        return Err(Error::Limit);
    }
    Ok(Some((a, b)))
}

// This importer assembles complete, continuous tracks. It does not insert
// silence, crop preroll or stretch time. Keep the source ticks for $Time$
// expansion and require the selected presentation to start at its offset.
fn intervals(
    timeline: Element<'_>,
    scale: u64,
    offset: u64,
    length: f64,
) -> Result<Vec<(u64, u64)>> {
    if scale == 0 || scale > 1_000_000_000 {
        return Err(Error::Limit);
    }
    let ticks = (length * scale as f64).round().max(1.) as u64;
    let end = offset.checked_add(ticks).ok_or(Error::Limit)?;
    let mut entries = timeline
        .children()
        .filter(|n| n.has_tag_name("S"))
        .peekable();
    let mut spans = Vec::new();
    let mut t = offset;
    while let Some(s) = entries.next() {
        let at = number(s.attribute("t"), if spans.is_empty() { 0 } else { t })?;
        if at != t {
            return Err(Error::Timing);
        }
        let d = number(s.attribute("d"), 0)?;
        if d == 0 || d as f64 / scale as f64 > MAX_SECONDS {
            return Err(Error::Unsupported);
        }
        let count = match s.attribute("r") {
            Some("-1") => {
                let next = match entries.peek() {
                    Some(node) => number(Some(node.attribute("t").ok_or(Error::Unsupported)?), 0)?,
                    None => end,
                };
                next.checked_sub(t)
                    .filter(|n| *n > 0)
                    .ok_or(Error::Unsupported)?
                    .div_ceil(d)
            }
            raw => number(raw, 0)?.checked_add(1).ok_or(Error::Limit)?,
        };
        if count > (MAX_SEGMENTS - spans.len()) as u64 {
            return Err(Error::Limit);
        }
        for _ in 0..count {
            spans.push((t, d));
            t = t.checked_add(d).ok_or(Error::Limit)?;
        }
    }
    if spans.is_empty() {
        return Err(Error::Unsupported);
    }
    if !same_duration((t - offset) as f64 / scale as f64, length) {
        return Err(Error::Timing);
    }
    Ok(spans)
}

struct Choice<'a> {
    nodes: [Element<'a>; 4],
    role: Role,
    lang: String,
    codecs: String,
    height: Option<u32>,
    bandwidth: u64,
    main: bool,
}

impl<'a> Choice<'a> {
    fn read(nodes: [Element<'a>; 4]) -> Result<Option<Self>> {
        let attr = |key: &str| nodes.iter().rev().find_map(|n| n.attribute(key));
        let mime = attr("mimeType").unwrap_or("");
        let kind = attr("contentType").unwrap_or_else(|| mime.split('/').next().unwrap_or(""));
        let codecs = attr("codecs").unwrap_or("").to_ascii_lowercase();
        let role = match kind {
            "video" => Role::Video,
            "audio" => Role::Audio,
            "text" | "subtitle" => Role::Subtitle,
            _ if codecs.starts_with("wvtt") => Role::Subtitle,
            _ => return Ok(None),
        };
        let lang = language(
            attr("lang")
                .or_else(|| nodes[2].attribute(("http://www.w3.org/XML/1998/namespace", "lang"))),
        );
        let height = attr("height")
            .map(|s| s.parse::<u32>().map_err(|_| Error::Unsupported))
            .transpose()?;
        let bandwidth = number(attr("bandwidth"), 0)?;
        let main = nodes[2]
            .children()
            .any(|n| n.has_tag_name("Role") && n.attribute("value") == Some("main"));
        Ok(Some(Self {
            nodes,
            role,
            lang,
            codecs,
            height,
            bandwidth,
            main,
        }))
    }

    fn supported(&self) -> bool {
        match self.role {
            Role::Video => supported_video(&self.codecs),
            Role::Audio => {
                self.codecs.is_empty()
                    || ["opus", "mp4a", "aac", "ac-3", "ec-3", "vorbis", "flac"]
                        .iter()
                        .any(|c| self.codecs.starts_with(c))
            }
            Role::Subtitle => {
                self.codecs.is_empty() || self.codecs.starts_with("wvtt") || self.codecs == "webvtt"
            }
        }
    }

    fn expand(&self, template: &str, num: u64, time: u64) -> Result<String> {
        if template.len() > 2048 {
            return Err(Error::Limit);
        }
        let mut out = String::new();
        let mut parts = template.split('$');
        out.push_str(parts.next().unwrap_or_default());
        while let Some(field) = parts.next() {
            match field {
                "" => out.push('$'),
                "RepresentationID" => {
                    let id = self.nodes[3].attribute("id").ok_or(Error::Unsupported)?;
                    if id.len() > 128
                        || !id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
                    {
                        return Err(Error::Unsupported);
                    }
                    out.push_str(id);
                }
                _ => {
                    let (field, width) = if let Some((name, width)) = field.split_once('%') {
                        let width = width
                            .strip_prefix('0')
                            .and_then(|s| s.strip_suffix('d'))
                            .ok_or(Error::Unsupported)?;
                        let width = number(Some(width), 0)?;
                        if !(1..=20).contains(&width) {
                            return Err(Error::Limit);
                        }
                        (name, width as usize)
                    } else {
                        (field, 0)
                    };
                    let v = match field {
                        "Time" => time,
                        "Number" => num,
                        "Bandwidth" => self.bandwidth,
                        _ => return Err(Error::Unsupported),
                    };
                    out.push_str(&format!("{v:0width$}"));
                }
            }
            out.push_str(parts.next().ok_or(Error::Unsupported)?);
            if out.len() > 2048 {
                return Err(Error::Limit);
            }
        }
        Ok(out)
    }

    fn resolve(&self, src: &Source, length: f64) -> Result<Track> {
        let mut base = src.url.clone();
        let mut templates = vec![];
        let mut list = None;
        for n in self.nodes {
            if let Some(u) = only(n, "BaseURL")? {
                let u = u.text().ok_or(Error::Unsupported)?.trim();
                if u.is_empty() || u.len() > 2048 || u.contains(['?', '#', '\\', '@']) {
                    return Err(Error::Blocked);
                }
                base = base.join(u).map_err(|_| Error::Blocked)?;
                // A directory need not itself be a media file.
                if src.remote() {
                    src.check(&base)?
                } else if base.scheme() != "file" || base.host().is_some() {
                    return Err(Error::Blocked);
                }
            }
            if let Some(t) = only(n, "SegmentTemplate")? {
                templates.push(t)
            }
            if let Some(l) = only(n, "SegmentList")? {
                list = Some(l)
            }
            if only(n, "SegmentBase")?.is_some() {
                return Err(Error::Unsupported);
            }
        }
        let mut pieces = Vec::new();
        let mut push = |path: Option<&str>, range: Option<&str>, seconds: f64| -> Result<()> {
            if pieces.len() >= MAX_SEGMENTS {
                return Err(Error::Limit);
            }
            let url = if let Some(p) = path {
                src.join(&base, p)?
            } else {
                src.check(&base)?;
                base.clone()
            };
            if url == src.url {
                return Err(Error::Unsupported);
            }
            pieces.push(Piece {
                url,
                range: span(range)?,
                seconds,
                run: 0,
            });
            Ok(())
        };
        if let Some(l) = list {
            if !templates.is_empty() {
                return Err(Error::Unsupported);
            }
            if let Some(i) = only(l, "Initialization")? {
                push(i.attribute("sourceURL"), i.attribute("range"), 0.)?
            }
            let mut segs = l
                .children()
                .filter(|n| n.has_tag_name("SegmentURL"))
                .peekable();
            if segs.peek().is_none() {
                return Err(Error::Unsupported);
            }
            let scale = number(l.attribute("timescale"), 1)?;
            let offset = number(l.attribute("presentationTimeOffset"), 0)?;
            let count = segs.clone().count();
            let durations = if let Some(timeline) = only(l, "SegmentTimeline")? {
                let spans = intervals(timeline, scale, offset, length)?;
                if spans.len() != count {
                    return Err(Error::Timing);
                }
                spans
                    .into_iter()
                    .map(|(_, d)| d as f64 / scale as f64)
                    .collect::<Vec<_>>()
            } else {
                if offset != 0 {
                    return Err(Error::Timing);
                }
                vec![length / count as f64; count]
            };
            for (s, seconds) in segs.zip(durations) {
                push(s.attribute("media"), s.attribute("mediaRange"), seconds)?
            }
        } else if !templates.is_empty() {
            let attr = |key: &str| templates.iter().rev().find_map(|t| t.attribute(key));
            let scale = number(attr("timescale"), 1)?;
            if scale == 0 || scale > 1_000_000_000 {
                return Err(Error::Limit);
            }
            let ticks = (length * scale as f64).round().max(1.) as u64;
            let offset = number(attr("presentationTimeOffset"), 0)?;
            let mut num = number(attr("startNumber"), 1)?;
            let path = attr("media").ok_or(Error::Unsupported)?;
            if let Some(pattern) = attr("initialization") {
                push(Some(&self.expand(pattern, num, 0)?), None, 0.)?;
            }
            let mut segment = |time: u64, d: u64| -> Result<()> {
                push(
                    Some(&self.expand(path, num, time)?),
                    None,
                    d as f64 / scale as f64,
                )?;
                num = num.checked_add(1).ok_or(Error::Limit)?;
                Ok(())
            };
            let mut timeline = None;
            for t in templates.iter().rev() {
                timeline = only(*t, "SegmentTimeline")?;
                if timeline.is_some() {
                    break;
                }
            }
            if let Some(timeline) = timeline {
                for (time, d) in intervals(timeline, scale, offset, length)? {
                    segment(time, d)?;
                }
            } else {
                if offset != 0 {
                    return Err(Error::Timing);
                }
                let d = number(attr("duration"), 0)?;
                if d == 0 {
                    return Err(Error::Unsupported);
                }
                let count = ticks.div_ceil(d);
                if count > MAX_SEGMENTS as u64 {
                    return Err(Error::Limit);
                }
                for i in 0..count {
                    segment(i * d, d.min(ticks - i * d))?
                }
            }
        } else {
            push(None, None, length)?
        }
        if pieces.iter().map(|p| p.seconds).sum::<f64>() > MAX_SECONDS + 1. {
            return Err(Error::Limit);
        }
        Ok(Track {
            role: self.role,
            pieces,
            language: Some(self.lang.clone()),
        })
    }
}

pub(super) fn parse(src: &Source, q: &Request, text: &str) -> Result<Presentation> {
    let doc = Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 65_536,
            ..Default::default()
        },
    )
    .map_err(|_| Error::Unsupported)?;
    let mpd = doc.root_element();
    if !mpd.has_tag_name("MPD") {
        return Err(Error::Unsupported);
    }
    if mpd.attribute("type").unwrap_or("static") != "static" {
        return Err(Error::Live);
    }
    for n in mpd.descendants().filter(Node::is_element) {
        if matches!(
            n.tag_name().name(),
            "ContentProtection" | "pssh" | "pro" | "Laurl" | "Protection"
        ) || n.attributes().any(|a| {
            matches!(a.name(), "default_KID" | "schemeIdUri")
                && (a.name() == "default_KID" || a.value().contains("mp4protection"))
        }) {
            return Err(Error::Protected);
        }
        if n.attributes().any(|a| a.name() == "href") {
            return Err(Error::Blocked);
        }
    }
    let period = only(mpd, "Period")?.ok_or(Error::Unsupported)?;
    if period
        .attribute("start")
        .map(duration)
        .transpose()?
        .is_some_and(|t| t != 0.)
    {
        return Err(Error::Timing);
    }
    let length = duration(
        period
            .attribute("duration")
            .or_else(|| mpd.attribute("mediaPresentationDuration"))
            .ok_or(Error::Unsupported)?,
    )?;
    if length <= 0. {
        return Err(Error::Unsupported);
    }
    if let Some(declared) = mpd.attribute("mediaPresentationDuration") {
        if !same_duration(length, duration(declared)?) {
            return Err(Error::Timing);
        }
    }
    let mut p = Presentation::default();
    let mut choices = vec![];
    for set in period
        .children()
        .filter(|n| n.has_tag_name("AdaptationSet"))
    {
        for rep in set.children().filter(|n| n.has_tag_name("Representation")) {
            if let Some(c) = Choice::read([mpd, period, set, rep])? {
                if choices.len() >= 512 {
                    return Err(Error::Limit);
                }
                p.tracks.codecs(&c.codecs);
                match c.role {
                    Role::Video => p.tracks.heights.extend(c.height),
                    Role::Audio => p.tracks.audio.push(c.lang.clone()),
                    Role::Subtitle => p.tracks.subtitles.push(c.lang.clone()),
                }
                choices.push(c);
            }
        }
    }
    let video = choices
        .iter()
        .filter(|v| v.role == Role::Video && v.supported() && height_allowed(v.height, q))
        .max_by_key(|v| (v.height, v.codecs.starts_with("avc"), v.bandwidth))
        .ok_or(Error::Selection)?;
    p.fallback = choices
        .iter()
        .any(|v| v.role == Role::Video && v.height > video.height && height_allowed(v.height, q));
    p.streams.push(video.resolve(src, length)?);
    for (role, lang) in [
        (Role::Audio, q.audio.as_deref()),
        (Role::Subtitle, q.subtitle.as_deref()),
    ] {
        if role == Role::Subtitle && lang.is_none() {
            continue;
        }
        let matches = choices.iter().filter(|v| {
            v.role == role && v.supported() && lang.is_none_or(|l| same_language(l, &v.lang))
        });
        if let Some(item) = matches.max_by_key(|v| {
            (
                lang.is_some_and(|l| v.lang.eq_ignore_ascii_case(l)),
                v.main,
                v.bandwidth,
            )
        }) {
            p.streams.push(item.resolve(src, length)?)
        } else if lang.is_some() || choices.iter().any(|v| v.role == role) {
            return Err(Error::Selection);
        }
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read(xml: &str) -> Result<Presentation> {
        let src = Source::open("https://example.com/film.mpd")?;
        let q = serde_json::from_str(r#"{"source":"ignored","action":"inspect"}"#).unwrap();
        parse(&src, &q, xml)
    }
    #[test]
    fn preserve_offset_clock_and_refuse_unmapped_starts_gaps_and_tails() {
        let xml = r#"<MPD mediaPresentationDuration="PT4S"><Period start="PT0S">
          <AdaptationSet contentType="video"><Representation id="v">
          <SegmentTemplate timescale="10" presentationTimeOffset="30" media="v-$Time$.m4s">
            <SegmentTimeline><S t="30" d="20"/><S t="50" d="20"/></SegmentTimeline>
          </SegmentTemplate>
          </Representation></AdaptationSet></Period></MPD>"#;
        let p = read(xml).unwrap();
        assert_eq!(p.streams[0].pieces[1].url.path(), "/v-50.m4s");
        assert_eq!(p.streams[0].seconds(), 4.);
        for invalid in [
            xml.replace("presentationTimeOffset=\"30\"", ""),
            xml.replace("t=\"50\"", "t=\"49\""),
            xml.replace("t=\"50\"", "t=\"51\""),
            xml.replace("PT4S", "PT7S"),
            xml.replace("PT0S", "PT3S"),
        ] {
            assert_eq!(read(&invalid).unwrap_err(), Error::Timing);
        }
        let list = xml.replace("SegmentTemplate", "SegmentList").replace(
            "</SegmentList>",
            r#"<SegmentURL media="a.m4s"/><SegmentURL media="b.m4s"/></SegmentList>"#,
        );
        assert_eq!(read(&list).unwrap().streams[0].seconds(), 4.);
        assert_eq!(
            read(&list.replace(r#"<SegmentURL media="b.m4s"/>"#, "")).unwrap_err(),
            Error::Timing
        );
        assert_eq!(
            read(&list.replace("t=\"30\"", "t=\"31\"")).unwrap_err(),
            Error::Timing
        );
    }

    #[test]
    fn timeline_expansion_and_codec_fallback() {
        let xml = r#"<MPD mediaPresentationDuration="PT4S"><Period><AdaptationSet contentType="video">
          <SegmentTemplate timescale="2" media="$RepresentationID$/$Number%05d$-$Time$.m4s" initialization="init.mp4">
            <SegmentTimeline><S d="2" r="-1"/><S t="6" d="2"/></SegmentTimeline>
          </SegmentTemplate>
          <Representation id="1" height="720" codecs="avc1.64001f"/>
          <Representation id="2" height="1080" codecs="unknown"/>
        </AdaptationSet></Period></MPD>"#;
        let p = read(xml).unwrap();
        assert!(p.fallback);
        let parts = &p.streams[0].pieces;
        assert_eq!(parts.len(), 5);
        assert_eq!(parts[3].url.path(), "/1/00003-4.m4s");
        assert_eq!(
            read(&xml.replace("r=\"-1\"", "r=\"9999999999\"")).unwrap_err(),
            Error::Limit
        );
        assert_eq!(
            read(&xml.replace("init.mp4", "//foreign.com/x.mp4")).unwrap_err(),
            Error::Blocked
        );
        assert_eq!(
            read(&xml.replace("<Period>", "<Period><ContentProtection/>")).unwrap_err(),
            Error::Protected
        );
        assert_eq!(
            read(&xml.replace("<MPD ", "<MPD type=\"dynamic\" ")).unwrap_err(),
            Error::Live
        );
    }
}
