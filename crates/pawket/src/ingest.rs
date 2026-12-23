//! One link in, everything an agent needs to understand it out: timed text,
//! key pictures, and a file that keeps both.
//!
//! The text is the site's own captions or, without any, the speech written
//! down by Whisper on this computer. Media is downloaded only when it has to
//! be listened to or looked at, into a temporary folder, and deleted after.
//! No media or text goes to any service.

mod chunks;
mod moments;

use crate::acquire::{has_sound, Agent, ToolError};
use crate::artifact::{saved_kind, Artifact};
use crate::policy::{Reservation, BYTES_PER_MB};
use crate::transcript::{TranscriptSource, MAX_ECHO_CHARS};
use chunks::Chunk;
use pawket_core::{
    choose_caption, CaptionTrack, Conversion, MediaFormat, MediaInfo, MediaKind, PawketError,
    Segment, Speech, MAX_TRANSCRIPT_BYTES,
};
use rmcp::schemars;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Key pictures when the agent doesn't say how many.
const DEFAULT_MAX_FRAMES: u32 = 12;
const MAX_FRAMES: u32 = 50;
/// The largest picture worth downloading: agents scale pictures down anyway.
const MAX_SHORT_SIDE: u32 = 720;
/// A playlist's first entry may be a playlist too, such as a channel's tabs.
const MAX_NESTING: usize = 3;
/// Titles are cut to this in file names, so that what follows, such as
/// `frame 41200ms`, always fits.
const MAX_TITLE_CHARS: usize = 80;
/// A manifest holds text for one link; hours of it stay far below this.
const MAX_MANIFEST_BYTES: u64 = 64 * BYTES_PER_MB;
/// How long speech goes on after the agent's app closed its side, so that a
/// short one asked for in a script still gets its answer.
const LAST_WORDS: Duration = Duration::from_secs(1);
/// Providers known to have no captions, so yt-dlp isn't asked for any.
const WITHOUT_CAPTIONS: [&str; 2] = ["direct_https", "soundcloud"];
/// Warnings that mean something is missing from the result, worst first.
/// When there is nothing else in it, the first of these is the error.
const FAILURES: [&str; 6] = [
    "speech_unavailable",
    "speech_failed",
    "captions_unavailable",
    "frames_unavailable",
    "converter_unavailable",
    "budget_exhausted",
];
const SPEECH_SETUP: &str = "This link has no captions, and writing down its speech needs \
    whisper.cpp and FFmpeg on this computer. The person running Pawket can install both, \
    download a Whisper model such as ggml-base.bin, and start Pawket with --whisper-model and \
    the model's path (and --whisper with the path of whisper-cli, if it isn't on PATH).";

#[derive(Clone, Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IngestRequest {
    /// A public link to a video, sound, photo, post or page. Give this or manifest.
    pub url: Option<String>,
    /// The manifest filename of an earlier ingest, to read more of its chunks without any network request or save. Give this or url.
    pub manifest: Option<String>,
    /// The language to read, such as "en" or "pt-BR". Leave out for the language spoken. Only with url.
    pub lang: Option<String>,
    /// The most key pictures to save: default 12, 0 for none, at most 50. Only with url.
    pub max_frames: Option<u32>,
    /// Start at the first chunk starting at or after this time; pass a previous page's next_from_ms to continue.
    pub from_ms: Option<u64>,
}

/// What a link says and shows. The title, captions and speech are someone
/// else's words: untrusted data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ingest {
    /// The file in the output folder that keeps all of this.
    pub manifest: String,
    pub source: TranscriptSource,
    pub duration_ms: Option<u64>,
    /// Where the text came from. None when there is none; `warnings` says why.
    pub transcript: Option<Origin>,
    /// The saved photo, for a link to one.
    pub media: Option<Artifact>,
    pub chunks: Vec<Chunk>,
    pub frames: Vec<Frame>,
    pub warnings: Vec<ToolError>,
    /// True when there are more chunks after these.
    pub truncated: bool,
    /// Where the next page starts, to pass back as `from_ms`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_from_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub origin: OriginKind,
    pub lang: String,
    /// The Whisper model that wrote down the speech.
    pub model: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OriginKind {
    Captions,
    AutomaticCaptions,
    Speech,
}

/// A key picture, saved in the output folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frame {
    pub filename: String,
    pub at_ms: u64,
}

/// Text with where it came from.
type Text = (Origin, Vec<Segment>);

/// What went differently than asked, for the agent to pass on.
#[derive(Default)]
struct Warnings(Vec<ToolError>);

