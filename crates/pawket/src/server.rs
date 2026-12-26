mod always;
mod phone;

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    path::{Path as FilePath, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use crate::history::{History, HistoryEntry};
use crate::jobs::{
    wait_for_signal, JobRun, JobSpec, JobStatus, JobStore, Selection, StoreError, MAX_ACTIVE_JOBS,
};
use axum::{
    body::Body,
    extract::{
        rejection::{JsonRejection, QueryRejection},
        DefaultBodyLimit, Path, Query, Request, State,
    },
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use pawket_core::{DownloadResult, Engine, MediaFormat, MediaInfo, PawketError, Progress};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::{
    fs,
    sync::{Mutex, Semaphore},
};
use tokio_util::io::ReaderStream;
use tower_http::services::ServeDir;
use uuid::Uuid;

const INDEX: &str = include_str!("../../../web/index.html");
const STYLE: &str = include_str!("../../../web/style.css");
/// Lets a browser install the page as an app, which then appears in the
/// system share sheet (Windows, Android, ChromeOS) and hands links to "/".
const MANIFEST: &str = include_str!("../../../web/manifest.webmanifest");
const ICON_180: &[u8] = include_bytes!("../../../web/icons/pawket-180.png");
const ICON_192: &[u8] = include_bytes!("../../../web/icons/pawket-192.png");
const ICON_512: &[u8] = include_bytes!("../../../web/icons/pawket-512.png");
const BOOTSTRAP: &str = include_str!("../../../web/bootstrap.js");
/// Signed by Apple, so it is kept as it came: scripts/iphone/make_shortcut.py.
const SHORTCUT: &[u8] = include_bytes!("../../../assets/iphone/Pawket.shortcut");
const BROWSER_JS: &str = include_str!("../../../web/pkg/pawket_browser.js");
const BROWSER_WASM: &[u8] = include_bytes!("../../../web/pkg/pawket_browser_bg.wasm");
const FILE_TTL: Duration = Duration::from_secs(30 * 60);
const PLAN_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_FILES: usize = 20;
const MAX_PLANS: usize = 64;
const CLEANUP_RETRY_LIMIT: Duration = Duration::from_secs(2);

#[derive(Clone)]
struct AppState {
    folder: crate::folder::Folder,
    music: Arc<crate::music::Music>,
    engine: Arc<Engine>,
    token: String,
    // Only this freshly-created session directory is ever recursively removed.
    // Dropping the last application handle cleans it after graceful shutdown.
    session: Arc<tempfile::TempDir>,
    files: Arc<Mutex<HashMap<String, SavedFile>>>,
    plans: Arc<Mutex<HashMap<String, InspectionPlan>>>,
    /// Places for saving. Looking links up has its own, so a playlist being
    /// saved never turns a new link away.
    slots: Arc<Semaphore>,
    lookups: Arc<Semaphore>,
    history: Arc<History>,
    jobs: Arc<JobStore>,
    phone: Arc<phone::PhoneLink>,
    always: Arc<always::Always>,
    port: u16,
}

impl AppState {
    async fn new(engine: Engine, port: u16, output: &FilePath) -> anyhow::Result<Self> {
        fs::create_dir_all(output).await?;
        let session = tempfile::Builder::new()
            .prefix("pawket-session-")
            .tempdir_in(output)?;
        Ok(Self {
            folder: crate::folder::Folder::new(output),
            music: Arc::new(crate::music::Music::new(output)),
            engine: Arc::new(engine),
            token: Uuid::new_v4().simple().to_string() + &Uuid::new_v4().simple().to_string(),
            session: Arc::new(session),
            files: Default::default(),
            plans: Default::default(),
            slots: Arc::new(Semaphore::new(3)),
            lookups: Arc::new(Semaphore::new(3)),
            history: Arc::new(History::load(output).await),
            jobs: Arc::new(JobStore::load(output)?),
            phone: Arc::new(phone::PhoneLink::load(output).named(phone::network_name().await)),
            always: Arc::new(always::Always::new(port, output)),
            port,
        })
    }
}

#[derive(Clone)]
struct SavedFile {
    path: PathBuf,
    filename: String,
    bytes: u64,
    ticket: String,
    created: Instant,
}

#[derive(Clone)]
struct InspectionPlan {
    original_url: String,
    media: MediaInfo,
    created: Instant,
}

pub fn capabilities(engine: &Engine) -> Value {
    let can_convert = engine.can_convert();
    let youtube_preview = engine.youtube_preview_enabled();
    let ytdlp = engine.ytdlp_version();
    let providers: Vec<&str> = pawket_core::PROVIDERS
        .iter()
        .copied()
        // Joining a stream's pieces takes FFmpeg.
        .filter(|name| can_convert || !["hls", "soundcloud"].contains(name))
        .chain(ytdlp.as_ref().map(|_| "ytdlp"))
        .collect();
    let unsupported: &[&str] = match (ytdlp.is_some(), youtube_preview) {
        (true, _) => &[],
        (false, true) => &["tiktok"],
        (false, false) => &["youtube", "tiktok"],
    };
    let preview: &[&str] = if youtube_preview && ytdlp.is_none() {
        &["youtube"]
    } else {
        &[]
    };
    let mut notes = vec!["Original formats preserve source bytes. A configured FFmpeg enables explicit conversion of supported sources.", "HTML support covers video, audio, source, and direct Open Graph media.", "X posts: progressive MP4 variants, GIFs (labelled video-only, no audio) and original photos via X's public embed endpoint.", "The opt-in YouTube preview only handles usable direct URLs from the public player response. Encrypted media, HLS, DASH and live streams from YouTube are outside this preview."];
    if can_convert {
        notes.push("Links to HLS playlists (.m3u8) and SoundCloud tracks are saved by Pawket’s own engine. When it can’t read a stream, a configured yt-dlp saves it instead and the result’s note says so. DRM and live streams are refused.");
    }
    if ytdlp.is_some() {
        notes.push("A configured yt-dlp handles YouTube, TikTok, Instagram, Vimeo, SoundCloud playlists and its other supported sites, including their HLS and DASH streams and playlists (first 50 entries). DRM and live streams are not supported.");
    }
    if engine.can_transcribe() {
        notes.push("pawket_ingest and `pawket ingest` write down speech with the configured Whisper model, on this computer.");
    }
    if let Some(source) = engine.cookies_kind() {
        notes.push(if source == "file" {
            "Signed-in media: yt-dlp uses the configured cookies file."
        } else {
            "Signed-in media: yt-dlp uses the logins from the configured browser."
        });
    }
    json!({
        "name": "pawket", "version": env!("CARGO_PKG_VERSION"),
        "providers": providers,
        "ytdlp_version": ytdlp,
        "playlists": ytdlp.is_some(),
        "accounts": engine.cookies_kind(),
        "streaming_formats": ytdlp.is_some() || can_convert,
        "unsupported_providers": unsupported,
        "preview_providers": preview,
        "surfaces": ["web", "chrome_wasm", "cli", "mcp_stdio", "http_api"],
        "transcoding": can_convert,
        "speech": { "available": engine.can_transcribe(), "model": engine.speech_model() },
        "conversion_outputs": if can_convert { &["mp3", "mp4"][..] } else { &[][..] },
        "max_media_bytes": null,
        "inspection_ttl_seconds": PLAN_TTL.as_secs(),
        "file_ttl_seconds": FILE_TTL.as_secs(),
        "max_retained_files": MAX_FILES,
        "max_retained_bytes": null,
        "notes": notes
    })
}

const ROUTES_FILE: &str = "routes.json";

pub async fn run(
    engine: Engine,
    host: IpAddr,
    port: u16,
    output: PathBuf,
    assets: Option<PathBuf>,
    open: bool,
) -> anyhow::Result<()> {
    anyhow::ensure!(host.is_loopback(), "This release binds to loopback only. Public hosting requires a separate authenticated deployment.");
    // Learned routes live beside the history, so they survive restarts.
    let engine = engine.with_route_memory(output.join(ROUTES_FILE)).await;
    let warm_engine = engine.clone();
    tokio::spawn(async move {
        warm_engine.warm_audio().await;
    });
    // Bind first so --port 0 uses the assigned port in Host and Origin checks.
    let place = SocketAddr::new(host, port);
    let listener = match tokio::net::TcpListener::bind(place).await {
        Ok(listener) => listener,
        // Someone clicked Pawket while it is already open, maybe with no window.
        Err(error)
            if open && error.kind() == std::io::ErrorKind::AddrInUse && is_pawket(place).await =>
        {
            eprintln!("Pawket is already open at http://{place}");
            let _ = open_browser(&format!("http://{place}/")).join();
            return Ok(());
        }
        Err(error) => anyhow::bail!("Could not start Pawket on {place}: {error}"),
    };
    let address = listener.local_addr()?;
    let state = AppState::new(engine, address.port(), &output).await?;
    let app = build_router(state.clone(), assets.as_deref());
    let phones = tokio::spawn(phone::keep(state.clone(), assets.clone()));
    let always = tokio::spawn(always::keep(state.clone()));
    eprintln!("Pawket is ready at http://{address}");
    eprintln!("Open Connection in the website to pair the Chrome extension. Stop with Ctrl+C.");
    if open {
        open_browser(&format!("http://{address}/"));
    }
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            let (stopped, persisted) = state.jobs.interrupt_all();
            if let Err(error) = persisted {
                eprintln!("Pawket stopped its jobs but could not save the shutdown state: {error}");
            }
            for signal in stopped {
                wait_for_signal(signal).await;
            }
        })
        .await?;
    phones.abort();
    always.abort();
    Ok(())
}

