//! When the picture of a saved video changes, for choosing key frames.
//!
//! FFmpeg compares each picture with the one before it and prints the time
//! and score of the ones that stand out. It runs with the same protection as
//! for clips and frames (`Engine::reading`), and saves nothing.

use crate::edit::EDIT_TIMEOUT;
use crate::{Engine, PawketError, Result};
use std::path::Path;
use std::process::Stdio;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, BufReader};
use tokio::time::timeout;

/// Scene changes closer together than this count as one.
pub const SCENE_GAP_MS: u64 = 2_000;
/// The score, from 0 to 1, above which a picture starts a new scene.
const THRESHOLD: f64 = 0.3;
/// Longer videos are judged by their keyframes alone, about thirty times
/// faster: an hour would otherwise take a minute or more to decode.
const LONG_VIDEO_MS: u64 = 10 * 60 * 1000;

/// What a look through a video found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scenes {
    /// When a new scene starts, each at least `SCENE_GAP_MS` after the
    /// opening and after the one before it.
    pub changes_ms: Vec<u64>,
    /// How far the picture goes, to about a second.
    pub seen_ms: u64,
}

impl Scenes {
    fn note(&mut self, at_ms: u64, score: f64) {
        self.seen_ms = self.seen_ms.max(at_ms);
        let last = self.changes_ms.last().copied().unwrap_or(0);
        if score > THRESHOLD && at_ms >= last + SCENE_GAP_MS {
            self.changes_ms.push(at_ms);
        }
    }
}

impl Engine {
    /// Look through a saved video for scene changes. `duration_ms`, when
    /// known, decides whether to look at every picture or only keyframes.
    pub async fn scenes(&self, source: &Path, duration_ms: Option<u64>) -> Result<Scenes> {
        let long = duration_ms.is_some_and(|length| length > LONG_VIDEO_MS);
        let keyframes: &[&str] = if long { &["-skip_frame", "nokey"] } else { &[] };
        let keyframes: Vec<String> = keyframes.iter().map(|arg| arg.to_string()).collect();
        let mut command = self.reading(source, &keyframes).await?;
        // Besides scene changes, print a picture a second. It says how long
        // the picture really is, and a video without scene changes would
        // otherwise count as empty output, which is an error.
        let filter = format!(
            "scale=320:-2,select='gt(scene,{THRESHOLD})+isnan(prev_selected_t)\
             +gte(t-prev_selected_t,1)',metadata=print:file=-"
        );
        command
            .args(["-map", "0:V:0", "-an", "-sn", "-dn", "-vf"])
            .arg(filter)
            .args(["-f", "null", "-"])
            .stdout(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|_| PawketError::ConverterUnavailable)?;
        let output = child
            .stdout
            .take()
            .ok_or(PawketError::ConverterUnavailable)?;
        let read = async {
            let found = read_scenes(BufReader::new(output)).await?;
            child.wait().await?;
            Ok::<_, std::io::Error>(found)
        };
        // A video damaged halfway still gets the scenes before the damage.
        timeout(EDIT_TIMEOUT, read)
            .await
            .map_err(|_| PawketError::ConversionFailed)??
            .ok_or(PawketError::ConversionFailed)
    }
}

/// Read what the `metadata` filter prints: a line with `pts_time:` for each
/// picture, then one with its score. None when there was no picture at all.
async fn read_scenes(output: impl AsyncBufRead + Unpin) -> std::io::Result<Option<Scenes>> {
    let mut lines = output.lines();
    let mut found: Option<Scenes> = None;
    let mut at_ms = None;
    while let Some(line) = lines.next_line().await? {
        if let Some(time) = line.split("pts_time:").nth(1) {
            at_ms = time.split_whitespace().next().and_then(milliseconds);
        } else if let Some(score) = line.strip_prefix("lavfi.scene_score=") {
            if let (Some(at_ms), Ok(score)) = (at_ms.take(), score.trim().parse()) {
                found.get_or_insert_default().note(at_ms, score);
            }
        }
    }
    Ok(found)
}