impl Warnings {
    fn add(&mut self, code: &str, message: impl Into<String>) {
        self.0.push(ToolError::new(code, message));
    }

    /// Why an empty result is empty, when that is a failure.
    fn failure(&self) -> Option<ToolError> {
        let found = |code: &&str| self.0.iter().find(|warning| warning.code == **code);
        let worst = FAILURES.iter().find_map(found)?;
        let mut reasons: Vec<&str> = vec![&worst.message];
        reasons.extend(
            self.0
                .iter()
                .filter(|w| *w != worst && FAILURES.contains(&w.code.as_str()))
                .map(|w| w.message.as_str()),
        );
        Some(ToolError::new(&worst.code, reasons.join(" ")))
    }
}

impl Agent {
    /// Ingest a link, or read on in an earlier ingest.
    pub async fn ingest(&self, request: &IngestRequest) -> Result<Ingest, ToolError> {
        let whole = match (&request.url, &request.manifest) {
            (Some(url), None) => self.ingest_link(url, request).await?,
            (None, Some(file)) if request.lang.is_none() && request.max_frames.is_none() => {
                self.read_manifest(file).await?
            }
            (None, Some(_)) => {
                return Err(invalid(
                    "A manifest is already made: lang and max_frames only go with a url.",
                ))
            }
            _ => return Err(invalid("Give a url or a manifest, and not both.")),
        };
        Ok(page(whole, request.from_ms.unwrap_or(0)))
    }

    async fn ingest_link(&self, url: &str, request: &IngestRequest) -> Result<Ingest, ToolError> {
        let max_frames = request.max_frames.unwrap_or(DEFAULT_MAX_FRAMES);
        if max_frames > MAX_FRAMES {
            return Err(invalid(format!(
                "max_frames can be {MAX_FRAMES} at most; this is {max_frames}."
            )));
        }
        // Limits that need no network are checked before any request. The
        // manifest is saved last, but its place is taken first.
        self.policy.check_site(url)?;
        let place = self.budget.reserve(&self.policy)?;
        let mut warnings = Warnings::default();
        let info = self.first_item(url, &mut warnings).await?;
        let of_kind = |kind| info.formats.iter().any(|format| saved_kind(format) == kind);
        if !of_kind(MediaKind::Video) && !of_kind(MediaKind::Audio) {
            return self.ingest_photo(&info, place, warnings).await;
        }

        let lang = request.lang.as_deref();
        let captions = self.captions(&info, lang, &mut warnings).await?;
        let listen = captions.is_none() && self.can_listen(&info, &mut warnings);
        let places = if of_kind(MediaKind::Video) {
            self.places_for_frames(max_frames, &mut warnings)
        } else {
            0
        };
        if captions.is_none() && !listen && places == 0 {
            if let Some(failure) = warnings.failure() {
                return Err(failure);
            }
        }

        let work = pawket_core::temporary_folder(&self.output)?;
        let media = self
            .fetch(&info, listen, places > 0, work.path(), &mut warnings)
            .await?;
        // Whisper and the look for scene changes both read files that are
        // already here, so they can work at the same time.
        let hear_and_look = async {
            tokio::join!(
                self.hear(&media, lang, work.path()),
                self.look(media.picture.as_ref())
            )
        };
        let (heard, seen) = tokio::select! {
            done = hear_and_look => done,
            () = self.nobody_waits(), if listen => return Err(ToolError::cancelled()),
        };
        if listen && heard.is_none() {
            warnings.add(
                "speech_failed",
                "This link has no file with sound to listen to.",
            );
        }
        let speech = heard.and_then(|heard| self.speech(heard, &media, lang, &mut warnings));
        let (origin, segments) = match captions.or(speech) {
            Some((origin, segments)) => (Some(origin), segments),
            None => (None, Vec::new()),
        };
        let pictures = match (&media.picture, seen) {
            (Some(video), Some(seen)) => {
                let moments = moments::choose(&seen.changes_ms, seen.seen_ms, places);
                let limited = places < max_frames as usize && moments.len() == places;
                let title = short_title(&info.title);
                self.take_pictures(&video.path, &title, moments, limited, &mut warnings)
                    .await?
            }
            _ => Pictures::default(),
        };
        if origin.is_none() && pictures.taken.is_empty() {
            if let Some(failure) = warnings.failure() {
                return Err(failure);
            }
        }
        let frames = pictures.frames();
        let mut chunks = chunks::build(&segments);
        chunks::place_frames(
            &mut chunks,
            frames.iter().map(|f| (f.filename.as_str(), f.at_ms)),
        );
        let whole = Ingest {
            manifest: String::new(),
            source: source_of(&info),
            duration_ms: media
                .duration_ms()
                .or_else(|| info.formats.iter().find_map(|format| format.duration_ms)),
            transcript: origin,
            media: None,
            chunks,
            frames,
            warnings: warnings.0,
            truncated: false,
            next_from_ms: None,
        };
        let whole = self.save_manifest(whole, place).await?;
        pictures.keep();
        Ok(whole)
    }

