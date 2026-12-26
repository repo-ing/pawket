//! The code a phone's camera reads, as the outline of its dark squares.

use qrcodegen::{QrCode, QrCodeEcc};
use std::fmt::Write;

/// Light squares around the code. Cameras need them to find its edges.
pub const MARGIN: i32 = 4;

pub struct Code {
    /// Squares along each side, with the margin.
    pub size: i32,
    /// An SVG path that fills every dark square.
    pub path: String,
}

/// `None` when `text` is too long for a code.
pub fn code(text: &str) -> Option<Code> {
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let mut path = String::new();
    for y in 0..code.size() {
        let mut x = 0;
        while x < code.size() {
            let start = x;
            while code.get_module(x, y) {
                x += 1;
            }
            if x > start {
                // One rectangle per run, so no hairlines show between squares.
                let width = x - start;
                let _ = write!(
                    path,
                    "M{} {}h{width}v1h-{width}z",
                    start + MARGIN,
                    y + MARGIN
                );
            }
            x += 1;
        }
    }
    Some(Code {
        size: code.size() + 2 * MARGIN,
        path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_the_corner_every_camera_looks_for() {
        let code = code("http://192.168.1.5:3988/#k=0123456789abcdef0123456789abcdef").unwrap();
        assert!(code.size > 21 + 2 * MARGIN);
        // The top of the first two corners: seven dark squares each.
        assert!(code.path.starts_with("M4 4h7v1h-7z"));
        let right = code.size - MARGIN - 7;
        assert!(code.path.contains(&format!("M{right} 4h7v1h-7z")));
        // Nothing is drawn in the margin.
        assert!(!code.path.contains("M3 ") && !code.path.contains(" 3h"));
    }

    #[test]
    fn refuses_what_no_code_can_hold() {
        assert!(code(&"x".repeat(5000)).is_none());
    }
}