pub(crate) async fn shutdown_signal() {
    #[cfg(unix)]
    {
        if let Ok(mut terminate) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = terminate.recv() => {},
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// Whether the program at `place` is a Pawket, by the page it gives.
async fn is_pawket(place: SocketAddr) -> bool {
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(3))
        .build()
    else {
        return false;
    };
    let page = async {
        client
            .get(format!("http://{place}/"))
            .send()
            .await?
            .text()
            .await
    };
    page.await
        .is_ok_and(|page| page.contains(r#"name="pawket-token""#))
}

fn open_browser(url: &str) -> std::thread::JoinHandle<()> {
    let url = url.to_owned();
    // Some launchers wait for the browser to close. Keep that wait independent
    // of the HTTP server and its shutdown.
    std::thread::spawn(move || {
        let (program, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
            ("open", &[&url])
        } else if cfg!(windows) {
            ("rundll32.exe", &["url.dll,FileProtocolHandler", &url])
        } else {
            ("xdg-open", &[&url])
        };
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if !command.status().is_ok_and(|status| status.success()) {
            eprintln!("Could not open your browser. Open the Pawket address above.");
        }
    })
}

/// The page's own files, which hold nothing private.
fn page_files(assets: Option<&FilePath>) -> Router<AppState> {
    let assets = match assets {
        Some(assets) => Router::new()
            .nest_service("/pkg", ServeDir::new(assets.join("pkg")))
            .route_service(
                "/bootstrap.js",
                tower_http::services::ServeFile::new(assets.join("bootstrap.js")),
            ),
        None => Router::new()
            .route(
                "/bootstrap.js",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                        BOOTSTRAP,
                    )
                }),
            )
            .route(
                "/pkg/pawket_browser.js",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                        BROWSER_JS,
                    )
                }),
            )
            .route(
                "/pkg/pawket_browser_bg.wasm",
                get(|| async { ([(header::CONTENT_TYPE, "application/wasm")], BROWSER_WASM) }),
            ),
    };
    assets
        .route("/style.css", get(style))
        .route(
            "/manifest.webmanifest",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/manifest+json")],
                    MANIFEST,
                )
            }),
        )
        // For the Home Screen of an iPhone.
        .route(
            "/icons/pawket-180.png",
            get(|| async { ([(header::CONTENT_TYPE, "image/png")], ICON_180) }),
        )
        .route(
            "/icons/pawket-192.png",
            get(|| async { ([(header::CONTENT_TYPE, "image/png")], ICON_192) }),
        )
        .route(
            "/icons/pawket-512.png",
            get(|| async { ([(header::CONTENT_TYPE, "image/png")], ICON_512) }),
        )
        .route(
            "/Pawket.shortcut",
            get(|| async {
                (
                    [
                        (header::CONTENT_TYPE, "application/octet-stream"),
                        (
                            header::CONTENT_DISPOSITION,
                            "attachment; filename=\"Pawket.shortcut\"",
                        ),
                    ],
                    SHORTCUT,
                )
            }),
        )
}

fn build_router(state: AppState, assets: Option<&FilePath>) -> Router {
    page_files(assets)
        .route("/", get(index))
        .route("/health", get(|| async { Json(json!({"status":"ok", "version":env!("CARGO_PKG_VERSION"), "providers":pawket_core::PROVIDERS})) }))
        .route("/v1/capabilities", get(|State(state): State<AppState>| async move {
                Json(capabilities(&state.engine))
        }))
        .route("/v1/folder/{action}", post(folder_action))
        .route("/v1/folders", get(list_folders))
        .route("/v1/folders/{action}", post(named_folder_action))
        .route("/v1/phone", get(phone::status))
        .route("/v1/phone/{action}", post(phone::set))
        .route("/v1/always", get(always::status))
        .route("/v1/always/{action}", post(always::set))
        .route("/v1/inspect", post(inspect))
        .route("/v1/download", post(download))
        .route("/v1/jobs", get(list_jobs).post(start_job))
        .route("/v1/jobs/clear", post(clear_jobs))
        .route("/v1/jobs/{id}/delivered", post(job_delivered))
        .route("/v1/jobs/{id}/cancel", post(cancel_job))
        .route("/v1/jobs/{id}/retry", post(retry_job))
        .route("/v1/jobs/{id}/play", post(play_job))
        .route("/v1/jobs/{id}/show", post(show_job))
        .route("/v1/history", get(history))
        .route("/v1/routes", get(routes))
        .route("/v1/history/clear", post(clear_history))
        .route("/v1/files/{id}", get(file))
        .fallback(|| async { api_error(StatusCode::NOT_FOUND, "not_found", "This Pawket endpoint does not exist.") })
        .method_not_allowed_fallback(|| async { api_error(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed", "Use the documented HTTP method for this endpoint.") })
        .layer(DefaultBodyLimit::max(8192))
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state)
}

async fn folder_action(State(state): State<AppState>, Path(action): Path<String>) -> Response {
    match tokio::task::spawn_blocking(move || -> std::io::Result<PathBuf> {
        match action.as_str() {
            "choose" => state.folder.choose()?,
            "open" => state.folder.open()?,
            "status" => (),
            _ => return Err(std::io::Error::other("Unknown folder action")),
        }
        state.folder.path()
    })
    .await
    {
        Ok(Ok(path)) => Json(json!({"path":path})).into_response(),
        Ok(Err(e)) => api_error(StatusCode::BAD_REQUEST, "folder_error", e),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, "folder_error", e),
    }
}

/// The folders inside the Pawket folder, for the page's list of saves.
async fn list_folders(State(state): State<AppState>) -> Response {
    let listed = tokio::task::spawn_blocking(move || -> std::io::Result<Value> {
        Ok(json!({
            "path": state.folder.path()?,
            "folders": state.folder.list()?,
            "apple_music": state.music.available(),
        }))
    });
    match listed.await {
        Ok(Ok(listed)) => Json(listed).into_response(),
        Ok(Err(e)) => api_error(StatusCode::BAD_REQUEST, "folder_error", e),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, "folder_error", e),
    }
}

#[derive(Deserialize)]
struct FolderInput {
    name: String,
}

/// Show one of those folders, or add its songs to Apple Music.
async fn named_folder_action(
    State(state): State<AppState>,
    Path(action): Path<String>,
    payload: Result<Json<FolderInput>, JsonRejection>,
) -> Response {
    let input = match payload {
        Ok(Json(input)) => input,
        Err(error) => return json_error(error),
    };
    let done = tokio::task::spawn_blocking(move || -> std::io::Result<Value> {
        let folder = state.folder.existing(&input.name)?;
        match action.as_str() {
            "open" => {
                crate::folder::show(&folder)?;
                Ok(json!({ "path": folder }))
            }
            "music" if state.music.available() => Ok(json!(state.music.add(&folder)?)),
            "music" => Err(std::io::Error::other(
                "Apple Music isn’t on this computer. Open the folder and copy the songs instead.",
            )),
            _ => Err(std::io::Error::other("Unknown folder action")),
        }
    });
    match done.await {
        Ok(Ok(done)) => Json(done).into_response(),
        Ok(Err(e)) => api_error(StatusCode::BAD_REQUEST, "folder_error", e),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, "folder_error", e),
    }
}

fn api_error(status: StatusCode, code: &str, message: impl ToString) -> Response {
    (
        status,
        Json(json!({"error":{"code":code,"message":message.to_string()}})),
    )
        .into_response()
}

fn json_error(rejection: JsonRejection) -> Response {
    let status = rejection.status();
    let message = if status == StatusCode::PAYLOAD_TOO_LARGE {
        "The request exceeds the 8 KiB limit."
    } else if status == StatusCode::UNSUPPORTED_MEDIA_TYPE {
        "Send the request as application/json."
    } else {
        "Send a JSON object with a URL string and, for downloads, an optional format_id string."
    };
    // Do not echo malformed request values: a media URL may contain a token.
    api_error(status, "invalid_request", message)
}

fn allowed_origin(origin: &str, port: u16) -> bool {
    if origin == format!("http://127.0.0.1:{port}")
        || origin == format!("http://localhost:{port}")
        || origin == format!("http://[::1]:{port}")
    {
        return true;
    }
    origin
        .strip_prefix("chrome-extension://")
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b)))
}

fn response_headers(mut response: Response, allowed_origin: Option<&str>) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'"));
    headers.append(header::VARY, HeaderValue::from_static("Origin"));
    if let Some(origin) = allowed_origin {
        if let Ok(value) = HeaderValue::from_str(origin) {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
        }
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, POST, OPTIONS"),
        );
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("content-type, x-pawket-token"),
        );
    }
    response
}

/// A link handed to the page by another website. The address bar, share
/// sheets and the desktop app send `none`; browsers too old to say are let
/// through, as a lookup saves nothing.
fn shared_from_another_site(request: &Request) -> bool {
    let site = request
        .headers()
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok());
    request.method() == Method::GET
        && request.uri().path() == "/"
        && request.uri().query().is_some_and(|query| !query.is_empty())
        && matches!(site, Some("cross-site" | "same-site"))
}

async fn guard(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let raw_origin = request.headers().get(header::ORIGIN);
    let origin = raw_origin.and_then(|v| v.to_str().ok()).map(str::to_owned);
    let origin_is_valid = request.headers().get_all(header::ORIGIN).iter().count() <= 1
        && match raw_origin {
            Some(_) => origin
                .as_ref()
                .is_some_and(|value| allowed_origin(value, state.port)),
            None => true,
        };
    let cors_origin = if origin_is_valid {
        origin.as_deref()
    } else {
        None
    };
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let valid_host = [
        format!("127.0.0.1:{}", state.port),
        format!("localhost:{}", state.port),
        format!("[::1]:{}", state.port),
    ];
    if !valid_host.iter().any(|h| h == host) {
        return response_headers(
            api_error(
                StatusCode::FORBIDDEN,
                "invalid_host",
                "Use the local Pawket address.",
            ),
            cors_origin,
        );
    }
    if !origin_is_valid {
        return response_headers(
            api_error(
                StatusCode::FORBIDDEN,
                "origin_denied",
                "This origin is not allowed.",
            ),
            None,
        );
    }
    if shared_from_another_site(&request) {
        // Load the page without the link: another site may not start lookups.
        return response_headers(
            (StatusCode::SEE_OTHER, [(header::LOCATION, "/")]).into_response(),
            None,
        );
    }
    if request.method() == Method::OPTIONS {
        let method = request
            .headers()
            .get(header::ACCESS_CONTROL_REQUEST_METHOD)
            .and_then(|value| value.to_str().ok());
        if origin.is_none() || !matches!(method, Some("GET" | "POST")) {
            return response_headers(
                api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_preflight",
                    "Use a permitted origin and GET or POST.",
                ),
                cors_origin,
            );
        }
        let requested_headers = request
            .headers()
            .get(header::ACCESS_CONTROL_REQUEST_HEADERS)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        if requested_headers
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .any(|name| {
                !name.eq_ignore_ascii_case("content-type")
                    && !name.eq_ignore_ascii_case("x-pawket-token")
            })
        {
            return response_headers(
                api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_preflight",
                    "The requested headers are not allowed.",
                ),
                cors_origin,
            );
        }
        return response_headers(StatusCode::NO_CONTENT.into_response(), cors_origin);
    }
    // History and jobs list what the user saved, so reading them needs pairing too.
    let path = request.uri().path();
    // Learned routes name the sites the user visited.
    // Folder names say what someone keeps.
    let is_private_read = path.starts_with("/v1/history")
        || path.starts_with("/v1/folders")
        || path.starts_with("/v1/jobs")
        || path.starts_with("/v1/phone")
        || path.starts_with("/v1/always")
        || path.starts_with("/v1/routes");
    let requires_token =
        path.starts_with("/v1/") && (request.method() == Method::POST || is_private_read);
    if requires_token
        && request
            .headers()
            .get("x-pawket-token")
            .and_then(|v| v.to_str().ok())
            != Some(state.token.as_str())
    {
        // Keep CORS headers on errors so extensions can display pairing help.
        return response_headers(
            api_error(
                StatusCode::UNAUTHORIZED,
                "pairing_required",
                "Pawket needs pairing. Open Connection and paste your pairing code.",
            ),
            cors_origin,
        );
    }
    if request.uri().path() == "/"
        && origin
            .as_ref()
            .is_some_and(|o| o.starts_with("chrome-extension://"))
    {
        return response_headers(
            api_error(
                StatusCode::FORBIDDEN,
                "pairing_required",
                "Copy the pairing code from the Pawket website.",
            ),
            cors_origin,
        );
    }
    response_headers(next.run(request).await, cors_origin)
}