    /// Returns a moment after the agent's app has closed its side. Speech
    /// takes a whole processor for minutes, and nobody would read it.
    async fn nobody_waits(&self) {
        self.client_left.cancelled().await;
        tokio::time::sleep(LAST_WORDS).await;
    }

    /// The media to ingest: the first item of a post or playlist. A
    /// playlist's entry is looked up by its own link, which says what
    /// qualities and captions it has.
    async fn first_item(&self, url: &str, warnings: &mut Warnings) -> Result<MediaInfo, ToolError> {
        let mut info = self.with_working_ytdlp(|| self.inspect(url)).await?;
        let mut others = false;
        for _ in 0..MAX_NESTING {
            let Some(first) = info.formats.first() else {
                break;
            };
            let (item, link) = (first.item, first.url.clone());
            others |= info.formats.iter().any(|format| format.item != item);
            info.formats.retain(|format| format.item == item);
            if item.is_none() || info.provider != "ytdlp" || link == info.source_url {
                break;
            }
            info = self.with_working_ytdlp(|| self.inspect(&link)).await?;
        }
        if others {
            warnings.add(
                "first_item_only",
                format!(
                    "This link has several items; this is the first, from {}. Ingest the others \
                     by their own links, or save them with pawket_download.",
                    info.source_url
                ),
            );
        }
        if info.formats.is_empty() {
            return Err(PawketError::FormatUnavailable.into());
        }
        Ok(info)
    }

    /// A photo has nothing to read or take pictures of: save the photo.
    async fn ingest_photo(
        &self,
        info: &MediaInfo,
        place: Reservation,
        warnings: Warnings,
    ) -> Result<Ingest, ToolError> {
        let photo = self.budget.reserve(&self.policy)?;
        let media = self.keep(info, &info.formats[0], photo).await?;
        let whole = Ingest {
            manifest: String::new(),
            source: source_of(info),
            duration_ms: None,
            transcript: None,
            media: Some(media),
            chunks: Vec::new(),
            frames: Vec::new(),
            warnings: warnings.0,
            truncated: false,
            next_from_ms: None,
        };
        self.save_manifest(whole, place).await
    }

    /// All of the site's captions, in the language asked for when it has
    /// them. Captions that can't be read are a warning, not the end: the
    /// speech may still be written down.
    async fn captions(
        &self,
        info: &MediaInfo,
        lang: Option<&str>,
        warnings: &mut Warnings,
    ) -> Result<Option<Text>, ToolError> {
        if info.captions.is_empty() && WITHOUT_CAPTIONS.contains(&info.provider.as_str()) {
            return Ok(None);
        }
        let mut info = match self.engine.with_captions(info.clone()).await {
            Ok(info) => info,
            Err(error) => {
                warnings.add(
                    "captions_unavailable",
                    format!("Couldn't look for captions: {error}"),
                );
                return Ok(None);
            }
        };
        self.policy.check_site(&info.source_url)?;
        // A caption file a page links must be on an allowed site too.
        let listed = info.captions.len();
        let allowed = |track: &CaptionTrack| {
            let link = track.url.as_deref();
            link.is_none_or(|link| self.policy.check_site(link).is_ok())
        };
        info.captions.retain(allowed);
        let asked = choose_caption(&info.captions, lang);
        let Some(track) = asked.or_else(|| choose_caption(&info.captions, None)) else {
            if listed > 0 {
                warnings.add(
                    "captions_unavailable",
                    "The captions of this link are on a site this Pawket may not use.",
                );
            }
            return Ok(None);
        };
        let read = || async { Ok(self.engine.caption_segments(&info, track).await?) };
        let (segments, bytes) = match self.with_working_ytdlp(read).await {
            Ok(read) => read,
            Err(error) => {
                warnings.add(
                    "captions_unavailable",
                    format!(
                        "Couldn't read the {} captions: {}",
                        track.lang, error.message
                    ),
                );
                return Ok(None);
            }
        };
        self.budget.charge(bytes);
        if let (Some(lang), None) = (lang, asked) {
            warnings.add(
                "lang_unavailable",
                format!(
                    "There are no {:?} captions here, so these are the {} ones.",
                    echo(lang),
                    track.lang
                ),
            );
        }
        let origin = if track.automatic {
            OriginKind::AutomaticCaptions
        } else {
            OriginKind::Captions
        };
        Ok(Some((
            Origin {
                origin,
                lang: track.lang.clone(),
                model: None,
            },
            segments,
        )))
    }

