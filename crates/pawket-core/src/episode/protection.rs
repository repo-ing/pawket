//! Fail closed on protected container metadata without opening any media keys.
//! Metadata walks are bounded by file size, record count and tree depth.

use super::*;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};

/// Reject CENC markers before decoding. Skip media payloads so a coincidental
/// byte pattern in compressed picture data is never a protection decision.
pub(super) fn check_atoms(file: &mut (impl Read + Seek), size: u64) -> Result<()> {
    let mut offset = 0;
    let mut remaining = 64 * 1024 * 1024u64;
    let mut count = 0usize;
    while offset < size {
        file.seek(SeekFrom::Start(offset))?;
        let mut header = [0u8; 8];
        file.read_exact(&mut header)
            .map_err(|_| Error::Unsupported)?;
        let kind = &header[4..];
        let (len, h) = match u32::from_be_bytes(header[..4].try_into().unwrap()) {
            0 => (size - offset, 8),
            1 => {
                let mut n = [0u8; 8];
                file.read_exact(&mut n).map_err(|_| Error::Unsupported)?;
                (u64::from_be_bytes(n), 16)
            }
            n => (n as u64, 8),
        };
        count += 1;
        if len < h || len > size - offset {
            return Err(Error::Unsupported);
        }
        if count > 65_536 {
            return Err(Error::Limit);
        }
        if matches!(kind, b"pssh" | b"senc" | b"encv" | b"enca" | b"tenc") {
            return Err(Error::Protected);
        }
        if matches!(kind, b"moov" | b"moof") {
            let bytes = len - h;
            remaining = remaining.checked_sub(bytes).ok_or(Error::Limit)?;
            let mut data = vec![0; bytes as usize];
            file.read_exact(&mut data)?;
            for (i, p) in data.windows(8).enumerate() {
                if matches!(
                    &p[4..],
                    b"pssh" | b"encv" | b"enca" | b"tenc" | b"senc" | b"drms" | b"drmi"
                ) {
                    let n = u32::from_be_bytes(p[..4].try_into().unwrap()) as usize;
                    if n == 0 || n == 1 || n >= 8 && n <= data.len() - i {
                        return Err(Error::Protected);
                    }
                }
            }
        }
        offset += len;
    }
    Ok(())
}

/// Read the EBML identifier or size. Unknown sizes are permitted only for
/// the outer Segment and a trailing Cluster, never a track description.
fn vint(file: &mut File, id: bool) -> Result<(u64, u64, bool)> {
    let mut b = [0u8; 8];
    file.read_exact(&mut b[..1])
        .map_err(|_| Error::Unsupported)?;
    let width = b[0].leading_zeros() as usize + 1;
    if width > if id { 4 } else { 8 } {
        return Err(Error::Unsupported);
    }
    if !id {
        b[0] &= u8::MAX.checked_shr(width as u32).unwrap_or(0);
    }
    file.read_exact(&mut b[1..width])
        .map_err(|_| Error::Unsupported)?;
    let value = b[..width].iter().fold(0u64, |a, b| a << 8 | u64::from(*b));
    Ok((
        value,
        width as u64,
        !id && value == (1u64 << (7 * width)) - 1,
    ))
}

pub(super) fn check_matroska(file: &mut File, size: u64) -> Result<()> {
    const SEGMENT: u64 = 0x18538067;
    const TRACKS: u64 = 0x1654ae6b;
    const CLUSTER: u64 = 0x1f43b675;
    const ENTRY: u64 = 0xae;
    const ENCODINGS: u64 = 0x6d80;
    const ENCODING: u64 = 0x6240;
    const ENCRYPTION: u64 = 0x5035;
    let mut pos = 0u64;
    let mut ends = vec![size];
    let mut seen_tracks = false;
    for _ in 0..65_536 {
        let Some(&end) = ends.last() else {
            return if seen_tracks {
                Ok(())
            } else {
                Err(Error::Unsupported)
            };
        };
        if pos == end {
            ends.pop();
            continue;
        }
        file.seek(SeekFrom::Start(pos))?;
        let (id, a, _) = vint(file, true)?;
        let (bytes, b, unknown) = vint(file, false)?;
        pos += a + b;
        if pos > end
            || (!unknown && bytes > end - pos)
            || unknown && !matches!(id, SEGMENT | CLUSTER)
        {
            return Err(Error::Unsupported);
        }
        let next = if unknown { end } else { pos + bytes };
        match id {
            ENCRYPTION => return Err(Error::Protected),
            TRACKS | SEGMENT | ENTRY | ENCODINGS | ENCODING => {
                if ends.len() > 6 {
                    return Err(Error::Limit);
                }
                seen_tracks |= id == TRACKS;
                ends.push(next)
            }
            CLUSTER if seen_tracks => return Ok(()),
            _ => pos = next,
        }
    }
    Err(Error::Limit)
}

/// MPEG-TS has two scrambling bits per packet. Check all of them, including
/// a clear lead followed by protected media, in bounded blocks.
pub(super) fn check_transport(file: &mut File, size: u64) -> Result<()> {
    let mut prefix = [0u8; 5];
    file.read_exact(&mut prefix)
        .map_err(|_| Error::Unsupported)?;
    let (stride, sync) = if prefix[0] == 0x47 && size.is_multiple_of(188) {
        (188, 0)
    } else if prefix[4] == 0x47 && size.is_multiple_of(192) {
        (192, 4)
    } else {
        return Err(Error::Unsupported);
    };
    file.rewind()?;
    let mut buf = vec![0u8; stride * 1024];
    let mut left = size;
    while left > 0 {
        let n = left.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..n])?;
        for packet in buf[..n].chunks_exact(stride) {
            if packet[sync] != 0x47 {
                return Err(Error::Integrity);
            }
            if packet[sync + 3] & 0xc0 != 0 {
                return Err(Error::Protected);
            }
        }
        left -= n as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn encrypted_tracks_and_late_scrambling_are_blocked() {
        let webm =
            b"\x18\x53\x80\x67\xff\x16\x54\xae\x6b\x8b\xae\x89\x6d\x80\x86\x62\x40\x83\x50\x35\x80";
        let mut f = tempfile::tempfile().unwrap();
        f.write_all(webm).unwrap();
        assert_eq!(
            check_matroska(&mut f, webm.len() as u64),
            Err(Error::Protected)
        );
        let mut ts = tempfile::tempfile().unwrap();
        let mut packet = [0u8; 188];
        packet[0] = 0x47;
        for _ in 0..1024 {
            ts.write_all(&packet).unwrap()
        }
        packet[3] = 0x80;
        ts.write_all(&packet).unwrap();
        ts.rewind().unwrap();
        assert_eq!(check_transport(&mut ts, 188 * 1025), Err(Error::Protected))
    }
}