async fn index(State(state): State<AppState>) -> Html<String> {
    Html(INDEX.replace("__SESSION_TOKEN__", &state.token))
}

async fn style() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], STYLE)
}

#[derive(Deserialize)]
struct InspectInput {
    url: String,
}

async fn inspect(
    State(state): State<AppState>,
    payload: Result<Json<InspectInput>, JsonRejection>,
) -> Response {
    let input = match payload {
        Ok(Json(input)) => input,
        Err(error) => return json_error(error),
    };
    let Ok(_permit) = state.lookups.clone().try_acquire_owned() else {
        return api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "busy",
            "Pawket is looking up three links already. Try again in a moment.",
        );
    };
    prune_files(&state).await;
    state.engine.read_ahead(&input.url);
    match state.engine.inspect(&input.url).await {
        Ok(info) => Json(remember_inspection(&state, &input.url, info).await).into_response(),
        Err(error) => api_error(StatusCode::UNPROCESSABLE_ENTITY, error.code(), error),
    }
}

async fn remember_inspection(state: &AppState, original_url: &str, media: MediaInfo) -> MediaInfo {
    let id = Uuid::new_v4().simple().to_string();
    let mut response = media.clone();
    for (index, format) in response.formats.iter_mut().enumerate() {
        // The existing format_id field becomes an opaque, per-inspection
        // choice. No extra browser/API fields are needed to bind the selection.
        format.id = format!("plan_{id}_{index}");
    }
    let mut plans = state.plans.lock().await;
    plans.retain(|_, plan| plan.created.elapsed() < PLAN_TTL);
    if plans.len() >= MAX_PLANS {
        if let Some(oldest) = plans
            .iter()
            .min_by_key(|(_, plan)| plan.created)
            .map(|(id, _)| id.clone())
        {
            plans.remove(&oldest);
        }
    }
    plans.insert(
        id,
        InspectionPlan {
            original_url: original_url.trim().into(),
            media,
            created: Instant::now(),
        },
    );
    response
}

#[derive(Deserialize)]
struct DownloadInput {
    url: String,
    format_id: Option<String>,
    /// Which surface is asking; background jobs are grouped by it.
    client: Option<String>,
    #[serde(default)]
    save_to_folder: bool,
    /// Save into this folder inside the Pawket folder, making it if needed.
    folder: Option<String>,
}

const MAX_CLIENT_CHARS: usize = 24;

/// A short, plain tag for the surface that started a job.
fn client_tag(input: &DownloadInput) -> String {
    let tag: String = input
        .client
        .as_deref()
        .unwrap_or("api")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(MAX_CLIENT_CHARS)
        .collect();
    if tag.is_empty() {
        "api".to_owned()
    } else {
        tag
    }
}

// The error is the HTTP response sent straight back to the client, so boxing
// it would only add an allocation on the error path.
#[allow(clippy::result_large_err)]
async fn planned_selection(
    state: &AppState,
    input: &DownloadInput,
) -> Result<(MediaInfo, MediaFormat), Response> {
    if let Some(shortcut @ ("quick-mp3" | "quick-original")) = input.format_id.as_deref() {
        return state
            .engine
            .audio_selection(&input.url, shortcut == "quick-original")
            .await
            .map_err(|error| api_error(StatusCode::UNPROCESSABLE_ENTITY, error.code(), error));
    }
    let Some(format_id) = input.format_id.as_deref() else {
        // One-shot callers may omit format_id. Inspect and choose at this moment.
        let info =
            state.engine.inspect(&input.url).await.map_err(|error| {
                api_error(StatusCode::UNPROCESSABLE_ENTITY, error.code(), error)
            })?;
        let format = info.formats.first().cloned().ok_or_else(|| {
            api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "format_unavailable",
                "No files found at that link.",
            )
        })?;
        return Ok((info, format));
    };
    let Some((plan_id, index)) = format_id
        .strip_prefix("plan_")
        .and_then(|value| value.rsplit_once('_'))
    else {
        return Err(api_error(
            StatusCode::CONFLICT,
            "inspection_required",
            "Find the link’s files first, then pick one.",
        ));
    };
    let index = index.parse::<usize>().map_err(|_| {
        api_error(
            StatusCode::CONFLICT,
            "inspection_required",
            "Find the link’s files again and pick one.",
        )
    })?;
    let plan = {
        let mut plans = state.plans.lock().await;
        plans.retain(|_, plan| plan.created.elapsed() < PLAN_TTL);
        plans.get(plan_id).cloned()
    }
    .ok_or_else(|| {
        api_error(
            StatusCode::CONFLICT,
            "inspection_expired",
            "That list of files is out of date. Press Find again.",
        )
    })?;
    if input.url.trim() != plan.original_url && input.url.trim() != plan.media.source_url {
        return Err(api_error(
            StatusCode::CONFLICT,
            "inspection_mismatch",
            "That file belongs to a different link. Press Find again.",
        ));
    }
    let format = plan.media.formats.get(index).cloned().ok_or_else(|| {
        api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "format_unavailable",
            "Pick one of the files in the list.",
        )
    })?;
    Ok((plan.media, format))
}

async fn download(
    State(state): State<AppState>,
    payload: Result<Json<DownloadInput>, JsonRejection>,
) -> Response {
    let input = match payload {
        Ok(Json(input)) => input,
        Err(error) => return json_error(error),
    };
    let Ok(_permit) = state.slots.clone().try_acquire_owned() else {
        return api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "busy",
            "Pawket is busy with three things already. Try again in a moment.",
        );
    };
    prune_files(&state).await;
    let (info, format) = match planned_selection(&state, &input).await {
        Ok(selected) => selected,
        Err(response) => return response,
    };
    let id = Uuid::new_v4().simple().to_string();
    match perform_download(&state, &id, &info, &format, &Progress::default()).await {
        Ok((result, url)) => {
            let mut body = json!({"id":id,"filename":result.filename,"bytes":result.bytes,"url":url,"source_url":result.source_url});
            if let Some(note) = result.note {
                body["note"] = note.into();
            }
            Json(body).into_response()
        }
        Err(error) => api_error(StatusCode::UNPROCESSABLE_ENTITY, error.code(), error),
    }
}

/// Download one format into this session, register its ticketed file link
/// and record it in the history. Shared by the direct and background paths.
async fn perform_download(
    state: &AppState,
    id: &str,
    info: &MediaInfo,
    format: &MediaFormat,
    progress: &Progress,
) -> Result<(DownloadResult, String), PawketError> {
    let directory = state.session.path().join(id);
    let result = match state
        .engine
        .download_format_tracked(info, format, &directory, progress)
        .await
    {
        Ok(result) => result,
        Err(error) => {
            // This is a server-created UUID child of our own temporary session.
            let _ = fs::remove_dir_all(&directory).await;
            return Err(error);
        }
    };
    let ticket = Uuid::new_v4().simple().to_string();
    let saved = SavedFile {
        path: PathBuf::from(&result.path),
        filename: result.filename.clone(),
        bytes: result.bytes,
        ticket: ticket.clone(),
        created: Instant::now(),
    };
    state.files.lock().await.insert(id.to_owned(), saved);
    prune_files(state).await;
    let title = if matches!(
        format.id.as_str(),
        "ytdlp-quick-mp3" | "ytdlp-quick-original"
    ) {
        FilePath::new(&result.filename)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&result.filename)
    } else {
        &info.title
    };
    let entry = HistoryEntry::now(
        title,
        &result.source_url,
        &result.filename,
        result.bytes,
        &info.provider,
    );
    if let Err(error) = state.history.record(entry).await {
        // The download itself succeeded; history is a convenience.
        eprintln!("Pawket could not update its download history: {error}");
    }
    Ok((result, format!("/v1/files/{id}?ticket={ticket}")))
}

/// Start a download that keeps running after this request returns.
async fn start_job(
    State(state): State<AppState>,
    payload: Result<Json<DownloadInput>, JsonRejection>,
) -> Response {
    let input = match payload {
        Ok(Json(input)) => input,
        Err(error) => return json_error(error),
    };
    match enqueue(&state, input).await {
        Ok(id) => Json(json!({ "id": id, "jobs": state.jobs.list() })).into_response(),
        Err(refusal) => refusal,
    }
}

