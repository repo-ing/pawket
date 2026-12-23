//! Speech in a saved file, turned into timed text by whisper.cpp on this
//! computer.
//!
//! Whisper is a program the operator installs, like FFmpeg and yt-dlp, with
//! a model file they chose. FFmpeg turns the sound into the one kind of WAV
//! Whisper reads, and Whisper gets it as an opened file, so it never sees a
//! link or a path from a site. Nothing leaves the computer.

use crate::captions::{main_language, Segment};
use crate::ytdlp::process::{read_capped, Run};
use crate::{Engine, PawketError, Result};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, sync::Semaphore, time::timeout};

/// 16,000 samples a second of 16 bits, mono: what Whisper listens to.
const WAV_BYTES_PER_MS: u64 = 32;
const WAV_ARGS: [&str; 10] = [
    "-map",
    "0:a:0",
    "-ac",
    "1",
    "-ar",
    "16000",
    "-c:a",
    "pcm_s16le",
    "-f",
    "wav",
];
/// Whisper may take this long to load its model, plus `PACE` times the
/// length of the sound. On most computers it is faster than the sound.
const LOADING_TIME: Duration = Duration::from_secs(5 * 60);
const PACE: u32 = 3;
/// How long Whisper may linger after closing its output.
const EXIT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_JSON_BYTES: u64 = 64 * 1024 * 1024;
const MAX_STDERR_BYTES: usize = 64 * 1024;
/// Longest line of Whisper's own words in an error.
const MAX_REASON_CHARS: usize = 160;
/// The result's name in a folder of its own, without `.json`.
const RESULT: &str = "speech";
/// The languages Whisper's models know, by the codes `-l` takes.
const LANGUAGES: &str = "en zh de es ru ko fr ja pt tr pl ca nl ar sv it id hi fi vi he uk el ms \
    cs ro da hu ta no th ur hr bg lt la mi ml cy sk te fa lv bn sr az sl kn et mk br eu is hy ne \
    mn bs kk sq sw gl mr pa si km sn yo so af oc ka be tg sd gu am yi lo uz fo ht ps tk nn mt sa \
    lb my bo tl mg as tt haw ln ha ba jw su yue";

/// A whisper.cpp program and model. Clones share the turn.
#[derive(Clone, Debug)]
pub(crate) struct Whisper {
    executable: PathBuf,
    model: PathBuf,
    /// One run at a time: each uses most of the computer and a lot of memory.
    turn: Arc<Semaphore>,
}

/// What was said in a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Speech {
    /// The language Whisper heard, or was told.
    pub lang: String,
    /// Empty when nobody speaks.
    pub segments: Vec<Segment>,
    /// How much of the file was listened to.
    pub heard_ms: u64,
}

impl Whisper {
    /// Models with `.en` in their name, such as `ggml-base.en-q5_1.bin`,
    /// know only English and write other languages down as nonsense.
    fn only_english(&self) -> bool {
        self.model_name()
            .split('.')
            .skip(1)
            .any(|part| part == "en" || part.starts_with("en-"))
    }

    fn model_name(&self) -> String {
        let name = self.model.file_name().unwrap_or_default().to_string_lossy();
        name.strip_suffix(".bin").unwrap_or(&name).to_string()
    }

    /// Whisper's code for a language such as `pt-BR`, if this model has it.
    fn code(&self, lang: &str) -> Option<&'static str> {
        let wanted = main_language(lang);
        LANGUAGES
            .split_ascii_whitespace()
            .find(|known| *known == wanted)
            .filter(|known| *known == "en" || !self.only_english())
    }
}

impl Engine {
    /// Transcribe speech with this whisper.cpp program (`whisper-cli`) and
    /// model file. It takes both; one that is given must exist. Whether they
    /// work shows on first use, because loading a model is slow.
    pub fn with_whisper(
        mut self,
        executable: Option<PathBuf>,
        model: Option<PathBuf>,
    ) -> Result<Self> {
        let executable = existing_file(executable, "whisper-cli")?;
        let model = existing_file(model, "Whisper model")?;
        self.whisper = executable.zip(model).map(|(executable, model)| Whisper {
            executable,
            model,
            turn: Arc::new(Semaphore::new(1)),
        });
        Ok(self)
    }

