//! Finding the link in text that arrives from outside the page: a drop, a
//! paste, a share sheet or the desktop app. Pure rules, tested natively.

/// Longest link taken from outside text.
const MAX_LINK_CHARS: usize = 2_048;
/// Characters that end a sentence rather than a link: "see https://x.com/a."
const TRAILING: &[char] = &[
    '.', ',', ';', ':', '!', '?', '\'', '"', ')', ']', '}', '>', '»', '”', '’',
];

/// The first web link in `text`. Handles a bare link, a link inside a
/// sentence ("Look: https://…"), and a `text/uri-list`, whose `#` lines are
/// comments. Returns `None` when there is no link.
pub fn link_in(text: &str) -> Option<String> {
    text.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .flat_map(str::split_whitespace)
        .find_map(link_from_word)
}

fn link_from_word(word: &str) -> Option<String> {
    let start = ["https://", "http://"]
        .iter()
        .filter_map(|scheme| find_ignoring_case(word, scheme))
        .min()?;
    let link = word[start..].trim_end_matches(TRAILING);
    // A closing bracket that belongs to the link, as in Wikipedia's
    // https://en.wikipedia.org/wiki/Paw_(disambiguation), is kept.
    let link = restore_balanced(&word[start..], link);
    let host_present = link
        .split("://")
        .nth(1)
        .is_some_and(|rest| !rest.is_empty());
    (host_present && link.chars().count() <= MAX_LINK_CHARS).then(|| link.to_string())
}

fn find_ignoring_case(word: &str, needle: &str) -> Option<usize> {
    word.to_ascii_lowercase().find(needle)
}

/// Put back a trimmed `)` when the link opened one.
fn restore_balanced<'a>(whole: &'a str, trimmed: &'a str) -> &'a str {
    let opened = trimmed.matches('(').count();
    let closed = trimmed.matches(')').count();
    let next_is_close = whole[trimmed.len()..].starts_with(')');
    if opened > closed && next_is_close {
        &whole[..trimmed.len() + 1]
    } else {
        trimmed
    }
}

/// What a share sheet sent: some send the link as `url`, others put it in
/// `text` with a message around it, and a few only in `title`.
pub fn shared_link(url: &str, text: &str, title: &str) -> Option<String> {
    [url, text, title].into_iter().find_map(link_in)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_bare_link() {
        assert_eq!(
            link_in("https://x.com/a/status/1").as_deref(),
            Some("https://x.com/a/status/1")
        );
        assert_eq!(
            link_in("  http://example.com/v.mp4\n").as_deref(),
            Some("http://example.com/v.mp4")
        );
    }

    #[test]
    fn finds_a_link_inside_a_sentence() {
        let text = "Look at this: https://www.youtube.com/watch?v=jNQXAC9IVRw. So good!";
        assert_eq!(
            link_in(text).as_deref(),
            Some("https://www.youtube.com/watch?v=jNQXAC9IVRw")
        );
        assert_eq!(
            link_in("(https://example.com/a)").as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(
            link_in("“https://example.com/a”").as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(
            link_in("see:https://example.com/a,").as_deref(),
            Some("https://example.com/a")
        );
    }

    #[test]
    fn keeps_brackets_that_belong_to_the_link() {
        let text = "https://en.wikipedia.org/wiki/Paw_(disambiguation)";
        assert_eq!(link_in(text).as_deref(), Some(text));
        let quoted = "(https://en.wikipedia.org/wiki/Paw_(disambiguation))";
        assert_eq!(link_in(quoted).as_deref(), Some(text));
    }

    #[test]
    fn reads_a_uri_list_and_skips_comments() {
        let list =
            "# from the address bar\r\nhttps://example.com/one\r\nhttps://example.com/two\r\n";
        assert_eq!(link_in(list).as_deref(), Some("https://example.com/one"));
        assert_eq!(link_in("# https://example.com/comment-only"), None);
    }

    #[test]
    fn ignores_text_without_a_web_link() {
        for text in [
            "",
            "just words",
            "ftp://example.com/a",
            "javascript:alert(1)",
            "https://",
            "https://.",
            "file:///etc/passwd",
        ] {
            assert_eq!(link_in(text), None, "{text}");
        }
        let long = format!("https://example.com/{}", "a".repeat(MAX_LINK_CHARS));
        assert_eq!(link_in(&long), None);
    }

    #[test]
    fn matches_the_scheme_in_any_case() {
        assert_eq!(
            link_in("HTTPS://Example.com/A").as_deref(),
            Some("HTTPS://Example.com/A")
        );
    }

    #[test]
    fn a_share_takes_the_link_from_wherever_it_was_put() {
        assert_eq!(
            shared_link("https://a.com/x", "", "").as_deref(),
            Some("https://a.com/x")
        );
        assert_eq!(
            shared_link("", "Watch https://b.com/y now", "Title").as_deref(),
            Some("https://b.com/y")
        );
        assert_eq!(
            shared_link("", "", "https://c.com/z").as_deref(),
            Some("https://c.com/z")
        );
        assert_eq!(shared_link("not a link", "", ""), None);
    }
}