/// Queue the file a request means, and give the new job's id.
#[allow(clippy::result_large_err)]
async fn enqueue(state: &AppState, input: DownloadInput) -> Result<String, Response> {
    state.jobs.check_admission().map_err(job_error)?;
    let source = match pawket_core::validate_public_url(&input.url) {
        Ok(url) => url.to_string(),
        Err(error) => {
            return Err(api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                error.code(),
                error,
            ))
        }
    };
    // Reusing an inspection plan needs no work slot. One-shot shortcuts can
    // inspect a source, so keep those subprocesses under the same global cap.
    let needs_inspection = input.format_id.is_none()
        || matches!(
            input.format_id.as_deref(),
            Some("quick-mp3" | "quick-original")
        );
    let inspection_slot = if needs_inspection {
        match state.slots.clone().try_acquire_owned() {
            Ok(slot) => Some(slot),
            Err(_) => return Err(api_error(StatusCode::TOO_MANY_REQUESTS, "busy", "Pawket is already inspecting or downloading three sources. Try this one-shot save again shortly.")),
        }
    } else {
        None
    };
    prune_files(state).await;
    let (info, format) = planned_selection(state, &input).await?;
    drop(inspection_slot);
    let named = input
        .folder
        .as_deref()
        .filter(|name| !name.trim().is_empty());
    let save_to_folder = input.save_to_folder || named.is_some();
    let mut folder = None;
    if save_to_folder {
        match state.folder.destination_in(named) {
            Err(error) => return Err(api_error(StatusCode::BAD_REQUEST, "folder_error", error)),
            // The name it really has, which may differ in capitals.
            Ok(path) if named.is_some() => {
                folder = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned());
            }
            Ok(_) => {}
        }
    }
    let spec = JobSpec {
        source_url: source,
        selection: Selection::capture(input.format_id.as_deref(), &info, &format),
        save_to_folder,
        folder,
    };
    queue(state, &client_tag(&input), spec, info, format)
}

#[allow(clippy::result_large_err)]
fn queue(
    state: &AppState,
    client: &str,
    spec: JobSpec,
    info: MediaInfo,
    format: MediaFormat,
) -> Result<String, Response> {
    let id = Uuid::new_v4().simple().to_string();
    // A queued playlist would otherwise hold its whole list once per item.
    let info = MediaInfo {
        formats: vec![format.clone()],
        captions: Vec::new(),
        unsupported: Vec::new(),
        ..info
    };
    let run = state
        .jobs
        .enqueue(
            &id,
            &info.title,
            format.label.as_deref(),
            client,
            spec.clone(),
        )
        .map_err(job_error)?;
    spawn_job(state.clone(), run, spec, Some((info, format)));
    Ok(id)
}

fn spawn_job(
    state: AppState,
    run: JobRun,
    spec: JobSpec,
    inspected: Option<(MediaInfo, MediaFormat)>,
) {
    tokio::spawn(async move {
        let directory = state
            .session
            .path()
            .join(&run.id)
            .join(run.attempt.to_string());
        // The select drops the entire download future on cancellation. The
        // engine's guards terminate subprocesses and contained descendants.
        // Windows termination is asynchronous, so staging deletion below also
        // tolerates a short delay before process/file handles are released.
        // No cancelled attempt may publish a file.
        let outcome = tokio::select! {
            biased;
            _ = wait_for_signal(run.cancellation()) => None,
            result = prepare_job(&state, &run, &spec, inspected, &directory) => Some(result),
        };
        let mut retained = false;
        match outcome {
            Some(Ok((result, info, _permit))) => {
                // A blocking disk copy cannot be aborted by dropping its
                // JoinHandle. Always await it; the cancellation flag stops
                // copying at the next chunk, then the publication gate refuses
                // the cancelled attempt. The API acknowledges only after this.
                let staged = if spec.save_to_folder {
                    stage_local_copy(&state, &run, &spec, &result)
                        .await
                        .map(Some)
                } else {
                    Ok(None)
                };
                let published = match staged {
                    Ok(staged) => publish_job(&state, &run, &result, staged).await,
                    Err(error) => Err(StoreError::Storage(error)),
                };
                match published {
                    Ok(true) => {
                        retained = !spec.save_to_folder;
                        let entry = HistoryEntry::now(&info.title, &spec.source_url, &result.filename, result.bytes, &info.provider);
                        if let Err(error) = state.history.record(entry).await {
                            eprintln!("Pawket saved the download but could not update history: {error}");
                        }
                        prune_files(&state).await;
                    }
                    Ok(false) => {}, // cancellation or shutdown won publication
                    Err(error) => fail_job(&state, &run, "storage_error", &format!("Could not finish saving this file: {error:?}. Check the folder before retrying.")),
                }
            }
            Some(Err(error)) => fail_job(&state, &run, error.code(), &error.to_string()),
            None => {}
        }
        if !retained {
            cleanup_attempt(&state, &run, &directory, CLEANUP_RETRY_LIMIT).await;
        }
        // Drop acknowledges that the async work and bounded cleanup have
        // finished. Persistent cleanup failures are explicit in the job view.
        drop(run);
    });
}

async fn cleanup_attempt(
    state: &AppState,
    run: &JobRun,
    directory: &FilePath,
    retry_limit: Duration,
) {
    if let Err(error) = remove_attempt_directory(directory, retry_limit).await {
        eprintln!("Pawket could not remove temporary download files: {error}");
        if let Err(error) = state.jobs.cleanup_failed(run, &error.to_string()) {
            eprintln!("Pawket could not save the cleanup failure: {error:?}");
        }
    }
}

async fn remove_attempt_directory(
    directory: &FilePath,
    retry_limit: Duration,
) -> std::io::Result<()> {
    let deadline = Instant::now() + retry_limit;
    loop {
        match fs::remove_dir_all(directory).await {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(error);
                }
                // A terminating Windows descendant or a short-lived file
                // scanner can hold a file open after the download future ends.
                tokio::time::sleep(remaining.min(Duration::from_millis(50))).await;
            }
        }
    }
}

type StagedFile = Option<(tempfile::NamedTempFile, PathBuf)>;

async fn prepare_job(
    state: &AppState,
    run: &JobRun,
    spec: &JobSpec,
    inspected: Option<(MediaInfo, MediaFormat)>,
    directory: &FilePath,
) -> Result<(DownloadResult, MediaInfo, tokio::sync::OwnedSemaphorePermit), PawketError> {
    let permit = state
        .slots
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| PawketError::Storage("Pawket is stopping.".into()))?;
    if !state.jobs.start(run).map_err(|error| {
        PawketError::Storage(format!("Could not record the running download: {error:?}"))
    })? {
        return Err(PawketError::Storage("This download was stopped.".into()));
    }
    let (info, format) = match inspected {
        Some(inspected) => inspected,
        None => {
            spec.selection
                .resolve(&state.engine, &spec.source_url)
                .await?
        }
    };
    let result = state
        .engine
        .download_format_tracked(&info, &format, directory, &run.progress)
        .await?;
    Ok((result, info, permit))
}

async fn stage_local_copy(
    state: &AppState,
    run: &JobRun,
    spec: &JobSpec,
    result: &DownloadResult,
) -> std::io::Result<(tempfile::NamedTempFile, PathBuf)> {
    let folder = state.folder.destination_in(spec.folder.as_deref())?;
    let source = PathBuf::from(&result.path);
    let cancelled = run.cancelled.clone();
    tokio::task::spawn_blocking(move || {
        use std::io::{Read, Write};
        let mut input = std::fs::File::open(source)?;
        let mut temporary = tempfile::NamedTempFile::new_in(&folder)?;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            if cancelled.load(std::sync::atomic::Ordering::Acquire) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "Download cancelled.",
                ));
            }
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            temporary.write_all(&buffer[..count])?;
        }
        temporary.as_file().sync_all()?;
        Ok::<_, std::io::Error>((temporary, folder))
    })
    .await
    .map_err(std::io::Error::other)?
}

async fn publish_job(
    state: &AppState,
    run: &JobRun,
    result: &DownloadResult,
    staged: StagedFile,
) -> Result<bool, StoreError> {
    state.jobs.annotate(run, result.note.as_deref());
    if let Some((temporary, folder)) = staged {
        let name = available_filename(&folder, &result.filename)?;
        let path = folder.join(&name);
        state
            .jobs
            .publish(run, &name, Some(path.clone()), None, result.bytes, || {
                temporary
                    .persist_noclobber(path)
                    .map(|_| ())
                    .map_err(|error| error.error)
            })
    } else {
        let ticket = Uuid::new_v4().simple().to_string();
        let url = format!("/v1/files/{}?ticket={ticket}", run.id);
        let saved = SavedFile {
            path: PathBuf::from(&result.path),
            filename: result.filename.clone(),
            bytes: result.bytes,
            ticket,
            created: Instant::now(),
        };
        let mut files = state.files.lock().await;
        state
            .jobs
            .publish(run, &result.filename, None, Some(url), result.bytes, || {
                files.insert(run.id.clone(), saved);
                Ok(())
            })
    }
}

fn available_filename(folder: &FilePath, filename: &str) -> std::io::Result<String> {
    let name = FilePath::new(filename);
    if name.file_name() != Some(std::ffi::OsStr::new(filename)) || filename.is_empty() {
        return Err(std::io::Error::other("Invalid media filename"));
    }
    let stem = name.file_stem().unwrap_or_default().to_string_lossy();
    let extension = name
        .extension()
        .map(|extension| format!(".{}", extension.to_string_lossy()))
        .unwrap_or_default();
    for index in 1..1000 {
        let candidate = if index == 1 {
            filename.into()
        } else {
            format!("{stem} ({index}){extension}")
        };
        if !folder.join(&candidate).try_exists()? {
            return Ok(candidate);
        }
    }
    Err(std::io::Error::other("Too many files with this name"))
}

fn fail_job(state: &AppState, run: &JobRun, code: &str, message: &str) {
    if let Err(error) = state.jobs.fail(run, code, message) {
        eprintln!("Pawket could not record a failed download: {error:?}");
    }
}

fn job_error(error: StoreError) -> Response {
    match error {
        StoreError::Missing => api_error(
            StatusCode::NOT_FOUND,
            "job_not_found",
            "Pawket no longer has that download. Start it again.",
        ),
        StoreError::Busy => api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "busy",
            format!("{MAX_ACTIVE_JOBS} downloads are already waiting. Let some finish first."),
        ),
        StoreError::Inactive => api_error(
            StatusCode::CONFLICT,
            "job_not_actionable",
            "That download changed state. Refresh the downloads list.",
        ),
        StoreError::Stopping => api_error(
            StatusCode::CONFLICT,
            "job_stopping",
            "Pawket is still stopping this download. Try again in a moment.",
        ),
        StoreError::Storage(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_error",
            format!("Could not save download state: {error}"),
        ),
    }
}