    /// Whether speech can be transcribed: it takes Whisper, and FFmpeg to
    /// read the sound.
    pub fn can_transcribe(&self) -> bool {
        self.whisper.is_some() && self.can_convert()
    }

    /// The configured Whisper model's name, such as `ggml-base.en`.
    pub fn speech_model(&self) -> Option<String> {
        self.whisper.as_ref().map(Whisper::model_name)
    }

    /// Whether the configured model knows this language.
    pub fn transcribes(&self, lang: &str) -> bool {
        self.whisper
            .as_ref()
            .is_some_and(|whisper| whisper.code(lang).is_some())
    }

    /// Write down what is said in the first `limit_ms` of a saved file. A
    /// language the model doesn't know, or none, means Whisper works it out.
    /// Temporary files go in `directory`. Waits its turn when another file
    /// is being transcribed; dropping the future stops Whisper.
    pub async fn transcribe(
        &self,
        source: &Path,
        directory: &Path,
        lang: Option<&str>,
        limit_ms: u64,
    ) -> Result<Speech> {
        let whisper = self
            .whisper
            .as_ref()
            .ok_or_else(|| PawketError::SpeechUnavailable("Whisper isn’t set up.".into()))?;
        let lang = match lang.and_then(|lang| whisper.code(lang)) {
            Some(code) => code,
            None if whisper.only_english() => "en",
            None => "auto",
        };
        let only_start = ["-t".to_string(), format!("{limit_ms}ms")];
        let (wav, bytes) = self
            .encode(source, directory, &only_start, &WAV_ARGS.map(String::from))
            .await?;
        let heard_ms = bytes / WAV_BYTES_PER_MS;
        let work = tempfile::tempdir_in(directory)?;
        let _turn = whisper
            .turn
            .acquire()
            .await
            .map_err(|_| failed("Pawket is stopping."))?;
        let sound = tokio::fs::File::open(&wav).await?.into_std().await;
        let mut command = Command::new(&whisper.executable);
        command
            // The result goes to a relative name, so no path of this
            // computer has to survive Whisper's own handling of names.
            .current_dir(work.path())
            .arg("-m")
            .arg(&whisper.model)
            .args(["-l", lang, "-np", "-oj", "-of", RESULT, "-f", "-"])
            .stdin(Stdio::from(sound))
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let limit = LOADING_TIME + Duration::from_millis(heard_ms) * PACE;
        run(command, limit).await?;
        let (lang, segments) = parse(&read_result(work.path()).await?)?;
        Ok(Speech {
            lang,
            segments,
            heard_ms,
        })
    }
}

/// The file's full path, since Whisper runs in another folder. Links are not
/// followed: a model in a download cache is often a link to a file without
/// a telling name, and the name says what the model knows.
fn existing_file(path: Option<PathBuf>, what: &str) -> Result<Option<PathBuf>> {
    let Some(path) = path else { return Ok(None) };
    let found = std::path::absolute(&path).ok();
    match found.filter(|found| found.is_file()) {
        Some(found) => Ok(Some(found)),
        None => Err(PawketError::SpeechUnavailable(format!(
            "there is no {what} at {}.",
            path.display()
        ))),
    }
}

fn failed(reason: &str) -> PawketError {
    PawketError::SpeechFailed(reason.into())
}

/// Run Whisper to its end. Dropping this stops it and anything it started.
async fn run(command: Command, limit: Duration) -> Result<()> {
    let start = |_| failed("whisper-cli didn’t start. Check the --whisper path.");
    let mut run = Run::spawn(command).map_err(start)?;
    let stderr = run.stderr().map_err(start)?;
    let (said, _) = timeout(limit, read_capped(stderr, MAX_STDERR_BYTES))
        .await
        .map_err(|_| failed("Whisper took too long. A smaller model is faster."))?;
    let status = run
        .finish(EXIT_TIMEOUT)
        .await
        .map_err(|_| failed("Whisper didn’t finish."))?;
    if status.success() {
        return Ok(());
    }
    Err(failed(&format!(
        "Whisper stopped with an error. Check that --whisper-model is a whisper.cpp model. ({})",
        reason(&String::from_utf8_lossy(&said))
    )))
}

