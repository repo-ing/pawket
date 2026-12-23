//! A site on 127.0.0.1, stand-ins for FFmpeg, yt-dlp and whisper-cli, and
//! ways to start Pawket with them. Nothing here uses the network.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Output, Stdio},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

/// What Whisper writes for a file in which someone speaks for 12 s.
pub const SPEECH: &str = include_str!("whisper.json");
const PATIENCE: Duration = Duration::from_secs(20);

/// Passes Pawket's check of FFmpeg, then answers each kind of run: the scene
/// times in `scenes`, `wav_bytes` of sound, or a JPEG of `picture_bytes`.
/// With a file named `stuck`, the third picture never comes. A clip never
/// does.
const FFMPEG: &str = r#"#!/bin/sh
case "$2" in
  -protocols) printf 'Input:\n  fd\nOutput:\n  fd\n'; exit 0 ;;
  -encoders) for name in libmp3lame libx264 aac flac pcm_s16le; do echo " A..... $name x"; done; exit 0 ;;
esac
echo "$*" >> HERE/ffmpeg.log
case "$*" in
  *metadata=print*) cat HERE/scenes ;;
  *libx264*) echo $$ > HERE/ffmpeg.pid; exec sleep 600 ;;
  *pcm_s16le*) printf 'RIFF\000\000\000\000WAVEfmt '; head -c "$(cat HERE/wav_bytes)" /dev/zero ;;
  *) echo . >> HERE/pictures
     [ -f HERE/stuck ] && [ "$(wc -l < HERE/pictures)" -gt 2 ] && { echo $$ > HERE/ffmpeg.pid; exec sleep 600; }
     printf '\377\330\377\340'; head -c "$(cat HERE/picture_bytes)" /dev/zero ;;
esac
"#;

/// Notes its arguments and how much sound it got, then writes `speech.json`
/// as whisper.cpp does. With a file named `hang`, it works forever.
const WHISPER: &str = r#"#!/bin/sh
echo "$* < $(wc -c | tr -d ' ')" >> HERE/whisper.log
echo $$ > HERE/whisper.pid
[ -f HERE/hang ] && { sleep 600 & wait; }
while [ "$#" -gt 0 ]; do
  [ "$1" = "-of" ] && cp HERE/heard.json "$2.json"
  shift
done
"#;

/// The version of `YTDLP`.
pub const YTDLP_VERSION: &str = "2026.12.12";

/// Lists a playlist of two videos, or one video at three heights, and saves
/// a small file for a download. A site refuses it the option in BROKEN.
const YTDLP: &str = r#"#!/bin/sh
if [ "$*" = "--ignore-config --no-plugin-dirs --version" ]; then echo VERSION; exit 0; fi
echo "VERSION $*" >> HERE/ytdlp.log
case " $* " in *" BROKEN "*) echo "ERROR: [site] HTTP Error 403: Forbidden" >&2; exit 1 ;; esac
for link; do :; done
case " $* " in
  *" -J "*) case "$link" in
    */list) cat HERE/list.json ;;
    *) cat HERE/video.json ;;
  esac ;;
esac
while [ "$#" -gt 0 ]; do
  if [ "$1" = "-P" ]; then printf '\000\000\000\040ftypisom video' > "$2/video.mp4"; fi
  shift
done
"#;

/// What the site answers for one path.
#[derive(Clone)]
pub enum Page {
    Is(&'static str, Vec<u8>),
    /// This many bytes of a video, and then nothing more.
    Stalls(usize),
    /// No answer at all.
    Silent,
    Moved(String),
}

pub struct Setup {
    pub dir: tempfile::TempDir,
    pub out: PathBuf,
    pub origin: String,
    pages: Pages,
    asked: Arc<Mutex<Vec<String>>>,
}

type Pages = Arc<Mutex<HashMap<String, Page>>>;

/// The release file of yt-dlp for this computer, if there is one.
fn ytdlp_asset() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", _) => Some("yt-dlp_macos.zip"),
        ("linux", "x86_64") => Some("yt-dlp_linux"),
        ("linux", "aarch64") => Some("yt-dlp_linux_aarch64"),
        _ => None,
    }
}