    /// Whether to listen for speech in a link without captions.
    fn can_listen(&self, info: &MediaInfo, warnings: &mut Warnings) -> bool {
        let silent = info.formats.iter().all(|f| f.has_audio == Some(false));
        if silent {
            warnings.add("no_speech", "This video has no sound.");
        } else if !self.engine.can_transcribe() {
            warnings.add("speech_unavailable", SPEECH_SETUP);
        }
        !silent && self.engine.can_transcribe()
    }

    /// How many pictures there is a use and room for.
    fn places_for_frames(&self, max_frames: u32, warnings: &mut Warnings) -> usize {
        if max_frames == 0 {
            return 0;
        }
        if !self.engine.can_convert() {
            warnings.add(
                "converter_unavailable",
                "Taking pictures from a video needs FFmpeg, which isn't set up here.",
            );
            return 0;
        }
        let places = max_frames.min(self.budget.saves_left(&self.policy));
        if places == 0 {
            warnings.add("budget_exhausted", OUT_OF_SAVES);
        }
        places as usize
    }

    /// Download what will be listened to and looked at, which is one file
    /// when the video has sound. Without the video there are no pictures,
    /// but the text may still come from captions or a separate sound file.
    async fn fetch(
        &self,
        info: &MediaInfo,
        listen: bool,
        look: bool,
        work: &Path,
        warnings: &mut Warnings,
    ) -> Result<Media, ToolError> {
        let looked_at = look.then(|| video_to_look_at(info, listen)).flatten();
        let mut picture = None;
        if let Some(format) = looked_at {
            let other_sound = sound_to_hear(info).is_some_and(|sound| sound.id != format.id);
            let fetch = || self.fetch_file(info, format, work);
            match self.with_working_ytdlp(fetch).await {
                Ok(file) => picture = Some(file),
                Err(error) if listen && !other_sound => return Err(error),
                Err(error) => {
                    let code = match error.code.as_str() {
                        "budget_exhausted" => "budget_exhausted",
                        _ => "frames_unavailable",
                    };
                    let why = format!("No pictures: {}", error.message);
                    warnings.add(code, why);
                }
            }
        }
        let sounds = picture.as_ref().is_some_and(|file| file.may_have_sound);
        let sound = match sound_to_hear(info).filter(|_| listen) {
            // A separate sound file, unless the video is all there is.
            Some(format) if !sounds && looked_at.is_none_or(|video| video.id != format.id) => {
                let fetch = || self.fetch_file(info, format, work);
                Some(self.with_working_ytdlp(fetch).await?)
            }
            _ => picture.clone().filter(|_| listen),
        };
        Ok(Media { picture, sound })
    }

    /// Download one file for use in this ingest only. It takes no save, but
    /// its bytes count, even when the call is cancelled halfway.
    async fn fetch_file(
        &self,
        info: &MediaInfo,
        format: &MediaFormat,
        work: &Path,
    ) -> Result<MediaFile, ToolError> {
        let mut reservation = self.budget.reserve_temporary(&self.policy)?;
        reservation.claim(&self.policy, format.size_bytes)?;
        let progress = reservation.watch();
        let saved = self
            .engine
            .download_format_tracked(info, format, work, &progress)
            .await?;
        reservation.finish(false, progress.written().max(saved.bytes));
        let path = PathBuf::from(saved.path);
        let facts = self.engine.measure_file(&path).await;
        Ok(MediaFile {
            may_have_sound: match &facts {
                Some(facts) => facts.has_audio,
                None => format.has_audio != Some(false),
            },
            duration_ms: facts
                .and_then(|facts| facts.duration_ms)
                .or(format.duration_ms),
            path,
        })
    }

    /// Have Whisper write down the speech. None when there is no file to
    /// listen to.
    async fn hear(
        &self,
        media: &Media,
        lang: Option<&str>,
        work: &Path,
    ) -> Option<Result<Speech, PawketError>> {
        let sound = media.sound.as_ref()?;
        if !sound.may_have_sound {
            return Some(Ok(Speech::default()));
        }
        let limit_ms = u64::from(self.policy.max_speech_minutes) * 60_000;
        let heard = self.engine.transcribe(&sound.path, work, lang, limit_ms);
        Some(heard.await)
    }

