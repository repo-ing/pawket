//! One request per process. URL and path arguments live on stdin only.
use pawket_core::episode::{run, Error, Request, Result, FORMAT};
use serde_json::{json, Value};
use std::{
    io::{self, Read},
    process::ExitCode,
};

const MAX_JSON: u64 = 16 * 1024;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    #[cfg(unix)]
    // This is a dedicated CLI, so the mask only affects our own files and children.
    unsafe {
        libc::umask(0o077);
    }
    match request().await {
        Ok(v) => {
            println!("{v}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!(
                "{}",
                json!({"ok":false,"code":e.code(),"error":e.to_string()})
            );
            ExitCode::FAILURE
        }
    }
}

async fn request() -> Result<Value> {
    let mut args = std::env::args_os().skip(1);
    if let Some(arg) = args.next() {
        if arg == "--info" && args.next().is_none() {
            return Ok(json!({"format":FORMAT,"fixture":cfg!(feature="bench-fixtures")}));
        }
        return Err(Error::Invalid);
    }
    let mut buf = Vec::new();
    io::stdin()
        .take(MAX_JSON + 1)
        .read_to_end(&mut buf)
        .map_err(|_| Error::Invalid)?;
    if buf.len() as u64 > MAX_JSON {
        return Err(Error::Limit);
    }
    let q: Request = serde_json::from_slice(&buf).map_err(|_| Error::Invalid)?;
    #[cfg(unix)]
    let result = tokio::select! {
        biased;
        result=run(q)=>result?,
        _=stop_requested()=>return Err(Error::Cancelled),
    };
    #[cfg(not(unix))]
    let result = run(q).await?;
    serde_json::to_value(result).map_err(|_| Error::Invalid)
}

#[cfg(unix)]
async fn stop_requested() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static STOP: AtomicBool = AtomicBool::new(false);
    extern "C" fn signal(_: libc::c_int) {
        STOP.store(true, Ordering::Relaxed);
    }
    // SAFETY: A private process running one job owns these signal handlers.
    // The callback performs only a lock-free atomic store. Cleanup runs on
    // the ordinary Tokio task by dropping the acquisition future.
    unsafe {
        for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            libc::signal(sig, signal as *const () as libc::sighandler_t);
        }
    }
    while !STOP.load(Ordering::Relaxed) {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}
