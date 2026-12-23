//! One yt-dlp process with bounded output and early-exit cleanup.
//!
//! On Unix, a dedicated process group includes descendants such as FFmpeg.
//! On Windows, a Job Object contains the process before its first thread is
//! resumed. Dropping the run requests termination of the contained tree.

use crate::{PawketError, Result};
#[cfg(windows)]
use process_wrap::tokio::{ChildWrapper, CommandWrap, JobObject, KillOnDrop};
use std::{process::ExitStatus, time::Duration};
#[cfg(not(windows))]
use tokio::process::Child;
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::{ChildStderr, ChildStdout, Command},
    time::timeout,
};

const READ_CHUNK: usize = 8 * 1024;

pub(crate) struct Run {
    #[cfg(not(windows))]
    child: Child,
    // Keep the wrapper, not its inner Child: it owns the kill-on-close job.
    #[cfg(windows)]
    child: Box<dyn ChildWrapper>,
    /// Group to stop on drop; cleared once the process has been reaped.
    #[cfg(not(windows))]
    group: Option<u32>,
}

impl Run {
    #[cfg(not(windows))]
    pub(crate) fn spawn(mut command: Command) -> Result<Self> {
        #[cfg(unix)]
        command.process_group(0);
        let child = command
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| PawketError::BackendUnavailable)?;
        let group = child.id();
        Ok(Self { child, group })
    }

    #[cfg(windows)]
    pub(crate) fn spawn(command: Command) -> Result<Self> {
        let child = windows_command(command)
            .spawn()
            .map_err(|_| PawketError::BackendUnavailable)?;
        Ok(Self { child })
    }

    pub(crate) fn is_running(&mut self) -> bool {
        match self.child.try_wait() {
            Ok(None) => true,
            Ok(Some(_)) => {
                #[cfg(not(windows))]
                {
                    self.group = None;
                }
                false
            }
            Err(_) => false,
        }
    }

    pub(crate) fn stdin(&mut self) -> Result<tokio::process::ChildStdin> {
        #[cfg(not(windows))]
        let stream = &mut self.child.stdin;
        #[cfg(windows)]
        let stream = self.child.stdin();
        stream.take().ok_or(PawketError::BackendUnavailable)
    }

    pub(crate) fn stdout(&mut self) -> Result<ChildStdout> {
        #[cfg(not(windows))]
        let stream = &mut self.child.stdout;
        #[cfg(windows)]
        let stream = self.child.stdout();
        stream.take().ok_or(PawketError::BackendUnavailable)
    }

    pub(crate) fn stderr(&mut self) -> Result<ChildStderr> {
        #[cfg(not(windows))]
        let stream = &mut self.child.stderr;
        #[cfg(windows)]
        let stream = self.child.stderr();
        stream.take().ok_or(PawketError::BackendUnavailable)
    }

    /// Wait for a process whose output has closed. A process that lingers
    /// past `limit` is stopped with its process group or job when `self` is dropped.
    pub(crate) async fn finish(mut self, limit: Duration) -> Result<ExitStatus> {
        let status = timeout(limit, self.child.wait())
            .await
            .map_err(|_| PawketError::Network("yt-dlp didn’t exit".into()))?
            .map_err(|_| PawketError::BackendUnavailable)?;
        // Reaped: the group ID may be reused from now on, so never signal it.
        #[cfg(not(windows))]
        {
            self.group = None;
        }
        Ok(status)
    }
}

#[cfg(windows)]
fn windows_command(command: Command) -> CommandWrap {
    let mut command = CommandWrap::from(command);
    // JobObject adds CREATE_SUSPENDED, assigns the child to the job, then
    // resumes it. KillOnDrop enables JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE as
    // well as Tokio's child cleanup if job setup fails. Never launch without
    // containment as a fallback, or unwrap/clone the job out of Run.
    command.wrap(KillOnDrop).wrap(JobObject);
    command
}