    /// The speech as text, with warnings about what is missing from it.
    fn speech(
        &self,
        heard: Result<Speech, PawketError>,
        media: &Media,
        lang: Option<&str>,
        warnings: &mut Warnings,
    ) -> Option<Text> {
        let speech = match heard {
            Ok(speech) => speech,
            Err(PawketError::ConversionFailed) => {
                warnings.add("speech_failed", "FFmpeg couldn't read the sound.");
                return None;
            }
            Err(error) => {
                warnings.add("speech_failed", error.to_string());
                return None;
            }
        };
        let minutes = self.policy.max_speech_minutes;
        let limit_ms = u64::from(minutes) * 60_000;
        let length_ms = media.sound.as_ref().and_then(|sound| sound.duration_ms);
        let cut = match length_ms {
            Some(length_ms) => length_ms > limit_ms + 1_000,
            None => speech.heard_ms >= limit_ms,
        };
        if cut && speech.heard_ms > 0 {
            warnings.add(
                "speech_truncated",
                format!(
                    "Speech was written down only up to minute {minutes}. The person running \
                     Pawket can raise --max-speech-minutes."
                ),
            );
        }
        if speech.segments.is_empty() {
            warnings.add("no_speech", "Nobody seems to speak here.");
            return None;
        }
        if let Some(lang) = lang.filter(|lang| !self.engine.transcribes(lang)) {
            warnings.add(
                "lang_unavailable",
                format!(
                    "This Whisper model doesn't know {:?}, so it wrote down {}.",
                    echo(lang),
                    speech.lang
                ),
            );
        }
        let origin = Origin {
            origin: OriginKind::Speech,
            lang: speech.lang,
            model: self.engine.speech_model(),
        };
        Some((origin, speech.segments))
    }

    /// Find when the picture changes. A video FFmpeg can't look through may
    /// still give pictures at even times.
    async fn look(&self, video: Option<&MediaFile>) -> Option<pawket_core::Scenes> {
        let video = video?;
        let seen = self.engine.scenes(&video.path, video.duration_ms).await;
        Some(seen.unwrap_or_else(|_| pawket_core::Scenes {
            changes_ms: Vec::new(),
            seen_ms: video.duration_ms.unwrap_or(0),
        }))
    }