/// The line of Whisper's log that says what went wrong.
fn reason(log: &str) -> String {
    let lines = || log.lines().map(str::trim).filter(|line| !line.is_empty());
    let line = lines()
        .rfind(|line| line.contains("error"))
        .or_else(|| lines().next_back())
        .unwrap_or("no details");
    line.chars().take(MAX_REASON_CHARS).collect()
}

async fn read_result(work: &Path) -> Result<Vec<u8>> {
    let unread = |_| failed("Whisper finished without a result.");
    let file = tokio::fs::File::open(work.join(format!("{RESULT}.json")))
        .await
        .map_err(unread)?;
    let mut json = Vec::new();
    file.take(MAX_JSON_BYTES + 1)
        .read_to_end(&mut json)
        .await
        .map_err(unread)?;
    if json.len() as u64 > MAX_JSON_BYTES {
        return Err(failed("Whisper’s result is too big to read."));
    }
    Ok(json)
}

#[derive(Deserialize)]
struct Output {
    result: Heard,
    #[serde(default)]
    transcription: Vec<Piece>,
}

#[derive(Deserialize)]
struct Heard {
    language: String,
}

#[derive(Deserialize)]
struct Piece {
    offsets: Offsets,
    text: String,
}

#[derive(Deserialize)]
struct Offsets {
    from: i64,
    to: i64,
}

/// The language and segments of `whisper-cli -oj`. A character split over
/// two segments leaves broken UTF-8 in both, so the bytes are read loosely.
/// No segments when all there is are notes such as `[BLANK_AUDIO]`.
fn parse(json: &[u8]) -> Result<(String, Vec<Segment>)> {
    let output: Output = serde_json::from_str(&String::from_utf8_lossy(json))
        .map_err(|_| failed("Whisper’s result couldn’t be read."))?;
    let mut segments: Vec<Segment> = output
        .transcription
        .into_iter()
        .map(|piece| {
            let start_ms = piece.offsets.from.max(0) as u64;
            Segment {
                start_ms,
                end_ms: (piece.offsets.to.max(0) as u64).max(start_ms),
                text: piece.text.split_whitespace().collect::<Vec<_>>().join(" "),
            }
        })
        .filter(|segment| !segment.text.is_empty())
        .collect();
    if !segments.iter().any(|segment| has_words(&segment.text)) {
        segments.clear();
    }
    segments.sort_by_key(|segment| segment.start_ms);
    Ok((output.result.language, segments))
}