#[cfg(windows)]
impl Drop for Run {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        // Termination is asynchronous on Windows. Give the whole job a short
        // chance to exit and release files before its caller removes staging.
        // try_wait checks every job member, even after the leader has exited.
        // Never block a Tokio worker indefinitely: on deadline/API error the
        // wrapper still closes the kill-on-close job, but exit is not confirmed.
        let _ = self.child.start_kill();
        let deadline = std::time::Instant::now() + Duration::from_millis(500);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) => {}
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            std::thread::sleep(remaining.min(Duration::from_millis(5)));
        }
    }
}

#[cfg(not(windows))]
impl Drop for Run {
    fn drop(&mut self) {
        let Some(group) = self.group.take() else {
            return;
        };
        stop_group(group);
        // Wait for it to be gone, as on Windows. Left to Tokio, a process
        // that ends just as it is dropped stays listed until another one
        // ends. Never block a Tokio worker for long: past the deadline, Tokio
        // takes over.
        let deadline = std::time::Instant::now() + Duration::from_millis(250);
        while matches!(self.child.try_wait(), Ok(None)) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

#[cfg(unix)]
fn stop_group(group: u32) {
    let Ok(group) = libc::pid_t::try_from(group) else {
        return;
    };
    // SAFETY: killpg only sends a signal. `group` is the ID of a group this
    // Run created with process_group(0) and whose leader has not been reaped
    // yet (finish() clears it after reaping), so the ID cannot refer to an
    // unrelated, reused group.
    unsafe {
        libc::killpg(group, libc::SIGKILL);
    }
}

#[cfg(not(any(unix, windows)))]
fn stop_group(_group: u32) {
    // kill_on_drop stops yt-dlp itself; child processes are left to exit.
}

#[cfg(all(test, windows))]
#[path = "process/windows_tests.rs"]
mod windows_tests;

/// Read a stream to its end, keeping at most `limit` bytes. The flag is true
/// when bytes were dropped. Draining keeps the writer from blocking or
/// failing on a closed pipe.
pub(crate) async fn read_capped<R: AsyncRead + Unpin>(
    mut reader: R,
    limit: usize,
) -> (Vec<u8>, bool) {
    let mut kept = Vec::new();
    let mut overflowed = false;
    let mut chunk = vec![0u8; READ_CHUNK];
    while let Ok(read) = reader.read(&mut chunk).await {
        if read == 0 {
            break;
        }
        let room = limit.saturating_sub(kept.len());
        kept.extend_from_slice(&chunk[..read.min(room)]);
        overflowed |= read > room;
    }
    (kept, overflowed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn read_capped_keeps_the_start_and_reports_overflow() {
        let (kept, overflowed) = read_capped(&b"abcdef"[..], 4).await;
        assert_eq!((kept.as_slice(), overflowed), (&b"abcd"[..], true));
        let (kept, overflowed) = read_capped(&b"abc"[..], 4).await;
        assert_eq!((kept.as_slice(), overflowed), (&b"abc"[..], false));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropping_a_run_stops_its_child_processes() {
        let marker = tempfile::NamedTempFile::new().unwrap();
        let mut command = Command::new("/bin/sh");
        // The shell starts a grandchild that would outlive a plain kill.
        command.arg("-c").arg(format!(
            "(sleep 30; echo late > {}) & wait",
            marker.path().display()
        ));
        let run = Run::spawn(command).unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        drop(run);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let survivors = std::process::Command::new("/usr/bin/pgrep")
            .args(["-f", &format!("echo late > {}", marker.path().display())])
            .output()
            .unwrap();
        assert!(survivors.stdout.is_empty(), "grandchild survived");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_dropped_run_is_gone_at_once() {
        for _ in 0..20 {
            let mut command = Command::new("/bin/sh");
            command.arg("-c").arg("sleep 30 & wait");
            let run = Run::spawn(command).unwrap();
            let pid = run.child.id().unwrap().to_string();
            drop(run);
            let left = std::process::Command::new("/bin/ps")
                .args(["-o", "stat=", "-p", &pid])
                .output()
                .unwrap();
            assert!(left.stdout.is_empty(), "still listed after the drop");
        }
    }
}