impl Setup {
    pub fn new(pages: &[(&str, Page)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let here = dir.path().to_str().unwrap();
        let ytdlp = ytdlp_script(here, YTDLP_VERSION, "nothing");
        for (name, script) in [
            ("ffmpeg", FFMPEG),
            ("whisper-cli", WHISPER),
            ("yt-dlp", ytdlp.as_str()),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, script.replace("HERE", here)).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(dir.path().join("heard.json"), SPEECH).unwrap();
        std::fs::write(dir.path().join("ggml-tiny.bin"), "model").unwrap();
        std::fs::write(dir.path().join("ggml-tiny.en.bin"), "model").unwrap();
        // Ten seconds of the sound Whisper hears.
        std::fs::write(dir.path().join("wav_bytes"), "320000").unwrap();
        std::fs::write(dir.path().join("picture_bytes"), "5000").unwrap();
        let pages: Pages = Arc::new(Mutex::new(
            pages
                .iter()
                .map(|(path, page)| ((*path).to_string(), page.clone()))
                .collect(),
        ));
        let (origin, asked) = serve(pages.clone());
        let setup = Self {
            out: dir.path().join("out"),
            dir,
            origin,
            pages,
            asked,
        };
        setup.scenes(120, &[]);
        setup
    }

    /// A video of this length, whose picture changes at these seconds.
    pub fn scenes(&self, length_s: u32, changes_s: &[u32]) {
        let printed: String = (0..=length_s)
            .map(|at| {
                let score = if changes_s.contains(&at) { 0.9 } else { 0.01 };
                format!("frame:{at} pts:{at} pts_time:{at}\nlavfi.scene_score={score}\n")
            })
            .collect();
        std::fs::write(self.dir.path().join("scenes"), printed).unwrap();
    }

    pub fn write(&self, name: &str, text: &str) {
        std::fs::write(self.dir.path().join(name), text).unwrap();
    }

    pub fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(name)).unwrap_or_default()
    }

    /// The paths the site was asked for since the last time.
    pub fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }

    /// Everything in the output folder, hidden files too.
    pub fn saved(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.out)
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    pub fn link(&self, path: &str) -> String {
        format!("{}{path}", self.origin)
    }

    pub fn whisper(&self) -> [String; 4] {
        self.whisper_with("ggml-tiny.bin")
    }

    pub fn whisper_with(&self, model: &str) -> [String; 4] {
        let path = |name: &str| self.dir.path().join(name).display().to_string();
        [
            "--whisper".into(),
            path("whisper-cli"),
            "--whisper-model".into(),
            path(model),
        ]
    }

    pub fn ytdlp(&self) -> [String; 2] {
        let path = self.dir.path().join("yt-dlp");
        ["--yt-dlp".into(), path.display().to_string()]
    }

    /// Let the yt-dlp on this computer be an old one, which sites refuse
    /// this option, and publish `latest`, which works, as the newest release.
    /// False where yt-dlp has no release for this computer.
    pub fn outdate_ytdlp(&self, broken: &str, latest: &str) -> bool {
        let Some(asset) = ytdlp_asset() else {
            return false;
        };
        let here = self.dir.path();
        let script = |version, broken| ytdlp_script(here.to_str().unwrap(), version, broken);
        std::fs::write(here.join("yt-dlp"), script("2026.01.01", broken)).unwrap();
        let mut release = script(latest, "nothing").into_bytes();
        if let Some(entry) = asset.strip_suffix(".zip") {
            let folder = here.join("release");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(entry), release).unwrap();
            let zip = here.join(asset);
            let mut ditto = Command::new("/usr/bin/ditto");
            ditto.args(["-c", "-k"]).arg(&folder).arg(&zip);
            assert!(ditto.status().unwrap().success());
            release = std::fs::read(zip).unwrap();
        }
        let sum: String = Sha256::digest(&release)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let at = |name: &str| format!("/releases/download/{latest}/{name}");
        let sums = at("SHA2-256SUMS");
        let list = format!("{sum}  {asset}\n").into_bytes();
        for (path, page) in [
            (
                "/releases/latest/download/SHA2-256SUMS".into(),
                Page::Moved(sums.clone()),
            ),
            (sums, Page::Is("text/plain", list)),
            (at(asset), Page::Is("application/octet-stream", release)),
        ] {
            self.pages.lock().unwrap().insert(path, page);
        }
        true
    }

    /// `pawket ingest` as someone runs it who has the programs on PATH.
    pub fn run_finding_programs(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pawket"));
        command
            .env_clear()
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.dir.path().display()),
            )
            .env("PAWKET_BENCH_FIXTURE_ORIGIN", &self.origin)
            .args(["--yt-dlp-releases", &self.link("/releases/")])
            .arg("--yt-dlp-dir")
            .arg(self.dir.path().join("tools"))
            .args(["ingest", "-o"])
            .arg(&self.out)
            .args(args);
        command.output().unwrap()
    }

    /// Pawket with only the programs a test gives it, and FFmpeg.
    pub fn pawket(&self, ffmpeg: &Path) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pawket"));
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("PAWKET_BENCH_FIXTURE_ORIGIN", &self.origin)
            .args(["--no-detect", "--no-yt-dlp-update", "--ffmpeg"])
            .arg(ffmpeg);
        command
    }

    pub fn fake_ffmpeg(&self) -> PathBuf {
        self.dir.path().join("ffmpeg")
    }

    /// `pawket ingest` with these arguments.
    pub fn run<I: IntoIterator<Item = S>, S: AsRef<std::ffi::OsStr>>(&self, args: I) -> Output {
        self.pawket(&self.fake_ffmpeg())
            .args(["ingest", "-o"])
            .arg(&self.out)
            .args(args)
            .output()
            .unwrap()
    }

    pub fn ingest<I: IntoIterator<Item = S>, S: AsRef<std::ffi::OsStr>>(&self, args: I) -> Value {
        read_json(&self.run(args))
    }

    /// The message of an ingest that fails.
    pub fn fails<I: IntoIterator<Item = S>, S: AsRef<std::ffi::OsStr>>(&self, args: I) -> String {
        let done = self.run(args);
        assert!(!done.status.success(), "it worked");
        String::from_utf8(done.stderr).unwrap()
    }

    /// Start `pawket mcp` with these options.
    pub fn mcp(&self, options: &[&str]) -> Mcp {
        let mut child = self
            .pawket(&self.fake_ffmpeg())
            .args(self.whisper())
            .args(["mcp", "-o"])
            .arg(&self.out)
            .args(options)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (send, answers) = mpsc::channel();
        let output = BufReader::new(child.stdout.take().unwrap());
        std::thread::spawn(move || {
            for line in output.lines().map_while(Result::ok) {
                let _ = send.send(serde_json::from_str::<Value>(&line).unwrap());
            }
        });
        let mut mcp = Mcp {
            input: child.stdin.take(),
            child,
            answers,
            last: 0,
        };
        let hello = json!({
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"},
        });
        let id = mcp.send("initialize", hello);
        mcp.answer(id);
        mcp.notify("notifications/initialized", json!({}));
        mcp
    }
}