/// Whether there is more than notes on the sound, such as `[Music]`,
/// `(applause)`, `*laughs*` and `♪`.
fn has_words(text: &str) -> bool {
    let mut closing = None;
    text.chars().any(|c| match (closing, c) {
        (Some(end), _) => {
            if c == end {
                closing = None;
            }
            false
        }
        (None, '[') => {
            closing = Some(']');
            false
        }
        (None, '(') => {
            closing = Some(')');
            false
        }
        (None, '*') => {
            closing = Some('*');
            false
        }
        (None, _) => c.is_alphanumeric(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What whisper.cpp wrote for a French recording, shortened, with one
    /// broken character put in.
    const FRENCH: &[u8] = b"{\"systeminfo\":\"x\",\"model\":{\"type\":\"tiny\"},\
        \"result\":{\"language\":\"fr\"},\"transcription\":[\
        {\"timestamps\":{\"from\":\"00:00:00,000\",\"to\":\"00:00:04,640\"},\
         \"offsets\":{\"from\":0,\"to\":4640},\"text\":\" Bonjour \xc3\xa0 tous,\"},\
        {\"offsets\":{\"from\":4640,\"to\":4000},\"text\":\" caf\xc3\"},\
        {\"offsets\":{\"from\":5000,\"to\":6000},\"text\":\"  \"},\
        {\"offsets\":{\"from\":6000,\"to\":7000},\"text\":\" [Musique]\"}]}";

    fn whisper(model: &str) -> Whisper {
        Whisper {
            executable: "whisper-cli".into(),
            model: model.into(),
            turn: Arc::new(Semaphore::new(1)),
        }
    }

    #[test]
    fn reads_whispers_json_with_its_times() {
        let (lang, segments) = parse(FRENCH).unwrap();
        assert_eq!(lang, "fr");
        let read: Vec<_> = segments
            .iter()
            .map(|s| (s.start_ms, s.end_ms, s.text.as_str()))
            .collect();
        assert_eq!(
            read,
            [
                (0, 4640, "Bonjour à tous,"),
                (4640, 4640, "caf\u{fffd}"),
                (6000, 7000, "[Musique]"),
            ]
        );
        assert!(parse(b"{}").is_err());
        assert!(parse(b"usage: whisper-cli").is_err());
    }

    #[test]
    fn notes_on_the_sound_are_not_speech() {
        for silent in ["[BLANK_AUDIO]", "(soft music) ♪♪", "*sighs* ...", ""] {
            let json = format!(
                r#"{{"result":{{"language":"en"}},"transcription":[{{"offsets":{{"from":0,"to":9}},"text":" {silent}"}}]}}"#
            );
            assert_eq!(parse(json.as_bytes()).unwrap().1, [], "{silent}");
        }
        assert!(has_words("[Music] Hello") && has_words("你好") && has_words("(laughs) 42"));
    }

    #[test]
    fn models_know_their_languages() {
        for model in ["/m/ggml-base.en.bin", "/m/ggml-small.en-q5_1.bin"] {
            let english = whisper(model);
            assert!(english.only_english(), "{model}");
            assert_eq!(
                (english.code("en-US"), english.code("fr")),
                (Some("en"), None)
            );
        }
        let any = whisper("/m.en/ggml-large-v3-turbo.bin");
        assert!(!any.only_english());
        assert_eq!(any.model_name(), "ggml-large-v3-turbo");
        assert_eq!(
            (any.code("pt-BR"), any.code("zh_Hans")),
            (Some("pt"), Some("zh"))
        );
        // Only Whisper's own codes ever reach its command line.
        for odd in ["", "--help", "tlh", "en fr", "auto"] {
            assert_eq!(any.code(odd), None, "{odd}");
        }
    }

    #[test]
    fn an_error_quotes_the_line_that_explains_it() {
        assert_eq!(
            reason("whisper_init: loading\nerror: failed to initialize whisper context\n\n"),
            "error: failed to initialize whisper context"
        );
        assert_eq!(
            reason("dyld: Library not loaded\n"),
            "dyld: Library not loaded"
        );
        assert_eq!(reason(""), "no details");
        assert_eq!(reason(&"x".repeat(900)).len(), MAX_REASON_CHARS);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_model_keeps_its_own_name() {
        let folder = tempfile::tempdir().unwrap();
        let (blob, link) = (
            folder.path().join("a03779c86df3"),
            folder.path().join("ggml-base.en.bin"),
        );
        std::fs::write(&blob, "model").unwrap();
        std::os::unix::fs::symlink(&blob, &link).unwrap();
        let engine = Engine::new()
            .unwrap()
            .with_whisper(std::env::current_exe().ok(), Some(link))
            .unwrap();
        assert_eq!(engine.speech_model().as_deref(), Some("ggml-base.en"));
        assert!(!engine.transcribes("fr"));
    }

    #[test]
    fn missing_files_are_named() {
        let here = std::env::current_exe().unwrap();
        let error = Engine::new()
            .unwrap()
            .with_whisper(None, Some("/nowhere/ggml-base.bin".into()))
            .unwrap_err();
        assert_eq!(error.code(), "speech_unavailable");
        assert!(error.to_string().contains("ggml-base.bin"), "{error}");
        let engine = Engine::new()
            .unwrap()
            .with_whisper(Some(here.clone()), Some(here.clone()))
            .unwrap();
        assert!(engine.speech_model().is_some());
        // Without FFmpeg there is no sound to give it.
        assert!(!engine.can_transcribe());
        // The program alone can't transcribe, but isn't a mistake.
        let engine = engine.with_whisper(Some(here), None).unwrap();
        assert_eq!(engine.speech_model(), None);
    }
}
