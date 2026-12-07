//! Native Windows regression tests. The test executable doubles as a helper,
//! so these tests need no shell, Python, yt-dlp, or network access.

use super::*;
use process_wrap::tokio::JobObjectChild;
use std::{
    any::Any,
    fs,
    io::{self, Read, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    process::Stdio,
    time::Instant,
};
use tokio::io::AsyncWriteExt;
use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
        JobObjects::IsProcessInJob,
        Threading::{
            OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
        },
    },
};

// libtest names omit the library crate prefix in module_path!().
const HELPER: &str = "ytdlp::process::windows_tests::helper_process";
const MODE: &str = "PAWKET_PROCESS_TEST_MODE";
const DIRECTORY: &str = "PAWKET_PROCESS_TEST_DIRECTORY";
const TEST_TIMEOUT: Duration = Duration::from_secs(10);

fn helper_command(mode: &str, directory: &Path) -> Command {
    Command::from(helper_std_command(mode, directory))
}

fn helper_std_command(mode: &str, directory: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", HELPER, "--ignored", "--nocapture"])
        .env(MODE, mode)
        .env(DIRECTORY, directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// Holding a process handle prevents PID reuse from making an exit check pass.
/// The fallback cleanup runs only after assertions, so a failed test leaves no
/// long-lived helpers behind even when the behavior under test is broken.
#[derive(Debug)]
struct ProcessProbe(OwnedHandle);

impl ProcessProbe {
    fn from_handle(handle: BorrowedHandle<'_>) -> Self {
        Self(handle.try_clone_to_owned().unwrap())
    }

    fn open(pid: u32) -> Self {
        // SAFETY: the PID came from our still-running helper. The new handle is
        // owned here and is never inherited by another process.
        let handle = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE,
                0,
                pid,
            )
        };
        assert!(
            !handle.is_null(),
            "OpenProcess: {}",
            io::Error::last_os_error()
        );
        Self(unsafe { OwnedHandle::from_raw_handle(handle) })
    }

    fn is_running(&self) -> bool {
        // SAFETY: this owns a live process handle with SYNCHRONIZE access.
        match unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) } {
            WAIT_OBJECT_0 => false,
            WAIT_TIMEOUT => true,
            result => panic!("WaitForSingleObject returned {result}"),
        }
    }

    async fn assert_exited(&self) {
        timeout(TEST_TIMEOUT, async {
            while self.is_running() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("contained process survived cancellation");
    }

    fn assert_in_job(&self, run: &Run) {
        let job = (run.child.as_ref() as &dyn Any)
            .downcast_ref::<JobObjectChild>()
            .expect("Run must retain its JobObjectChild wrapper");
        let mut in_job = 0;
        // SAFETY: both handles are borrowed from their live owners, and in_job
        // points to a writable BOOL. Do not clone the job: that would keep its
        // kill-on-close ownership alive after Run is dropped.
        let result = unsafe {
            IsProcessInJob(
                self.0.as_raw_handle(),
                job.job_handle().as_handle().as_raw_handle(),
                &mut in_job,
            )
        };
        assert_ne!(result, 0, "IsProcessInJob: {}", io::Error::last_os_error());
        assert_ne!(in_job, 0, "helper escaped this Run's Job Object");
    }
}

impl Drop for ProcessProbe {
    fn drop(&mut self) {
        // SAFETY: this owns the process handle, including TERMINATE rights.
        // Assertions above have already observed whether cleanup worked.
        unsafe {
            if WaitForSingleObject(self.0.as_raw_handle(), 0) == WAIT_TIMEOUT {
                TerminateProcess(self.0.as_raw_handle(), 99);
                WaitForSingleObject(self.0.as_raw_handle(), 5_000);
            }
        }
    }
}

async fn read_pid(path: &Path) -> u32 {
    timeout(TEST_TIMEOUT, async {
        loop {
            if let Ok(text) = fs::read_to_string(path) {
                if let Ok(pid) = text.parse() {
                    return pid;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("helper did not report readiness")
}

struct Tree {
    // Drop containment before the probes' defensive cleanup.
    run: Option<Run>,
    processes: Vec<ProcessProbe>,
    directory: tempfile::TempDir,
}

impl Tree {
    async fn start(mode: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let run = Run::spawn(helper_command(mode, directory.path())).unwrap();
        let leader = ProcessProbe::from_handle(run.child.process_handle().unwrap());
        let mut tree = Self {
            run: Some(run),
            processes: vec![leader],
            directory,
        };
        for name in ["child.pid", "grandchild.pid"] {
            let pid = read_pid(&tree.directory.path().join(name)).await;
            tree.processes.push(ProcessProbe::open(pid));
        }
        // The leader-exits helper can already be dead here. Its descendants
        // remain alive until released, so their membership is unambiguous.
        for process in tree.processes.iter().skip(1) {
            process.assert_in_job(tree.run.as_ref().unwrap());
        }
        tree
    }

    async fn assert_exited(&self) {
        for process in &self.processes {
            process.assert_exited().await;
        }
        // The grandchild holds this file without sharing. Actual process exit
        // must have released it, not merely queued a termination request.
        fs::remove_file(self.directory.path().join("locked.part")).unwrap();
    }
}

#[tokio::test]
async fn drop_terminates_descendants_and_preserves_an_independent_job() {
    let mut canceled = Tree::start("tree").await;
    let mut independent = Tree::start("tree").await;
    drop(canceled.run.take());
    canceled.assert_exited().await;
    assert!(independent.run.as_mut().unwrap().is_running());
    for process in &independent.processes {
        assert!(process.is_running(), "another Run was terminated");
    }
    drop(independent.run.take());
    independent.assert_exited().await;
}

#[tokio::test]
async fn immediate_drop_terminates_the_spawned_process() {
    let directory = tempfile::tempdir().unwrap();
    for _ in 0..8 {
        let run = Run::spawn(helper_command("idle", directory.path())).unwrap();
        let process = ProcessProbe::from_handle(run.child.process_handle().unwrap());
        process.assert_in_job(&run);
        drop(run);
        process.assert_exited().await;
    }
}

#[tokio::test]
async fn timeout_terminates_descendants_after_the_leader_exits() {
    let mut tree = Tree::start("leader-exits").await;
    tree.processes[0].assert_exited().await;
    assert!(tree.run.as_mut().unwrap().is_running());
    let result = tree
        .run
        .take()
        .unwrap()
        .finish(Duration::from_millis(50))
        .await;
    assert!(matches!(result, Err(PawketError::Network(_))));
    tree.assert_exited().await;
}

#[tokio::test]
async fn canceling_a_wait_does_not_keep_the_job_alive() {
    let mut tree = Tree::start("leader-exits").await;
    tree.processes[0].assert_exited().await;
    let result = timeout(
        Duration::from_millis(50),
        tree.run.take().unwrap().finish(Duration::from_secs(30)),
    )
    .await;
    assert!(result.is_err(), "the job finished with live descendants");
    tree.assert_exited().await;
}

#[tokio::test]
async fn normal_finish_waits_for_descendants_and_preserves_parent_status() {
    let mut tree = Tree::start("leader-exits").await;
    tree.processes[0].assert_exited().await;
    let finish = tree.run.take().unwrap().finish(TEST_TIMEOUT);
    tokio::pin!(finish);
    tokio::select! {
        result = &mut finish => panic!("finished before descendants exited: {result:?}"),
        _ = tokio::time::sleep(Duration::from_millis(50)) => {}
    }
    fs::write(tree.directory.path().join("release"), b"exit").unwrap();
    assert_eq!(finish.await.unwrap().code(), Some(0));
    tree.assert_exited().await;
}

#[tokio::test]
async fn pipes_and_nonzero_exit_status_are_preserved() {
    let directory = tempfile::tempdir().unwrap();
    let mut command = helper_command("stdio", directory.path());
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut run = Run::spawn(command).unwrap();
    let mut stdin = run.stdin().unwrap();
    stdin.write_all(b"test input").await.unwrap();
    drop(stdin);
    let stdout = run.stdout().unwrap();
    let stderr = run.stderr().unwrap();
    let ((stdout, overflowed_out), (stderr, overflowed_err), status) =
        timeout(TEST_TIMEOUT, async {
            tokio::join!(
                read_capped(stdout, 4_096),
                read_capped(stderr, 4_096),
                run.finish(TEST_TIMEOUT)
            )
        })
        .await
        .unwrap();
    assert!(!overflowed_out && !overflowed_err);
    assert!(String::from_utf8(stdout)
        .unwrap()
        .contains("PAWKET-OUT:test input"));
    assert!(String::from_utf8(stderr)
        .unwrap()
        .contains("PAWKET-ERR:test input"));
    assert_eq!(status.unwrap().code(), Some(23));
}

/// Give JobObject a real process handle without SET_QUOTA/TERMINATE access,
/// causing the actual AssignProcessToJobObject call to fail. Native Child
/// keeps its full-access handle, so the setup-error cleanup can terminate it.
#[derive(Debug)]
struct RestrictedHandleChild {
    child: tokio::process::Child,
    restricted: OwnedHandle,
}

impl ChildWrapper for RestrictedHandleChild {
    fn inner(&self) -> &dyn ChildWrapper {
        &self.child
    }

    fn inner_mut(&mut self) -> &mut dyn ChildWrapper {
        &mut self.child
    }

    fn into_inner(self: Box<Self>) -> Box<dyn ChildWrapper> {
        Box::new(self.child)
    }

    fn process_handle(&self) -> Option<BorrowedHandle<'_>> {
        Some(self.restricted.as_handle())
    }
}

#[tokio::test]
async fn assignment_failure_terminates_the_suspended_child() {
    let directory = tempfile::tempdir().unwrap();
    let mut process = None;
    let result =
        windows_command(helper_command("idle", directory.path())).spawn_with_child(|command| {
            let child = command.spawn()?;
            process = Some(ProcessProbe::from_handle(child.process_handle().unwrap()));
            // SAFETY: the child is held alive by its native handle and was spawned
            // suspended by the production JobObject pre-spawn hook.
            let restricted = unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    0,
                    child.id().unwrap(),
                )
            };
            assert!(
                !restricted.is_null(),
                "OpenProcess: {}",
                io::Error::last_os_error()
            );
            let restricted = unsafe { OwnedHandle::from_raw_handle(restricted) };
            Ok(Box::new(RestrictedHandleChild { child, restricted }))
        });
    assert!(result.is_err(), "job assignment unexpectedly succeeded");
    process
        .expect("a real process was spawned")
        .assert_exited()
        .await;
    assert!(
        !directory.path().join("leader.pid").exists(),
        "helper ran before containment"
    );
}

#[tokio::test]
async fn a_missing_executable_returns_backend_unavailable() {
    let directory = tempfile::tempdir().unwrap();
    let command = Command::new(directory.path().join("missing-pawket-test-helper.exe"));
    assert!(matches!(
        Run::spawn(command),
        Err(PawketError::BackendUnavailable)
    ));
}

// The parent tests invoke only this ignored entry point, in a fresh process.
// A bounded watchdog is a final defense if the behavior being tested breaks.
#[test]
#[ignore = "subprocess helper; invoked explicitly by native Windows tests"]
fn helper_process() {
    let Ok(mode) = std::env::var(MODE) else {
        return;
    };
    let directory = PathBuf::from(std::env::var_os(DIRECTORY).unwrap());
    if mode == "stdio" {
        let mut input = String::new();
        io::stdin().read_to_string(&mut input).unwrap();
        writeln!(io::stdout(), "PAWKET-OUT:{input}").unwrap();
        writeln!(io::stderr(), "PAWKET-ERR:{input}").unwrap();
        io::stdout().flush().unwrap();
        io::stderr().flush().unwrap();
        std::process::exit(23);
    }

    let name = match mode.as_str() {
        "tree" | "leader-exits" | "idle" => "leader.pid",
        "child" => "child.pid",
        "grandchild" => "grandchild.pid",
        _ => panic!("unknown helper mode"),
    };
    let _locked_file = (mode == "grandchild").then(|| {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(directory.join("locked.part"))
            .unwrap()
    });
    fs::write(directory.join(name), std::process::id().to_string()).unwrap();
    let mut child = match mode.as_str() {
        "tree" | "leader-exits" => Some(helper_std_command("child", &directory).spawn().unwrap()),
        "child" => Some(
            helper_std_command("grandchild", &directory)
                .spawn()
                .unwrap(),
        ),
        _ => None,
    };
    let deadline = Instant::now() + Duration::from_secs(25);
    while !directory.join("release").exists() {
        if mode == "leader-exits" && directory.join("grandchild.pid").exists() {
            // Intentionally leave real descendants after the leader exits.
            std::process::exit(0);
        }
        if Instant::now() > deadline {
            std::process::exit(71);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    if let Some(child) = child.as_mut() {
        child.wait().unwrap();
    }
}
