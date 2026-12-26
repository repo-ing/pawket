//! Starts Pawket on Windows with no window, for a computer that is always
//! ready for a phone. Windows gives `pawket.exe` itself a black window that
//! has to stay open, because it is also a command.
//!
//! What follows on the command line goes to `pawket serve`.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::{env, path::Path, process::Command};

fn main() {
    let Some(folder) = env::current_exe()
        .ok()
        .and_then(|program| program.parent().map(Path::to_owned))
    else {
        return;
    };
    let mut pawket = Command::new(folder.join(format!("pawket{}", env::consts::EXE_SUFFIX)));
    pawket.arg("serve").args(env::args_os().skip(1));
    // As "Start Pawket.cmd" does: the tools that came with it, before others.
    let tools = folder.join("media-tools");
    if tools.is_dir() {
        let old = env::var_os("PATH").unwrap_or_default();
        if let Ok(path) = env::join_paths([tools].into_iter().chain(env::split_paths(&old))) {
            pawket.env("PATH", path);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // A console that nobody sees, which FFmpeg and yt-dlp then share.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        pawket.creation_flags(CREATE_NO_WINDOW);
    }
    // Nobody is there to read why it didn't start; the page won't open either.
    let _ = pawket.spawn();
}
