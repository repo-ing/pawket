//! Checks a saved file really is media before Pawket keeps it.
//!
//! A server's `Content-Type` and yt-dlp's exit status both say what a file
//! should be, not what arrived. Sites that refuse a visitor sometimes answer
//! with an error page or filler bytes under a media label, and without this
//! check Pawket would report that as a successful save. The first bytes of
//! every container Pawket saves without converting are recognisable.

use crate::{PawketError, Result};
use std::path::Path;
use tokio::io::AsyncReadExt;

/// Enough of a file's start to recognise every container below.
const HEAD_BYTES: usize = 16;
/// MPEG transport stream packets are this long and each starts with 0x47.
const TS_PACKET: usize = 188;

/// MP4 and QuickTime files start with a box: a 4-byte size, then its type.
const MP4_BOXES: [&[u8; 4]; 6] = [b"ftyp", b"moov", b"mdat", b"free", b"skip", b"wide"];

/// Fail with `NotMedia` unless the file at `path` starts like media.
pub(crate) async fn require_media(path: &Path) -> Result<()> {
    let mut file = tokio::fs::File::open(path).await?;
    let mut head = Vec::with_capacity(TS_PACKET + 1);
    (&mut file)
        .take((TS_PACKET + 1) as u64)
        .read_to_end(&mut head)
        .await?;
    if looks_like_media(&head) {
        Ok(())
    } else {
        Err(PawketError::NotMedia)
    }
}

/// The file extension of a JPEG, PNG, GIF or WebP image, from its first bytes.
pub(crate) fn image_extension(head: &[u8]) -> Option<&'static str> {
    let at = |offset: usize, magic: &[u8]| head.get(offset..offset + magic.len()) == Some(magic);
    if at(0, &[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if at(0, b"\x89PNG") {
        Some("png")
    } else if at(0, b"GIF8") {
        Some("gif")
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        Some("webp")
    } else {
        None
    }
}

/// Whether `head`, the start of a file, matches a known media container.
pub(crate) fn looks_like_media(head: &[u8]) -> bool {
    let start = &head[..head.len().min(HEAD_BYTES)];
    let at = |offset: usize, magic: &[u8]| start.get(offset..offset + magic.len()) == Some(magic);
    let riff = at(0, b"RIFF") && (at(8, b"WAVE") || at(8, b"AVI ") || at(8, b"WEBP"));
    let aiff = at(0, b"FORM") && (at(8, b"AIFF") || at(8, b"AIFC"));
    let mpeg_audio = start.len() >= 2 && start[0] == 0xFF && start[1] & 0xE0 == 0xE0;
    let transport = head.len() > TS_PACKET && head[0] == 0x47 && head[TS_PACKET] == 0x47;
    MP4_BOXES.iter().any(|kind| at(4, *kind))
        || at(0, &[0x1A, 0x45, 0xDF, 0xA3]) // Matroska and WebM
        || at(0, b"ID3") // MP3 with tags
        || mpeg_audio // MP3 and AAC frames
        || at(0, b"OggS")
        || at(0, b"fLaC")
        || riff
        || aiff
        || at(0, b"caff")
        || at(0, b"FLV")
        || transport
        || at(0, &[0x00, 0x00, 0x01, 0xBA]) // MPEG program stream
        || at(0, &[0x30, 0x26, 0xB2, 0x75]) // ASF: WMV and WMA
        || at(0, b"#!AMR")
        || at(0, b"GIF8")
        || at(0, &[0xFF, 0xD8, 0xFF]) // JPEG
        || at(0, b"\x89PNG")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn padded(start: &[u8]) -> Vec<u8> {
        let mut bytes = start.to_vec();
        bytes.resize(64, 0);
        bytes
    }

    #[test]
    fn recognises_the_containers_pawket_saves() {
        let samples: [&[u8]; 20] = [
            b"\x00\x00\x00\x20ftypisom",
            b"\x00\x00\x00\x18ftypM4A ",
            b"\x00\x00\x6b\x50moov",
            b"\x1a\x45\xdf\xa3\x9f\x42\x86\x81",
            b"ID3\x04\x00",
            b"\xff\xfb\x90\x64",
            b"\xff\xf1\x50\x80",
            b"OggS\x00\x02",
            b"fLaC\x00\x00",
            b"RIFF\x24\x08\x00\x00WAVEfmt ",
            b"RIFF\x24\x08\x00\x00WEBPVP8 ",
            b"RIFF\x24\x08\x00\x00AVI LIST",
            b"FORM\x00\x00\x10\x00AIFF",
            b"caff\x00\x01",
            b"FLV\x01\x05",
            b"\x00\x00\x01\xba\x44",
            b"\x30\x26\xb2\x75\x8e\x66\xcf\x11",
            b"GIF89a",
            b"\xff\xd8\xff\xe0",
            b"\x89PNG\r\n\x1a\n",
        ];
        for sample in samples {
            assert!(looks_like_media(&padded(sample)), "{sample:?}");
        }
        let mut transport = vec![0u8; TS_PACKET * 2];
        transport[0] = 0x47;
        transport[TS_PACKET] = 0x47;
        assert!(looks_like_media(&transport));
    }

    #[test]
    fn rejects_filler_error_pages_and_scraps() {
        let samples: [&[u8]; 8] = [
            b"BBBBBBBBBBBBBBBBBBBB",
            b"<!DOCTYPE html><html>",
            b"<html><head><title>403",
            b"{\"error\":\"blocked\"}",
            b"Access Denied",
            b"#EXTM3U\n#EXT-X-VERSION:3",
            b"RIFF\x24\x08\x00\x00TEXT",
            b"",
        ];
        for sample in samples {
            assert!(!looks_like_media(sample), "{sample:?}");
        }
        // A single 0x47 is not a transport stream; the next packet must agree.
        assert!(!looks_like_media(&padded(b"GET / HTTP/1.1")));
    }

    #[test]
    fn names_image_types_and_nothing_else() {
        assert_eq!(image_extension(b"\xff\xd8\xff\xe0rest"), Some("jpg"));
        assert_eq!(image_extension(b"\x89PNG\r\n"), Some("png"));
        assert_eq!(image_extension(b"GIF89a"), Some("gif"));
        assert_eq!(
            image_extension(b"RIFF\x00\x00\x00\x00WEBPVP8 "),
            Some("webp")
        );
        assert_eq!(image_extension(b"RIFF\x00\x00\x00\x00WAVEfmt "), None);
        assert_eq!(image_extension(b"<html>"), None);
    }

    #[tokio::test]
    async fn a_saved_file_must_start_like_media() {
        let directory = tempfile::tempdir().unwrap();
        let page = directory.path().join("video.mp4");
        tokio::fs::write(&page, b"BBBBBBBBBBBBBBBBBBBB")
            .await
            .unwrap();
        assert!(matches!(
            require_media(&page).await,
            Err(PawketError::NotMedia)
        ));
        let video = directory.path().join("real.mp4");
        tokio::fs::write(&video, padded(b"\x00\x00\x00\x20ftypisom"))
            .await
            .unwrap();
        assert!(require_media(&video).await.is_ok());
    }
}