async fn cancel_job(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.jobs.cancel(&id) {
        Ok(stopped) => {
            wait_for_signal(stopped).await;
            Json(json!({"id":id,"jobs":state.jobs.list()})).into_response()
        }
        Err(error) => job_error(error),
    }
}

async fn retry_job(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.jobs.retry(&id) {
        Ok((run, spec)) => {
            spawn_job(state.clone(), run, spec, None);
            Json(json!({"id":id,"jobs":state.jobs.list()})).into_response()
        }
        Err(error) => job_error(error),
    }
}

async fn play_job(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    open_saved(&state, &id, crate::folder::play)
}

async fn show_job(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    open_saved(&state, &id, crate::folder::reveal)
}

/// Open the file a job saved. The path comes from Pawket's own record of
/// the job, never from the request.
fn open_saved(state: &AppState, id: &str, open: fn(&FilePath) -> std::io::Result<()>) -> Response {
    let path = match state.jobs.saved_path(id) {
        Ok(path) => path,
        Err(error) => return job_error(error),
    };
    if !path.is_file() {
        return api_error(
            StatusCode::NOT_FOUND,
            "file_moved",
            "That file isn’t where Pawket saved it. It was moved, renamed or deleted.",
        );
    }
    match open(&path) {
        Ok(()) => Json(json!({ "opened": true })).into_response(),
        Err(_) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "open_failed",
            "Your computer couldn’t open that file.",
        ),
    }
}

async fn list_jobs(State(state): State<AppState>) -> Response {
    prune_files(&state).await;
    Json(json!({ "jobs": state.jobs.list() })).into_response()
}

async fn job_delivered(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.jobs.claim_delivery(&id) {
        Ok(claimed) => Json(json!({ "claimed": claimed })).into_response(),
        Err(error) => job_error(error),
    }
}

async fn clear_jobs(State(state): State<AppState>) -> Response {
    match state.jobs.clear_finished() {
        Ok(()) => Json(json!({ "jobs": state.jobs.list() })).into_response(),
        Err(error) => job_error(StoreError::Storage(error)),
    }
}

async fn routes(State(state): State<AppState>) -> Response {
    Json(state.engine.route_summary()).into_response()
}

async fn history(State(state): State<AppState>) -> Response {
    Json(json!({ "entries": state.history.list().await })).into_response()
}

async fn clear_history(State(state): State<AppState>) -> Response {
    match state.history.clear().await {
        Ok(()) => Json(json!({ "entries": [] })).into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_error",
            format!("Could not clear the download history: {error}"),
        ),
    }
}

async fn prune_files(state: &AppState) {
    let removed = {
        let mut files = state.files.lock().await;
        let expired: Vec<String> = files
            .iter()
            .filter(|(_, saved)| saved.created.elapsed() >= FILE_TTL)
            .map(|(id, _)| id.clone())
            .collect();
        let mut removed = Vec::new();
        for id in expired {
            if let Some(saved) = files.remove(&id) {
                removed.push((id, saved.path));
            }
        }
        while files.len() > MAX_FILES {
            let Some(oldest) = files
                .iter()
                .min_by_key(|(_, saved)| saved.created)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            if let Some(saved) = files.remove(&oldest) {
                removed.push((oldest, saved.path));
            }
        }
        removed
    };
    if !removed.is_empty() {
        let ids: Vec<_> = removed.iter().map(|(id, _)| id.clone()).collect();
        if let Err(error) = state.jobs.expire_prepared(&ids) {
            eprintln!("Pawket could not record expired prepared downloads: {error}");
        }
    }
    // Do not hold the metadata mutex during filesystem operations. A transfer
    // already opened by a browser can finish even after its ticket expires.
    for (_, file) in removed {
        // A retry may have started already. Remove only the expired attempt's
        // directory, never the parent shared by all attempts of a job.
        if let Some(directory) = file
            .parent()
            .filter(|path| path.starts_with(state.session.path()) && *path != state.session.path())
        {
            let _ = fs::remove_dir_all(directory).await;
        }
    }
}

#[derive(Deserialize)]
struct FileQuery {
    ticket: String,
}