fn ytdlp_script(here: &str, version: &str, broken: &str) -> String {
    YTDLP
        .replace("HERE", here)
        .replace("VERSION", version)
        .replace("BROKEN", broken)
}

pub fn read_json(done: &Output) -> Value {
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    serde_json::from_slice(&done.stdout).unwrap()
}

/// A client of `pawket mcp`.
pub struct Mcp {
    pub child: Child,
    input: Option<ChildStdin>,
    answers: mpsc::Receiver<Value>,
    last: u64,
}

impl Mcp {
    fn write(&mut self, message: Value) {
        writeln!(self.input.as_mut().unwrap(), "{message}").unwrap();
    }

    fn send(&mut self, method: &str, params: Value) -> u64 {
        self.last += 1;
        let id = self.last;
        self.write(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    pub fn notify(&mut self, method: &str, params: Value) {
        self.write(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn answer(&self, id: u64) -> Value {
        loop {
            let answer = self.answers.recv_timeout(PATIENCE).unwrap();
            if answer["id"] == id {
                return answer["result"].clone();
            }
        }
    }

    /// Start a tool call without waiting for its answer.
    pub fn start(&mut self, tool: &str, arguments: Value) -> u64 {
        self.send("tools/call", json!({"name": tool, "arguments": arguments}))
    }

    /// Call a tool: its result, or its error with `code` and `message`.
    pub fn call(&mut self, tool: &str, arguments: Value) -> Result<Value, Value> {
        let id = self.start(tool, arguments);
        let answer = self.answer(id);
        let content = answer["structuredContent"].clone();
        match answer["isError"].as_bool() {
            Some(true) => Err(content["error"].clone()),
            _ => Ok(content),
        }
    }

    /// The code an ingest of this link is refused with.
    pub fn refused(&mut self, arguments: Value) -> String {
        let error = self.call("pawket_ingest", arguments).unwrap_err();
        error["code"].as_str().unwrap().to_string()
    }

    pub fn used(&mut self) -> Value {
        self.call("pawket_capabilities", json!({})).unwrap()["limits"]["used"].clone()
    }

    /// End the session as a client does: by closing its side.
    pub fn close(&mut self) {
        self.input = None;
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Wait until something is so.
pub fn until(what: &str, mut so: impl FnMut() -> bool) {
    let start = Instant::now();
    while !so() {
        assert!(start.elapsed() < PATIENCE, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What `ps` says a process is doing. Empty once nothing is left of it.
fn state(pid: &str) -> String {
    let ps = Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    String::from_utf8(ps.stdout).unwrap().trim().to_string()
}

/// Whether a process still works. One that has ended stays listed as `Z`
/// until its parent asks how it went. On Linux, Tokio asks for a dropped
/// process only when the server next has something to do.
pub fn is_running(pid: &str) -> bool {
    let state = state(pid);
    !state.is_empty() && !state.starts_with('Z')
}

/// Whether anything is left of a process, even just its entry.
pub fn is_listed(pid: &str) -> bool {
    !state(pid).is_empty()
}

fn serve(pages: Pages) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (pages, log) = (pages.clone(), log.clone());
            std::thread::spawn(move || answer(stream, &pages, &log));
        }
    });
    (origin, asked)
}

/// One request, one answer, one connection.
fn answer(
    mut stream: TcpStream,
    pages: &Mutex<HashMap<String, Page>>,
    log: &Mutex<Vec<String>>,
) -> Option<()> {
    let mut lines = BufReader::new(stream.try_clone().ok()?).lines();
    let request = lines.next()?.ok()?;
    let mut range = None;
    for line in lines.map_while(Result::ok).take_while(|l| !l.is_empty()) {
        let line = line.to_ascii_lowercase();
        if let Some(from) = line.strip_prefix("range: bytes=") {
            let (from, to) = from.split_once('-')?;
            range = Some((from.parse::<usize>().ok()?, to.parse::<usize>().ok()));
        }
    }
    let mut words = request.split(' ');
    let (method, path) = (words.next()?, words.next()?);
    log.lock().unwrap().push(path.to_string());
    let head = |status: &str, kind: &str, length: usize, more: &str| {
        format!(
            "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {length}\r\n\
             {more}connection: close\r\n\r\n"
        )
    };
    let page = pages.lock().unwrap().get(path).cloned();
    match page {
        None => stream
            .write_all(head("404 Not Found", "text/plain", 0, "").as_bytes())
            .ok(),
        Some(Page::Is(kind, body)) => {
            let last = body.len().saturating_sub(1);
            let (from, to) = range.map_or((0, last), |(from, to)| (from, to.unwrap_or(last)));
            let (from, to) = (from.min(last), to.min(last));
            let part = &body[from..body.len().min(to + 1)];
            let more = format!("content-range: bytes {from}-{to}/{}\r\n", body.len());
            let head = match range {
                Some(_) => head("206 Partial Content", kind, part.len(), &more),
                None => head("200 OK", kind, part.len(), ""),
            };
            stream.write_all(head.as_bytes()).ok()?;
            (method != "HEAD").then(|| stream.write_all(part).ok())?
        }
        Some(Page::Stalls(bytes)) => {
            let whole = head("200 OK", "video/mp4", bytes * 2, "");
            stream.write_all(whole.as_bytes()).ok()?;
            let mut body = b"\0\0\0\x20ftypisom".to_vec();
            body.resize(bytes, 0);
            stream.write_all(&body).ok()?;
            // Until the other side has gone.
            stream.read(&mut [0]).ok().map(|_| ())
        }
        Some(Page::Silent) => stream.read(&mut [0]).ok().map(|_| ()),
        Some(Page::Moved(to)) => {
            let to = format!("location: {to}\r\n");
            let head = head("302 Found", "text/plain", 0, &to);
            stream.write_all(head.as_bytes()).ok()
        }
    }
}