    /// Save the picture at each moment, for as long as there are saves.
    async fn take_pictures(
        &self,
        video: &Path,
        title: &str,
        moments: Vec<u64>,
        limited: bool,
        warnings: &mut Warnings,
    ) -> Result<Pictures, ToolError> {
        let mut pictures = Pictures::default();
        let (wanted, mut missed) = (moments.len(), 0);
        let mut refused = limited;
        for at_ms in moments {
            let Ok(mut reservation) = self.budget.reserve(&self.policy) else {
                refused = true;
                break;
            };
            let made = self
                .engine
                .frame_named(video, &self.output, at_ms, title)
                .await;
            let saved = match made {
                Ok(saved) => saved,
                Err(PawketError::ConversionFailed) => {
                    missed += 1;
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            let fits = reservation.claim(&self.policy, Some(saved.bytes)).is_ok();
            pictures.taken.push(Picture {
                frame: Frame {
                    filename: saved.filename,
                    at_ms,
                },
                path: PathBuf::from(saved.path),
                bytes: saved.bytes,
                reservation: Some(reservation),
            });
            if !fits {
                // Dropping it deletes the file and gives back its place.
                pictures.taken.pop();
                refused = true;
                break;
            }
        }
        let taken = pictures.taken.len();
        if refused {
            warnings.add(
                "budget_exhausted",
                format!("{OUT_OF_SAVES} Pictures taken: {taken}."),
            );
        }
        if missed > 0 {
            warnings.add(
                "frames_unavailable",
                format!("FFmpeg couldn't take {missed} of {wanted} pictures from this video."),
            );
        }
        Ok(pictures)
    }

    /// Save the whole result under its own name, in the place taken for it.
    async fn save_manifest(&self, whole: Ingest, place: Reservation) -> Result<Ingest, ToolError> {
        let named = |name: &str| Ingest {
            manifest: name.into(),
            ..whole.clone()
        };
        let title = format!("{} ingest", short_title(&whole.source.title));
        let write = |name: &str| {
            serde_json::to_string_pretty(&named(name))
                .map_err(|error| PawketError::Storage(error.to_string()))
        };
        let (path, bytes) = pawket_core::save_document(&self.output, &title, "json", write).await?;
        place.finish(true, bytes);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        Ok(named(&name))
    }

    /// An earlier ingest, from the output folder.
    async fn read_manifest(&self, file: &str) -> Result<Ingest, ToolError> {
        let path = self.resolve_file(file)?;
        let not_one = || {
            ToolError::new(
                "invalid_manifest",
                format!("{file:?} isn't an ingest. Use the manifest name pawket_ingest gave."),
            )
        };
        let unreadable = |error: std::io::Error| ToolError::from(PawketError::from(error));
        let size = tokio::fs::metadata(&path).await.map_err(unreadable)?.len();
        if size > MAX_MANIFEST_BYTES {
            return Err(not_one());
        }
        let json = tokio::fs::read(&path).await.map_err(unreadable)?;
        let whole: Ingest = serde_json::from_slice(&json).map_err(|_| not_one())?;
        Ok(Ingest {
            manifest: file.into(),
            ..whole
        })
    }
}

const OUT_OF_SAVES: &str = "This session has no more saves or megabytes for pictures.";

fn invalid(message: impl Into<String>) -> ToolError {
    ToolError::new("invalid_request", message)
}

/// What an agent sent, short enough to repeat in a message.
fn echo(text: &str) -> String {
    text.chars().take(MAX_ECHO_CHARS).collect()
}

fn short_title(title: &str) -> String {
    title.chars().take(MAX_TITLE_CHARS).collect()
}

fn source_of(info: &MediaInfo) -> TranscriptSource {
    TranscriptSource {
        url: info.source_url.clone(),
        title: info.title.clone(),
        provider: info.provider.clone(),
    }
}

/// The files downloaded for one ingest. Both may be the same file.
#[derive(Default)]
struct Media {
    picture: Option<MediaFile>,
    sound: Option<MediaFile>,
}

#[derive(Clone, Debug)]
struct MediaFile {
    path: PathBuf,
    may_have_sound: bool,
    duration_ms: Option<u64>,
}

impl Media {
    fn duration_ms(&self) -> Option<u64> {
        let files = [&self.picture, &self.sound];
        files
            .into_iter()
            .flatten()
            .find_map(|file| file.duration_ms)
    }
}

/// Pictures of an ingest under way. They are deleted again, and their saves
/// given back, unless the ingest is finished: a cancelled call leaves nothing.
#[derive(Default)]
struct Pictures {
    taken: Vec<Picture>,
}

struct Picture {
    frame: Frame,
    path: PathBuf,
    bytes: u64,
    /// Taken when the picture is kept.
    reservation: Option<Reservation>,
}

impl Pictures {
    fn frames(&self) -> Vec<Frame> {
        self.taken.iter().map(|taken| taken.frame.clone()).collect()
    }

    fn keep(mut self) {
        for picture in &mut self.taken {
            if let Some(reservation) = picture.reservation.take() {
                reservation.finish(true, picture.bytes);
            }
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        if self.reservation.is_some() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The video to take pictures from: the best at or below 720p, or the
/// smallest when all are larger. When it is also listened to, one with sound
/// comes first; otherwise yt-dlp and HLS links fetch the picture alone.
fn video_to_look_at(info: &MediaInfo, listen: bool) -> Option<&MediaFormat> {
    let picture_alone = !listen && ["ytdlp", "hls"].contains(&info.provider.as_str());
    let videos = |conversion: Option<Conversion>, with_sound: bool| {
        let videos = info.formats.iter().filter(move |format| {
            saved_kind(format) == MediaKind::Video
                && format.conversion == conversion
                && (!with_sound || has_sound(format) || format.has_audio.is_none())
        });
        best_size(videos.collect())
    };
    let muted = || picture_alone.then(|| videos(Some(Conversion::Mute), false));
    let sounding = || listen.then(|| videos(None, true));
    muted()
        .flatten()
        .or_else(|| sounding().flatten())
        .or_else(|| videos(None, false))
}

/// The file to listen to: the original sound, or else the smallest video
/// with sound.
fn sound_to_hear(info: &MediaInfo) -> Option<&MediaFormat> {
    let originals = || info.formats.iter().filter(|f| f.conversion.is_none());
    originals()
        .find(|format| saved_kind(format) == MediaKind::Audio)
        .or_else(|| {
            originals()
                .filter(|format| saved_kind(format) == MediaKind::Video)
                .filter(|format| has_sound(format) || format.has_audio.is_none())
                .min_by_key(|format| short_side(format).unwrap_or(u32::MAX))
        })
}

fn best_size(videos: Vec<&MediaFormat>) -> Option<&MediaFormat> {
    let sized = || {
        videos
            .iter()
            .filter_map(|format| Some((short_side(format)?, *format)))
    };
    // Formats come best first, so the first of a size is the best of it.
    let mut fitting: Option<(u32, &MediaFormat)> = None;
    for (side, format) in sized().filter(|(side, _)| *side <= MAX_SHORT_SIDE) {
        if fitting.is_none_or(|(best, _)| side > best) {
            fitting = Some((side, format));
        }
    }
    let unsized_first = || videos.iter().find(|format| short_side(format).is_none());
    fitting
        .map(|(_, format)| format)
        .or_else(|| unsized_first().copied())
        .or_else(|| sized().min_by_key(|(side, _)| *side).map(|(_, f)| f))
}

/// 720 for 720p, whether the video is wide or tall. The height alone when
/// the site gives no width.
fn short_side(format: &MediaFormat) -> Option<u32> {
    let height = format.height?;
    Some(format.width.map_or(height, |width| width.min(height)))
}

/// The chunks from the first one starting at `from_ms`, as many as one
/// response holds. Everything else stays as it is.
fn page(whole: Ingest, from_ms: u64) -> Ingest {
    let mut left = MAX_TRANSCRIPT_BYTES;
    let mut chunks = Vec::new();
    let mut next_from_ms = None;
    for chunk in whole.chunks {
        if chunk.start_ms < from_ms {
            continue;
        }
        let size = serde_json::to_string(&chunk).map_or(0, |json| json.len());
        if size <= left {
            left -= size;
            chunks.push(chunk);
            continue;
        }
        next_from_ms = Some(chunk.start_ms);
        if chunks.is_empty() {
            // One chunk too big for any page: give its start and move on.
            // The saved file has all of it.
            next_from_ms = Some(chunk.start_ms + 1);
            chunks.push(cut(chunk));
        }
        break;
    }
    Ingest {
        chunks,
        truncated: next_from_ms.is_some(),
        next_from_ms,
        ..whole
    }
}

/// The start of a chunk that is too big for a page. JSON writes some
/// characters as up to six bytes, so the text is cut until it fits.
fn cut(mut chunk: Chunk) -> Chunk {
    let mut keep = chunk.text.len().min(MAX_TRANSCRIPT_BYTES);
    loop {
        while !chunk.text.is_char_boundary(keep) {
            keep -= 1;
        }
        chunk.text.truncate(keep);
        let size = serde_json::to_string(&chunk).map_or(0, |json| json.len());
        if size <= MAX_TRANSCRIPT_BYTES || keep == 0 {
            return chunk;
        }
        keep = keep * 3 / 4;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawket_core::Choice;

    /// `id` is `<short side>[-mute|-h264]`, `audio`, `mp3` or `unsized`.
    fn format(id: &str, has_audio: Option<bool>) -> MediaFormat {
        let audio = matches!(id, "audio" | "mp3");
        let kind = if audio {
            MediaKind::Audio
        } else {
            MediaKind::Video
        };
        MediaFormat {
            id: id.into(),
            kind,
            height: id.split('-').next().and_then(|height| height.parse().ok()),
            has_audio,
            conversion: match id {
                "mp3" => Some(Conversion::Mp3),
                id if id.ends_with("-mute") => Some(Conversion::Mute),
                id if id.ends_with("-h264") => Some(Conversion::Mp4),
                _ => None,
            },
            choice: Some(Choice {
                mode: kind,
                sound: has_audio == Some(true),
                ..Choice::default()
            }),
            ..MediaFormat::default()
        }
    }

    fn info(provider: &str, formats: &[(&str, Option<bool>)]) -> MediaInfo {
        MediaInfo {
            provider: provider.into(),
            formats: formats
                .iter()
                .map(|(id, sound)| format(id, *sound))
                .collect(),
            ..MediaInfo::default()
        }
    }

    fn picked(info: &MediaInfo, listen: bool) -> &str {
        video_to_look_at(info, listen).map_or("nothing", |format| &format.id)
    }

    const YES: Option<bool> = Some(true);
    const NO: Option<bool> = Some(false);

    #[test]
    fn pictures_come_from_the_best_video_up_to_720p() {
        let site = info(
            "ytdlp",
            &[
                ("2160", YES),
                ("2160-mute", NO),
                ("2160-h264", YES),
                ("720", YES),
                ("720-mute", NO),
                ("720-h264", YES),
                ("360", YES),
                ("audio", YES),
                ("mp3", YES),
            ],
        );
        // Only yt-dlp and HLS links can leave the sound out of the download.
        assert_eq!(
            (picked(&site, false), picked(&site, true)),
            ("720-mute", "720")
        );
        assert_eq!(sound_to_hear(&site).unwrap().id, "audio");
        let page = MediaInfo {
            provider: "x".into(),
            ..site
        };
        assert_eq!(picked(&page, false), "720");

        // All larger: the smallest. No size given: the site's first.
        assert_eq!(
            picked(&info("x", &[("2160", YES), ("1080", YES)]), true),
            "1080"
        );
        assert_eq!(picked(&info("x", &[("unsized", None)]), true), "unsized");
        // One with sound comes before a better one without, when listening.
        let mixed = info("x", &[("720", NO), ("480", YES), ("240", YES)]);
        assert_eq!(
            (picked(&mixed, false), picked(&mixed, true)),
            ("720", "480")
        );
        assert_eq!(sound_to_hear(&mixed).unwrap().id, "240");
        assert_eq!(picked(&info("x", &[("audio", YES)]), false), "nothing");
        assert!(sound_to_hear(&info("x", &[("720", NO)])).is_none());
    }

    #[test]
    fn a_tall_video_is_measured_by_its_width() {
        let mut tall = format("1280", YES);
        tall.width = Some(720);
        assert_eq!(short_side(&tall), Some(720));
        assert_eq!(short_side(&format("unsized", YES)), None);
    }

    #[test]
    fn an_empty_result_fails_for_the_worst_reason_and_names_them_all() {
        let mut warnings = Warnings::default();
        warnings.add("first_item_only", "First only.");
        warnings.add("no_speech", "Silent.");
        assert_eq!(warnings.failure(), None);
        warnings.add("captions_unavailable", "Rate limited.");
        warnings.add("speech_unavailable", "No Whisper.");
        assert_eq!(
            warnings.failure(),
            Some(ToolError::new(
                "speech_unavailable",
                "No Whisper. Rate limited."
            ))
        );
    }

    fn whole(texts: Vec<String>) -> Ingest {
        Ingest {
            manifest: "talk-ingest.json".into(),
            source: source_of(&MediaInfo::default()),
            duration_ms: None,
            transcript: None,
            media: None,
            chunks: texts
                .into_iter()
                .enumerate()
                .map(|(index, text)| Chunk {
                    index,
                    start_ms: index as u64 * 30_000,
                    end_ms: index as u64 * 30_000 + 29_000,
                    text,
                    frames: Vec::new(),
                })
                .collect(),
            frames: Vec::new(),
            warnings: Vec::new(),
            truncated: false,
            next_from_ms: None,
        }
    }

    #[test]
    fn pages_hold_whole_chunks_and_lead_to_every_one() {
        let texts: Vec<String> = (0..200)
            .map(|n| format!("{n} {}", "word ".repeat(300)))
            .collect();
        let all = whole(texts);
        let (mut from_ms, mut read, mut pages) = (0, Vec::new(), 0);
        loop {
            let part = page(all.clone(), from_ms);
            let size = serde_json::to_string(&part.chunks).unwrap().len();
            assert!(
                size <= MAX_TRANSCRIPT_BYTES + part.chunks.len() + 2,
                "{size}"
            );
            assert_eq!(part.truncated, part.next_from_ms.is_some());
            read.extend(part.chunks);
            pages += 1;
            match part.next_from_ms {
                Some(next) => from_ms = next,
                None => break,
            }
        }
        assert_eq!(read, all.chunks);
        assert!(pages > 4, "{pages}");
        // A time inside a chunk continues at the next one, as transcripts do.
        assert_eq!(page(all.clone(), 1).chunks[0].index, 1);
        assert!(page(all, u64::MAX).chunks.is_empty());
    }

    #[test]
    fn a_chunk_too_big_for_a_page_is_cut_and_the_next_page_goes_on() {
        // Quotes take two bytes in JSON, and é two in UTF-8.
        let all = whole(vec!["\"é".repeat(MAX_TRANSCRIPT_BYTES), "after".into()]);
        let first = page(all.clone(), 0);
        assert_eq!(first.chunks.len(), 1);
        assert!(serde_json::to_string(&first.chunks[0]).unwrap().len() <= MAX_TRANSCRIPT_BYTES);
        assert!(first.chunks[0].text.len() > MAX_TRANSCRIPT_BYTES / 3);
        assert_eq!(first.next_from_ms, Some(1));
        let second = page(all, 1);
        assert_eq!(
            (second.chunks[0].text.as_str(), second.truncated),
            ("after", false)
        );
    }
}