/// FFmpeg writes six significant digits, so a time past 1,000 s may be
/// rounded down to a picture of the scene before. Adding 1/100,000 of it
/// makes up for that, and changes nothing in the first 100 seconds.
fn milliseconds(seconds: &str) -> Option<u64> {
    let seconds: f64 = seconds.parse().ok()?;
    let ms = seconds * 1000.0 + 0.001;
    (seconds.is_finite() && seconds >= 0.0).then_some(ms as u64 + ms as u64 / 100_000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[tokio::test]
    async fn reads_times_and_scores_and_keeps_changes_apart() {
        let printed = "frame:0    pts:0       pts_time:0\nlavfi.scene_score=0.000000\n\
            frame:1    pts:1  pts_time:1.5\nlavfi.scene_score=0.900000\n\
            frame:2    pts:2  pts_time:8.04\nlavfi.scene_score=0.943710\n\
            frame:3    pts:3  pts_time:9\nlavfi.scene_score=1.000000\n\
            frame:4    pts:4  pts_time:10.04\nlavfi.scene_score=0.310000\n\
            frame:5    pts:5  pts_time:11.04\nlavfi.scene_score=0.300000\n\
            frame:6    pts:6  pts_time:nan\nlavfi.scene_score=0.900000\n\
            frame:7    pts:7  pts_time:12345.7\nlavfi.scene_score=0.900000\nframe:8  pts_ti";
        let found = read_scenes(printed.as_bytes()).await.unwrap().unwrap();
        assert_eq!(found.changes_ms, [8040, 10040, 12_345_823]);
        assert_eq!(found.seen_ms, 12_345_823);
        assert_eq!(read_scenes(&b""[..]).await.unwrap(), None);
    }

    /// Three scenes of 4 s, or a still picture, made with FFmpeg.
    async fn sample(ffmpeg: &Path, folder: &Path, still: bool) -> PathBuf {
        let path = folder.join(if still { "still.mp4" } else { "cuts.mp4" });
        let filter = if still {
            "color=c=navy:size=320x240:rate=10:duration=12"
        } else {
            "color=c=black:size=320x240:rate=10:duration=4[a];\
             color=c=white:size=320x240:rate=10:duration=4[b];\
             color=c=black:size=320x240:rate=10:duration=4[c];[a][b][c]concat=n=3"
        };
        let made = tokio::process::Command::new(ffmpeg)
            .args([
                "-v", "error", "-f", "lavfi", "-i", filter, "-c:v", "libx264",
            ])
            .arg(&path)
            .status()
            .await
            .unwrap();
        assert!(made.success());
        path
    }

    #[tokio::test]
    async fn finds_the_cuts_of_a_real_video_and_none_in_a_still_one() {
        let Some(ffmpeg) = [
            "/opt/homebrew/bin/ffmpeg",
            "/usr/bin/ffmpeg",
            "/usr/local/bin/ffmpeg",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| path.is_file()) else {
            return;
        };
        let folder = tempfile::tempdir().unwrap();
        let engine = Engine::new()
            .unwrap()
            .with_ffmpeg(ffmpeg.clone())
            .await
            .unwrap();
        let cuts = sample(&ffmpeg, folder.path(), false).await;
        let found = engine.scenes(&cuts, Some(12_000)).await.unwrap();
        assert_eq!(found.changes_ms, [4000, 8000]);
        let still = sample(&ffmpeg, folder.path(), true).await;
        let found = engine.scenes(&still, None).await.unwrap();
        assert!(found.changes_ms.is_empty(), "{found:?}");
        assert!((11_000..=12_000).contains(&found.seen_ms), "{found:?}");
        // As a long video: keyframes only, which start at each cut here.
        let found = engine.scenes(&cuts, Some(LONG_VIDEO_MS + 1)).await.unwrap();
        assert_eq!(found.changes_ms.first(), Some(&4000));
        // Text isn't a video, and nothing but the file is opened.
        let text = folder.path().join("list.txt");
        std::fs::write(&text, "ffconcat version 1.0\nfile cuts.mp4\n").unwrap();
        assert!(engine.scenes(&text, None).await.is_err());
    }
}
