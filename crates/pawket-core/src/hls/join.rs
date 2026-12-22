//! Joining a save's tracks into one file with FFmpeg: streams copied, or
//! the sound encoded when that is what was asked for.
//!
//! FFmpeg starts with the download, not after it: each track's file is
//! handed to it through a pipe as the file grows, so the join finishes
//! moments after the last segment arrives. As for conversions, FFmpeg gets
//! only opened descriptors (the first track as 0, separate sound as 2, the
//! output as 1), with the `fd` protocol alone allowed and only the
//! containers HLS uses. No path or address from a playlist reaches it.

use super::store::{sync, Feed};
use crate::convert::{encode_args, ENCODE_TIMEOUT};
use crate::{storage, Conversion, PawketError, Result};
use std::fs::File;
use std::future::Future;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempPath;
use tokio::process::{Child, Command};

/// How long a copy may take after the last byte. It is quick; this only
/// catches an FFmpeg that hangs.
const FINISH_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const FORMATS: &str = "mpegts,mov,aac,mp3,ac3,eac3";

/// What the joined file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Output {
    /// The picture, and the sound if there is any.
    Video,
    VideoOnly,
    /// Sound in an MP4 container (`.m4a`).
    Audio,
    Mp3,
    /// The sound, encoded as this at so many kbps.
    Encoded(Conversion, Option<u32>),
}

impl Output {
    pub(super) fn extension(self) -> &'static str {
        match self {
            Self::Video | Self::VideoOnly => "mp4",
            Self::Audio => "m4a",
            Self::Mp3 => "mp3",
            Self::Encoded(conversion, _) => conversion.extension(),
        }
    }
}

pub(super) struct Input {
    pub file: Arc<File>,
    pub feed: Arc<Feed>,
    /// A transport stream put together from runs either side of a
    /// discontinuity.
    pub spliced_ts: bool,
}

pub(super) struct Join {
    child: Child,
    output: TempPath,
    /// How long FFmpeg may take after the last byte.
    patience: Duration,
}

impl Join {
    pub(super) async fn start(
        ffmpeg: &Path,
        inputs: Vec<Input>,
        output: Output,
        directory: &Path,
        name: Option<&Path>,
    ) -> Result<Self> {
        let (file, path) = match name {
            Some(name) => storage::create_named(name)?,
            None => {
                let (file, path) = storage::create_temporary(directory).await?;
                (file.into_std().await, path)
            }
        };
        let separate_sound = inputs.len() > 1;
        let mut command = Command::new(ffmpeg);
        command.args([
            "-hide_banner",
            "-loglevel",
            "quiet",
            "-nostdin",
            "-abort_on",
            "empty_output+empty_output_stream",
        ]);
        let mut pipes = Vec::new();
        for (input, descriptor) in inputs.into_iter().zip(["0", "2"]) {
            let (reader, writer) = std::io::pipe()?;
            command.args(["-protocol_whitelist", "fd", "-format_whitelist", FORMATS]);
            if input.spliced_ts {
                // An ad may number its streams differently: follow them by
                // their place in the programme.
                command.args(["-merge_pmt_versions", "1"]);
            }
            command.args(["-fd", descriptor, "-i", "fd:"]);
            pipes.push((input, reader, writer));
        }
        command.args(["-map_metadata", "-1", "-map_chapters", "-1"]);
        let maps = match (output, separate_sound) {
            (Output::Video, true) => &["-map", "0:V:0", "-map", "1:a:0"][..],
            (Output::Video, false) => &["-map", "0:V:0", "-map", "0:a:0?"],
            (Output::VideoOnly, _) => &["-map", "0:V:0"],
            (Output::Audio | Output::Mp3, _) => &["-map", "0:a:0"],
            (Output::Encoded(..), _) => &[],
        };
        let format = match output {
            Output::Mp3 => "mp3",
            Output::Encoded(conversion, _) => conversion.extension(),
            _ => "mp4",
        };
        if let Output::Encoded(conversion, kbps) = output {
            command.arg("-xerror").args(encode_args(conversion, kbps));
        } else {
            command.args(maps).args(["-c", "copy"]);
        }
        command
            .args(["-f", format, "-fd", "1", "fd:"])
            .stdin(Stdio::null())
            .stdout(Stdio::from(file))
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut writers = Vec::new();
        for (at, (input, reader, writer)) in pipes.into_iter().enumerate() {
            if at == 0 {
                command.stdin(Stdio::from(reader));
            } else {
                command.stderr(Stdio::from(reader));
            }
            writers.push((input, writer));
        }
        let child = command
            .spawn()
            .map_err(|_| PawketError::ConverterUnavailable)?;
        // The command holds the reading ends. With them gone from this
        // process, a pump's write fails once FFmpeg is.
        drop(command);
        for (input, writer) in writers {
            std::thread::spawn(move || input.feed.pump(&input.file, writer));
        }
        Ok(Self {
            child,
            output: path,
            patience: match output {
                Output::Encoded(..) => ENCODE_TIMEOUT,
                _ => FINISH_TIMEOUT,
            },
        })
    }

    /// Wait for FFmpeg to finish: the file and its size. `fed` resolves
    /// when every feed has ended.
    pub(super) async fn finish(mut self, fed: impl Future<Output = ()>) -> Result<(TempPath, u64)> {
        let overdue = async {
            fed.await;
            tokio::time::sleep(self.patience).await;
        };
        let status = tokio::select! {
            status = self.child.wait() => status.map_err(|_| PawketError::ConverterUnavailable)?,
            () = overdue => return Err(PawketError::ConversionFailed),
        };
        let file = File::options().write(true).open(&self.output)?;
        let bytes = file.metadata()?.len();
        if !status.success() || bytes == 0 {
            return Err(PawketError::ConversionFailed);
        }
        tokio::task::spawn_blocking(move || sync(&file))
            .await
            .map_err(|error| PawketError::Storage(error.to_string()))??;
        Ok((self.output, bytes))
    }
}