async fn file(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: Result<Query<FileQuery>, QueryRejection>,
) -> Response {
    let query = match query {
        Ok(Query(query)) => query,
        Err(_) => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "invalid_ticket",
                "This download link is missing a valid ticket.",
            )
        }
    };
    prune_files(&state).await;
    let saved = state.files.lock().await.get(&id).cloned();
    let Some(saved) = saved else {
        return api_error(
            StatusCode::NOT_FOUND,
            "file_expired",
            "That file has expired. Save it again.",
        );
    };
    if saved.ticket != query.ticket {
        return api_error(
            StatusCode::UNAUTHORIZED,
            "invalid_ticket",
            "That download link isn’t valid.",
        );
    }
    match fs::File::open(&saved.path).await {
        Ok(file) => {
            let mut headers = HeaderMap::new();
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            );
            if let Ok(value) = HeaderValue::from_str(&saved.bytes.to_string()) {
                headers.insert(header::CONTENT_LENGTH, value);
            }
            let escaped_name = saved
                .filename
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || " ._-".contains(*c))
                .collect::<String>();
            if let Ok(value) =
                HeaderValue::from_str(&format!("attachment; filename=\"{escaped_name}\""))
            {
                headers.insert(header::CONTENT_DISPOSITION, value);
            }
            (headers, Body::from_stream(ReaderStream::new(file))).into_response()
        }
        Err(_) => api_error(
            StatusCode::NOT_FOUND,
            "file_expired",
            "That file is no longer here. Save it again.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use pawket_core::MediaKind;
    use tower::ServiceExt;

    const PORT: u16 = 3987;
    const EXTENSION: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop";

    async fn fixture() -> (tempfile::TempDir, AppState, Router) {
        let directory = tempfile::tempdir().unwrap();
        let state = AppState::new(Engine::new().unwrap(), PORT, directory.path())
            .await
            .unwrap();
        let router = build_router(state.clone(), None);
        (directory, state, router)
    }

    fn request(
        method: Method,
        path: &str,
        origin: Option<&str>,
        token: Option<&str>,
        body: &str,
    ) -> Request {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, format!("127.0.0.1:{PORT}"));
        if let Some(origin) = origin {
            request = request.header(header::ORIGIN, origin);
        }
        if let Some(token) = token {
            request = request.header("x-pawket-token", token);
        }
        if !body.is_empty() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        request.body(Body::from(body.to_owned())).unwrap()
    }

    async fn error_code(response: Response) -> String {
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
        let bytes = to_bytes(response.into_body(), 16384).await.unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()["error"]["code"]
            .as_str()
            .unwrap()
            .into()
    }

    async fn add_saved(state: &AppState, id: &str, bytes: u64, created: Instant) {
        let directory = state.session.path().join(id);
        fs::create_dir(&directory).await.unwrap();
        let path = directory.join("clip.mp4");
        fs::write(&path, b"media").await.unwrap();
        state.files.lock().await.insert(
            id.into(),
            SavedFile {
                path,
                filename: "clip.mp4".into(),
                bytes,
                ticket: "correct-ticket".into(),
                created,
            },
        );
    }

    fn media(url: &str, file: &str) -> MediaInfo {
        MediaInfo {
            source_url: url.into(),
            title: "Clip".into(),
            formats: vec![MediaFormat {
                id: "source-1".into(),
                url: file.into(),
                extension: "mp4".into(),
                mime_type: "video/mp4".into(),
                kind: MediaKind::Video,
                size_bytes: None,
                ..MediaFormat::default()
            }],
            ..MediaInfo::default()
        }
    }

    fn queued_fixture(state: &AppState, id: &str) -> JobRun {
        let info = media("https://example.com/watch", "https://example.com/a.mp4");
        state
            .jobs
            .enqueue(
                id,
                "Clip",
                Some("720p"),
                "web",
                JobSpec {
                    source_url: info.source_url.clone(),
                    selection: Selection::capture(None, &info, &info.formats[0]),
                    save_to_folder: false,
                    folder: None,
                },
            )
            .unwrap()
    }

    #[test]
    fn origins_are_exact_and_chrome_ids_are_validated() {
        assert!(allowed_origin("http://127.0.0.1:3987", PORT));
        assert!(allowed_origin(EXTENSION, PORT));
        for bad in [
            "https://evil.example",
            "http://127.0.0.1:3987.evil.example",
            "http://localhost:80",
            "null",
            "chrome-extension://bad",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/evil",
        ] {
            assert!(!allowed_origin(bad, PORT), "{bad}");
        }
    }

    #[tokio::test]
    async fn wrong_host_and_untrusted_origin_are_rejected() {
        let (_directory, _state, router) = fixture().await;
        let mut wrong_host = request(Method::GET, "/health", None, None, "");
        wrong_host.headers_mut().insert(
            header::HOST,
            HeaderValue::from_static("rebound.example:3987"),
        );
        let response = router.clone().oneshot(wrong_host).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(error_code(response).await, "invalid_host");
        let response = router
            .oneshot(request(
                Method::GET,
                "/health",
                Some("https://evil.example"),
                None,
                "",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .is_none());
        assert_eq!(error_code(response).await, "origin_denied");
    }

    #[tokio::test]
    async fn pairing_errors_are_readable_by_allowed_extensions() {
        let (_directory, _state, router) = fixture().await;
        for token in [None, Some("wrong-token")] {
            let response = router
                .clone()
                .oneshot(request(
                    Method::POST,
                    "/v1/inspect",
                    Some(EXTENSION),
                    token,
                    r#"{"url":"https://example.com/file.mp4"}"#,
                ))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            assert_eq!(
                response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
                EXTENSION
            );
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            assert_eq!(error_code(response).await, "pairing_required");
        }
    }

    #[tokio::test]
    async fn learned_routes_need_pairing_and_name_the_network() {
        let (_directory, state, router) = fixture().await;
        let unpaired = router
            .clone()
            .oneshot(request(Method::GET, "/v1/routes", None, None, ""))
            .await
            .unwrap();
        assert_eq!(unpaired.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(error_code(unpaired).await, "pairing_required");
        let paired = router
            .oneshot(request(
                Method::GET,
                "/v1/routes",
                None,
                Some(&state.token),
                "",
            ))
            .await
            .unwrap();
        assert_eq!(paired.status(), StatusCode::OK);
        let bytes = to_bytes(paired.into_body(), 16384).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(body["network"].is_string());
        assert_eq!(body["entries"], json!([]));
    }

    #[tokio::test]
    async fn another_site_cannot_make_the_page_look_a_link_up() {
        let (_directory, _state, router) = fixture().await;
        let shared = "/?url=https%3A%2F%2Fexample.com%2Fa.mp3";
        let fetch = |site: Option<&'static str>| {
            let mut request = request(Method::GET, shared, None, None, "");
            if let Some(site) = site {
                request
                    .headers_mut()
                    .insert("sec-fetch-site", HeaderValue::from_static(site));
            }
            router.clone().oneshot(request)
        };
        let response = fetch(Some("cross-site")).await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[header::LOCATION], "/");
        let response = fetch(Some("same-site")).await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        // The address bar, a share sheet, the desktop app and old browsers.
        for site in [Some("none"), Some("same-origin"), None] {
            let response = fetch(site).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{site:?}");
        }
    }

    #[tokio::test]
    async fn the_page_can_be_installed_and_receive_shared_links() {
        let (_directory, _state, router) = fixture().await;
        let response = router
            .clone()
            .oneshot(request(
                Method::GET,
                "/manifest.webmanifest",
                None,
                None,
                "",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/manifest+json"
        );
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(manifest["share_target"]["action"], "/");
        assert_eq!(manifest["share_target"]["params"]["url"], "url");
        // iPhones keep the shortcut as a file.
        let response = router
            .clone()
            .oneshot(request(Method::GET, "/Pawket.shortcut", None, None, ""))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_DISPOSITION],
            "attachment; filename=\"Pawket.shortcut\""
        );
        for icon in manifest["icons"].as_array().unwrap() {
            let path = icon["src"].as_str().unwrap();
            let response = router
                .clone()
                .oneshot(request(Method::GET, path, None, None, ""))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            assert!(bytes.starts_with(b"\x89PNG"), "{path}");
        }
        // A shared link arrives as a query on the page itself.
        let page = router
            .oneshot(request(
                Method::GET,
                "/?url=https%3A%2F%2Fexample.com%2Fv",
                None,
                None,
                "",
            ))
            .await
            .unwrap();
        assert_eq!(page.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn extension_cannot_read_the_website_pairing_token() {
        let (_directory, _state, router) = fixture().await;
        let response = router
            .oneshot(request(Method::GET, "/", Some(EXTENSION), None, ""))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(error_code(response).await, "pairing_required");
    }

    #[tokio::test]
    async fn preflight_allows_the_pairing_header_without_requiring_a_token() {
        let (_directory, _state, router) = fixture().await;
        let mut preflight = request(Method::OPTIONS, "/v1/inspect", Some(EXTENSION), None, "");
        preflight.headers_mut().insert(
            header::ACCESS_CONTROL_REQUEST_METHOD,
            HeaderValue::from_static("POST"),
        );
        preflight.headers_mut().insert(
            header::ACCESS_CONTROL_REQUEST_HEADERS,
            HeaderValue::from_static("content-type, x-pawket-token"),
        );
        let response = router.oneshot(preflight).await.unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            EXTENSION
        );
    }

    #[tokio::test]
    async fn malformed_json_and_unsafe_urls_have_structured_errors() {
        let (_directory, state, router) = fixture().await;
        let response = router
            .clone()
            .oneshot(request(
                Method::POST,
                "/v1/inspect",
                Some(EXTENSION),
                Some(&state.token),
                "{",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(error_code(response).await, "invalid_request");
        let response = router
            .oneshot(request(
                Method::POST,
                "/v1/inspect",
                Some(EXTENSION),
                Some(&state.token),
                r#"{"url":"file:///private/file.mp4"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            EXTENSION
        );
        assert_eq!(error_code(response).await, "invalid_url");
    }

    #[tokio::test]
    async fn configured_proxy_rejection_is_an_actionable_api_error() {
        // Never change or clear inherited proxy policy. Without a configured
        // proxy this particular test makes no request to the public network.
        if ![
            "HTTPS_PROXY",
            "https_proxy",
            "ALL_PROXY",
            "all_proxy",
            "HTTP_PROXY",
            "http_proxy",
        ]
        .iter()
        .any(|key| std::env::var(key).is_ok_and(|value| !value.trim().is_empty()))
        {
            return;
        }
        let (_directory, state, router) = fixture().await;
        let response = router
            .oneshot(request(
                Method::POST,
                "/v1/inspect",
                Some(EXTENSION),
                Some(&state.token),
                r#"{"url":"https://example.com/file.mp4?secret=do-not-echo"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            EXTENSION
        );
        let bytes = to_bytes(response.into_body(), 16384).await.unwrap();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(!text.contains("do-not-echo"));
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap()["error"]["code"],
            "proxy_unsupported"
        );
    }

    #[tokio::test]
    async fn file_tickets_are_required_and_stream_original_bytes() {
        let (_directory, state, router) = fixture().await;
        add_saved(&state, "one", 5, Instant::now()).await;
        let response = router
            .clone()
            .oneshot(request(Method::GET, "/v1/files/one", None, None, ""))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(error_code(response).await, "invalid_ticket");
        let response = router
            .clone()
            .oneshot(request(
                Method::GET,
                "/v1/files/one?ticket=wrong",
                None,
                None,
                "",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(error_code(response).await, "invalid_ticket");
        let response = router
            .oneshot(request(
                Method::GET,
                "/v1/files/one?ticket=correct-ticket",
                None,
                None,
                "",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_DISPOSITION],
            "attachment; filename=\"clip.mp4\""
        );
        assert_eq!(
            to_bytes(response.into_body(), 1024).await.unwrap().as_ref(),
            b"media"
        );
    }

    #[tokio::test]
    async fn expired_files_lose_their_tickets_and_are_removed() {
        let (_directory, state, router) = fixture().await;
        add_saved(
            &state,
            "old",
            5,
            Instant::now() - FILE_TTL - Duration::from_secs(1),
        )
        .await;
        let response = router
            .oneshot(request(
                Method::GET,
                "/v1/files/old?ticket=correct-ticket",
                None,
                None,
                "",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(error_code(response).await, "file_expired");
        assert!(!state.session.path().join("old").exists());
    }

    #[tokio::test]
    async fn retention_evicts_oldest_and_keeps_large_files() {
        let (_directory, state, _router) = fixture().await;
        let now = Instant::now();
        for index in 0..=MAX_FILES {
            add_saved(
                &state,
                &format!("file-{index}"),
                1,
                now - Duration::from_secs((MAX_FILES - index) as u64),
            )
            .await;
        }
        prune_files(&state).await;
        assert_eq!(state.files.lock().await.len(), MAX_FILES);
        assert!(!state.files.lock().await.contains_key("file-0"));
        assert!(!state.session.path().join("file-0").exists());
        add_saved(&state, "large", 1024 * 1024 * 1024, Instant::now()).await;
        prune_files(&state).await;
        assert!(state.files.lock().await.contains_key("large"));
    }

    #[tokio::test]
    async fn session_cleanup_preserves_the_user_output_directory() {
        let directory = tempfile::tempdir().unwrap();
        let user_file = directory.path().join("keep.txt");
        fs::write(&user_file, b"existing file").await.unwrap();
        let state = AppState::new(Engine::new().unwrap(), PORT, directory.path())
            .await
            .unwrap();
        add_saved(&state, "one", 5, Instant::now()).await;
        let session = state.session.path().to_owned();
        drop(state);
        assert!(!session.exists());
        assert_eq!(fs::read(user_file).await.unwrap(), b"existing file");
    }

    #[tokio::test]
    async fn inspected_choices_do_not_drift_between_tabs_or_reinspections() {
        let (_directory, state, _router) = fixture().await;
        let url = "https://example.com/post";
        let first =
            remember_inspection(&state, url, media(url, "https://example.com/first.mp4")).await;
        let second =
            remember_inspection(&state, url, media(url, "https://example.com/second.mp4")).await;
        assert_ne!(first.formats[0].id, second.formats[0].id);
        let first_input = DownloadInput {
            url: url.into(),
            format_id: Some(first.formats[0].id.clone()),
            client: None,
            save_to_folder: false,
            folder: None,
        };
        let (_, selected) = planned_selection(&state, &first_input).await.unwrap();
        assert_eq!(selected.url, "https://example.com/first.mp4");
        let wrong_url = DownloadInput {
            url: "https://example.com/other".into(),
            format_id: first_input.format_id,
            client: None,
            save_to_folder: false,
            folder: None,
        };
        assert_eq!(
            error_code(planned_selection(&state, &wrong_url).await.unwrap_err()).await,
            "inspection_mismatch"
        );
    }

    #[tokio::test]
    async fn expired_inspection_requests_an_explicit_refresh() {
        let (_directory, state, _router) = fixture().await;
        let url = "https://example.com/post";
        let response =
            remember_inspection(&state, url, media(url, "https://example.com/clip.mp4")).await;
        for plan in state.plans.lock().await.values_mut() {
            plan.created = Instant::now() - PLAN_TTL - Duration::from_secs(1);
        }
        let input = DownloadInput {
            url: url.into(),
            format_id: Some(response.formats[0].id.clone()),
            client: None,
            save_to_folder: false,
            folder: None,
        };
        let error = planned_selection(&state, &input).await.unwrap_err();
        assert_eq!(error.status(), StatusCode::CONFLICT);
        assert_eq!(error_code(error).await, "inspection_expired");
    }

    #[tokio::test]
    async fn history_needs_pairing_and_lists_then_clears_saved_files() {
        let (_directory, state, router) = fixture().await;
        let unpaired = router
            .clone()
            .oneshot(request(Method::GET, "/v1/history", None, None, ""))
            .await
            .unwrap();
        assert_eq!(unpaired.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(error_code(unpaired).await, "pairing_required");

        let entry = HistoryEntry::now("Clip", "https://example.com/a", "clip.mp4", 42, "x");
        state.history.record(entry).await.unwrap();
        let listed = router
            .clone()
            .oneshot(request(
                Method::GET,
                "/v1/history",
                None,
                Some(&state.token),
                "",
            ))
            .await
            .unwrap();
        assert_eq!(listed.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(listed.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(body["entries"][0]["filename"], "clip.mp4");
        assert_eq!(body["entries"][0]["bytes"], 42);

        let cleared = router
            .oneshot(request(
                Method::POST,
                "/v1/history/clear",
                None,
                Some(&state.token),
                "",
            ))
            .await
            .unwrap();
        assert_eq!(cleared.status(), StatusCode::OK);
        assert!(state.history.list().await.is_empty());
    }

    #[tokio::test]
    async fn jobs_need_pairing_report_progress_and_can_be_marked_delivered() {
        let (_directory, state, router) = fixture().await;
        let unpaired = router
            .clone()
            .oneshot(request(Method::GET, "/v1/jobs", None, None, ""))
            .await
            .unwrap();
        assert_eq!(unpaired.status(), StatusCode::UNAUTHORIZED);

        let run = queued_fixture(&state, "job1");
        state.jobs.start(&run).unwrap();
        let listed = router
            .clone()
            .oneshot(request(
                Method::GET,
                "/v1/jobs",
                None,
                Some(&state.token),
                "",
            ))
            .await
            .unwrap();
        let body: Value =
            serde_json::from_slice(&to_bytes(listed.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(body["jobs"][0]["status"], "running");
        assert_eq!(body["jobs"][0]["bytes_done"], 0);
        assert!(body["jobs"][0]["bytes_total"].is_null());
        assert_eq!(body["jobs"][0]["delivered"], false);

        state
            .jobs
            .publish(
                &run,
                "clip.mp4",
                None,
                Some("/v1/files/job1?ticket=t".into()),
                123,
                || Ok(()),
            )
            .unwrap();
        let delivered = router
            .clone()
            .oneshot(request(
                Method::POST,
                "/v1/jobs/job1/delivered",
                None,
                Some(&state.token),
                "",
            ))
            .await
            .unwrap();
        assert_eq!(delivered.status(), StatusCode::OK);
        let claim: Value =
            serde_json::from_slice(&to_bytes(delivered.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(claim["claimed"], true);
        assert!(state.jobs.list()[0].delivered);

        let missing = router
            .oneshot(request(
                Method::POST,
                "/v1/jobs/nope/delivered",
                None,
                Some(&state.token),
                "",
            ))
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        assert_eq!(error_code(missing).await, "job_not_found");
    }

    #[tokio::test]
    async fn only_a_file_pawket_saved_and_still_has_can_be_opened() {
        let (directory, state, router) = fixture().await;
        let ask = |path: String, token: Option<String>| {
            let router = router.clone();
            async move {
                router
                    .oneshot(request(Method::POST, &path, None, token.as_deref(), ""))
                    .await
                    .unwrap()
            }
        };
        let token = Some(state.token.clone());
        let publish = |id: &str, path: Option<PathBuf>| {
            let run = queued_fixture(&state, id);
            state.jobs.start(&run).unwrap();
            state
                .jobs
                .publish(&run, "clip.mp4", path, None, 5, || Ok(()))
                .unwrap();
        };
        queued_fixture(&state, "waiting");
        // One went to the browser, one is in the folder, one left it.
        publish("browser", None);
        let here = directory.path().join("clip.mp4");
        fs::write(&here, b"video").await.unwrap();
        publish("here", Some(here.clone()));
        publish("gone", Some(directory.path().join("gone.mp4")));

        assert_eq!(state.jobs.saved_path("here").unwrap(), here);
        let openable: Vec<_> = state
            .jobs
            .list()
            .into_iter()
            .filter(|job| job.openable)
            .map(|job| job.id)
            .collect();
        assert_eq!(openable.len(), 2);
        assert!(!openable.contains(&"browser".to_string()));

        for action in ["play", "show"] {
            let path = |id: &str| format!("/v1/jobs/{id}/{action}");
            let unpaired = ask(path("here"), None).await;
            assert_eq!(unpaired.status(), StatusCode::UNAUTHORIZED);
            for (id, status, code) in [
                ("nope", StatusCode::NOT_FOUND, "job_not_found"),
                ("gone", StatusCode::NOT_FOUND, "file_moved"),
                ("waiting", StatusCode::CONFLICT, "job_not_actionable"),
                ("browser", StatusCode::CONFLICT, "job_not_actionable"),
            ] {
                let refused = ask(path(id), token.clone()).await;
                assert_eq!(refused.status(), status, "{id}");
                assert_eq!(error_code(refused).await, code, "{id}");
            }
        }
    }

    #[tokio::test]
    async fn starting_a_job_rejects_a_bad_link_before_queueing() {
        let (_directory, state, router) = fixture().await;
        let response = router
            .oneshot(request(
                Method::POST,
                "/v1/jobs",
                None,
                Some(&state.token),
                r#"{"url":"http://example.com/a.mp4"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error_code(response).await, "invalid_url");
        assert!(state.jobs.list().is_empty());
    }

    #[tokio::test]
    async fn cancel_and_retry_require_pairing_and_cancel_queued_work() {
        let (_directory, state, router) = fixture().await;
        let permits = state.slots.clone().acquire_many_owned(3).await.unwrap();
        let run = queued_fixture(&state, "queue");
        let info = media("https://example.com/watch", "https://example.com/a.mp4");
        let spec = JobSpec {
            source_url: info.source_url.clone(),
            selection: Selection::capture(None, &info, &info.formats[0]),
            save_to_folder: false,
            folder: None,
        };
        spawn_job(
            state.clone(),
            run,
            spec,
            Some((info.clone(), info.formats[0].clone())),
        );
        for action in ["cancel", "retry"] {
            let response = router
                .clone()
                .oneshot(request(
                    Method::POST,
                    &format!("/v1/jobs/queue/{action}"),
                    None,
                    None,
                    "",
                ))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        }
        let response = tokio::time::timeout(
            Duration::from_secs(2),
            router.clone().oneshot(request(
                Method::POST,
                "/v1/jobs/queue/cancel",
                None,
                Some(&state.token),
                "",
            )),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(body["jobs"][0]["status"], "cancelled");
        assert_eq!(body["jobs"][0]["retryable"], true);
        assert_eq!(body["jobs"][0]["cancellable"], false);
        let response = router
            .clone()
            .oneshot(request(
                Method::POST,
                "/v1/jobs/queue/retry",
                None,
                Some(&state.token),
                "",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(state.jobs.list()[0].status, crate::jobs::JobStatus::Queued);
        let cancelled = router
            .clone()
            .oneshot(request(
                Method::POST,
                "/v1/jobs/queue/cancel",
                None,
                Some(&state.token),
                "",
            ))
            .await
            .unwrap();
        assert_eq!(cancelled.status(), StatusCode::OK);
        assert!(state.files.lock().await.is_empty());
        assert!(!state.session.path().join("queue").exists());
        drop(permits);
        let missing = router
            .oneshot(request(
                Method::POST,
                "/v1/jobs/missing/retry",
                None,
                Some(&state.token),
                "",
            ))
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn cancelled_job_cannot_publish_a_prepared_file_or_local_copy() {
        let (_directory, state, _router) = fixture().await;
        let destination = tempfile::tempdir().unwrap();
        let run = queued_fixture(&state, "prepared");
        let stopped = state.jobs.cancel(&run.id).unwrap();
        let source = state.session.path().join("source.mp4");
        fs::write(&source, b"media").await.unwrap();
        let result = DownloadResult {
            filename: "clip.mp4".into(),
            path: source.to_string_lossy().into(),
            bytes: 5,
            source_url: "https://example.com/watch".into(),
            note: None,
        };
        let temporary = tempfile::NamedTempFile::new_in(destination.path()).unwrap();
        std::fs::copy(&source, temporary.path()).unwrap();
        assert!(!publish_job(
            &state,
            &run,
            &result,
            Some((temporary, destination.path().into()))
        )
        .await
        .unwrap());
        assert!(!destination.path().join("clip.mp4").exists());
        assert!(!publish_job(&state, &run, &result, None).await.unwrap());
        assert!(state.files.lock().await.is_empty());
        drop(run);
        wait_for_signal(stopped).await;
    }

    #[tokio::test]
    async fn cancel_response_reports_a_persistent_cleanup_failure() {
        let (_directory, state, router) = fixture().await;
        let run = queued_fixture(&state, "cleanup");
        let path = state.session.path().join("not-a-directory");
        fs::write(&path, b"cannot recursively remove a regular file")
            .await
            .unwrap();
        let worker_state = state.clone();
        let worker_path = path.clone();
        let worker = tokio::spawn(async move {
            wait_for_signal(run.cancellation()).await;
            cleanup_attempt(&worker_state, &run, &worker_path, Duration::ZERO).await;
            drop(run);
        });
        let response = router
            .oneshot(request(
                Method::POST,
                "/v1/jobs/cleanup/cancel",
                None,
                Some(&state.token),
                "",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(body["jobs"][0]["status"], "interrupted");
        assert_eq!(body["jobs"][0]["error"]["code"], "cleanup_failed");
        assert_eq!(body["jobs"][0]["retryable"], true);
        assert!(path.exists(), "the failure fixture must remain in place");
        worker.await.unwrap();
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn staging_cleanup_retries_until_windows_releases_a_file_handle() {
        use std::os::windows::fs::OpenOptionsExt;

        let directory = tempfile::tempdir().unwrap();
        let attempt = directory.path().join("attempt");
        fs::create_dir(&attempt).await.unwrap();
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(attempt.join("locked.part"))
            .unwrap();
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            drop(file);
        });
        remove_attempt_directory(&attempt, CLEANUP_RETRY_LIMIT)
            .await
            .unwrap();
        assert!(!attempt.exists());
        release.await.unwrap();
        // An attempt cancelled before it created any files is already clean.
        remove_attempt_directory(&attempt, Duration::ZERO)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn publishing_a_local_copy_preserves_existing_files_despite_staging_cleanup_failure() {
        let (_directory, state, _router) = fixture().await;
        let destination = tempfile::tempdir().unwrap();
        let run = queued_fixture(&state, "collision");
        fs::write(destination.path().join("clip.mp4"), b"original")
            .await
            .unwrap();
        let temporary = tempfile::NamedTempFile::new_in(destination.path()).unwrap();
        fs::write(temporary.path(), b"new media").await.unwrap();
        let result = DownloadResult {
            filename: "clip.mp4".into(),
            path: temporary.path().to_string_lossy().into(),
            bytes: 9,
            source_url: "https://example.com/watch".into(),
            note: None,
        };
        assert!(publish_job(
            &state,
            &run,
            &result,
            Some((temporary, destination.path().into()))
        )
        .await
        .unwrap());
        assert_eq!(
            fs::read(destination.path().join("clip.mp4")).await.unwrap(),
            b"original"
        );
        assert_eq!(
            fs::read(destination.path().join("clip (2).mp4"))
                .await
                .unwrap(),
            b"new media"
        );
        let cleanup_path = state.session.path().join("not-a-directory");
        fs::write(&cleanup_path, b"cleanup failure fixture")
            .await
            .unwrap();
        cleanup_attempt(&state, &run, &cleanup_path, Duration::ZERO).await;
        let job = &state.jobs.list()[0];
        assert_eq!(job.filename.as_deref(), Some("clip (2).mp4"));
        assert_eq!(job.status, crate::jobs::JobStatus::Done);
        assert!(job.delivered && job.url.is_none());
        assert!(!job.retryable && job.error.is_none());
    }

    #[tokio::test]
    async fn a_job_with_a_folder_is_saved_into_that_folder() {
        let (directory, state, router) = fixture().await;
        let library = directory.path().join("library");
        fs::create_dir(&library).await.unwrap();
        fs::write(
            directory.path().join("save-folder.json"),
            serde_json::to_vec(&library).unwrap(),
        )
        .await
        .unwrap();
        let run = queued_fixture(&state, "named");
        let source = directory.path().join("song.mp3");
        fs::write(&source, b"sound").await.unwrap();
        let result = DownloadResult {
            filename: "song.mp3".into(),
            path: source.to_string_lossy().into(),
            bytes: 5,
            source_url: "https://example.com/watch".into(),
            note: None,
        };
        let spec = JobSpec {
            source_url: "https://example.com/watch".into(),
            selection: Selection::QuickMp3,
            save_to_folder: true,
            folder: Some("iPod Music".into()),
        };
        let staged = stage_local_copy(&state, &run, &spec, &result)
            .await
            .unwrap();
        assert!(publish_job(&state, &run, &result, Some(staged))
            .await
            .unwrap());
        assert_eq!(
            fs::read(library.join("iPod Music/song.mp3")).await.unwrap(),
            b"sound"
        );

        let unpaired = router
            .clone()
            .oneshot(request(Method::GET, "/v1/folders", None, None, ""))
            .await
            .unwrap();
        assert_eq!(unpaired.status(), StatusCode::UNAUTHORIZED);
        let listed = router
            .clone()
            .oneshot(request(
                Method::GET,
                "/v1/folders",
                None,
                Some(&state.token),
                "",
            ))
            .await
            .unwrap();
        let listed: Value =
            serde_json::from_slice(&to_bytes(listed.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(
            listed["folders"],
            json!([{"name": "iPod Music", "files": 1, "bytes": 5}])
        );
        // Only folders inside the Pawket folder can be reached.
        for name in ["../..", "/etc", "gone"] {
            let refused = router
                .clone()
                .oneshot(request(
                    Method::POST,
                    "/v1/folders/open",
                    None,
                    Some(&state.token),
                    &json!({ "name": name }).to_string(),
                ))
                .await
                .unwrap();
            assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{name}");
            assert_eq!(error_code(refused).await, "folder_error");
        }
    }

    #[tokio::test]
    async fn restarted_api_exposes_interrupted_jobs_without_old_tickets() {
        let (directory, state, router) = fixture().await;
        let run = queued_fixture(&state, "restored");
        state.jobs.start(&run).unwrap();
        drop((run, router, state));
        let state = AppState::new(Engine::new().unwrap(), PORT, directory.path())
            .await
            .unwrap();
        let router = build_router(state.clone(), None);
        let response = router
            .oneshot(request(
                Method::GET,
                "/v1/jobs",
                None,
                Some(&state.token),
                "",
            ))
            .await
            .unwrap();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(body["jobs"][0]["status"], "interrupted");
        assert_eq!(body["jobs"][0]["retryable"], true);
        assert!(body["jobs"][0].get("url").is_none());
    }

    #[tokio::test]
    async fn expiring_an_old_attempt_cannot_remove_a_retry_directory() {
        let (_directory, state, _router) = fixture().await;
        let first = queued_fixture(&state, "same");
        let old_directory = state.session.path().join("same/1");
        fs::create_dir_all(&old_directory).await.unwrap();
        let old_file = old_directory.join("old.mp4");
        fs::write(&old_file, b"old").await.unwrap();
        state.files.lock().await.insert(
            "same".into(),
            SavedFile {
                path: old_file,
                filename: "old.mp4".into(),
                bytes: 3,
                ticket: "old-ticket".into(),
                created: Instant::now() - FILE_TTL,
            },
        );
        state
            .jobs
            .publish(
                &first,
                "old.mp4",
                None,
                Some("old-ticket".into()),
                3,
                || Ok(()),
            )
            .unwrap();
        drop(first);
        state.jobs.expire_prepared(&["same".into()]).unwrap();
        let (retry, _) = state.jobs.retry("same").unwrap();
        let new_directory = state.session.path().join("same/2");
        fs::create_dir_all(&new_directory).await.unwrap();
        fs::write(new_directory.join("new.part"), b"keep")
            .await
            .unwrap();
        prune_files(&state).await;
        assert!(!old_directory.exists());
        assert_eq!(
            fs::read(new_directory.join("new.part")).await.unwrap(),
            b"keep"
        );
        assert_eq!(state.jobs.list()[0].status, crate::jobs::JobStatus::Queued);
        drop(retry);
    }

    #[tokio::test]
    async fn saves_in_progress_do_not_stop_a_new_link_from_being_looked_up() {
        let (_directory, state, router) = fixture().await;
        // Refused for what it is, not because Pawket is busy; nothing goes
        // over the network.
        let look = || {
            router.clone().oneshot(request(
                Method::POST,
                "/v1/inspect",
                None,
                Some(&state.token),
                r#"{"url":"http://127.0.0.1/file.mp4"}"#,
            ))
        };
        let saving = state.slots.clone().acquire_many_owned(3).await.unwrap();
        let response = look().await.unwrap();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        drop(saving);
        let _looking = state.lookups.clone().acquire_many_owned(3).await.unwrap();
        let response = look().await.unwrap();
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(error_code(response).await, "busy");
    }

    #[tokio::test]
    async fn inspection_slots_bound_one_shot_work_but_existing_plans_still_queue() {
        let (_directory, state, router) = fixture().await;
        let permits = state.slots.clone().acquire_many_owned(3).await.unwrap();
        let response = router
            .clone()
            .oneshot(request(
                Method::POST,
                "/v1/jobs",
                None,
                Some(&state.token),
                r#"{"url":"https://8.8.8.8/file.mp4"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(state.jobs.list().is_empty());
        let source = "https://example.com/watch?source=saved#fragment-not-saved";
        let info =
            remember_inspection(&state, source, media(source, "https://8.8.8.8/file.mp4")).await;
        let payload = json!({"url":source,"format_id":info.formats[0].id}).to_string();
        let response = router
            .clone()
            .oneshot(request(
                Method::POST,
                "/v1/jobs",
                None,
                Some(&state.token),
                &payload,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let job = &state.jobs.list()[0];
        assert_eq!(job.source_url, "https://example.com/watch?source=saved");
        let cancelled = router
            .oneshot(request(
                Method::POST,
                &format!("/v1/jobs/{}/cancel", job.id),
                None,
                Some(&state.token),
                "",
            ))
            .await
            .unwrap();
        assert_eq!(cancelled.status(), StatusCode::OK);
        drop(permits);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancelling_a_running_backend_kills_its_process_group_without_network() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let script = directory.path().join("fake-yt-dlp");
        let started = directory.path().join("started");
        let late = directory.path().join("late");
        std::fs::write(&script, format!("#!/bin/sh\ncase \"$*\" in *--version*) printf '2026.12.01\\n'; exit 0;; esac\nprintf running > '{}'\n(sleep 30; printf late > '{}') &\nwait\n", started.display(), late.display())).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let engine = Engine::new()
            .unwrap()
            .with_ytdlp(script.clone())
            .await
            .unwrap();
        let state = AppState::new(engine, PORT, directory.path()).await.unwrap();
        let router = build_router(state.clone(), None);
        let info = MediaInfo {
            source_url: "https://8.8.8.8/watch".into(),
            title: "Fixture".into(),
            provider: "ytdlp".into(),
            // A public literal avoids even a DNS lookup; the fake backend
            // never opens an HTTP connection.
            formats: vec![MediaFormat {
                id: "ytdlp-best".into(),
                url: "https://8.8.8.8/watch".into(),
                extension: "mp4".into(),
                ..MediaFormat::default()
            }],
            ..MediaInfo::default()
        };
        let spec = JobSpec {
            source_url: info.source_url.clone(),
            selection: Selection::capture(None, &info, &info.formats[0]),
            save_to_folder: false,
            folder: None,
        };
        let run = state
            .jobs
            .enqueue("process", "Fixture", None, "web", spec.clone())
            .unwrap();
        spawn_job(
            state.clone(),
            run,
            spec,
            Some((info.clone(), info.formats[0].clone())),
        );
        tokio::time::timeout(Duration::from_secs(3), async {
            while !started.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let response = tokio::time::timeout(
            Duration::from_secs(3),
            router.oneshot(request(
                Method::POST,
                "/v1/jobs/process/cancel",
                None,
                Some(&state.token),
                "",
            )),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            state.jobs.list()[0].status,
            crate::jobs::JobStatus::Cancelled
        );
        assert!(state.files.lock().await.is_empty());
        tokio::time::sleep(Duration::from_millis(100)).await;
        let survivors = std::process::Command::new("/usr/bin/pgrep")
            .args(["-f", script.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(
            survivors.stdout.is_empty(),
            "backend process survived cancellation"
        );
        assert!(!late.exists());
    }
}
