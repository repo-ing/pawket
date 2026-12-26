//! The phone link: a phone on the same Wi-Fi saves through this computer.
//!
//! Off until someone turns it on. It has its own address, listening only on
//! this computer's home-network address, and its own key, which is in the
//! code the phone scans. With that key a phone can look links up, save, and
//! fetch what it saved itself. It can't see or open anything else here.

use super::*;
use pawket_core::MediaKind;
use std::{
    future::IntoFuture,
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    ops::RangeInclusive,
    sync::Mutex as StdMutex,
};
use tokio::sync::watch;

const SETTING: &str = "phone.json";
/// The address to use on a computer with several networks.
const ADDRESS: &str = "PAWKET_PHONE_ADDRESS";
/// One next to the computer's own address, and a few more if it is taken.
const PORTS: RangeInclusive<u16> = 3988..=3997;
/// Jobs the phone's page started, and those from its share sheet.
const PAGE: &str = "phone";
const SHARE: &str = "phone-share";
/// How often to see whether the computer moved to another network.
const LOOK: Duration = Duration::from_secs(5);
/// How long turning it on waits for the address.
const PATIENCE: Duration = Duration::from_secs(3);
/// How long a share's answer waits for the file, so a shortcut hears the
/// moment it is ready, and how often it looks meanwhile.
const HOLD: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });
const HOLD_LOOK: Duration = Duration::from_millis(50);

#[derive(Clone, Default, Serialize, Deserialize)]
struct Setting {
    on: bool,
    key: String,
    /// The last one it had, so phones find it again. Zero: none yet.
    #[serde(default)]
    port: u16,
}

pub(super) struct PhoneLink {
    file: PathBuf,
    setting: StdMutex<Setting>,
    /// Changes whenever the link is turned on or off.
    wanted: watch::Sender<bool>,
    /// Where phones reach it, while it is really listening.
    place: watch::Sender<Option<SocketAddrV4>>,
    name: Option<String>,
}

/// What the computer's own page shows.
#[derive(Serialize)]
struct View {
    on: bool,
    /// The address with the key, for the code to scan.
    #[serde(skip_serializing_if = "Option::is_none")]
    link: Option<String>,
    /// The same with this computer's name, which stays when its number
    /// changes. For the iPhone shortcut.
    #[serde(skip_serializing_if = "Option::is_none")]
    lasting: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<&'static str>,
}

const NO_NETWORK: &str = "Connect this computer to your Wi-Fi, then try again.";

impl PhoneLink {
    /// A missing or damaged setting means off.
    pub fn load(output: &FilePath) -> Self {
        let file = output.join(SETTING);
        let setting: Setting = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .filter(|setting: &Setting| is_key(&setting.key))
            .unwrap_or_default();
        Self {
            file,
            wanted: watch::channel(setting.on).0,
            setting: StdMutex::new(setting),
            place: watch::channel(None).0,
            name: None,
        }
    }

    fn setting(&self) -> std::sync::MutexGuard<'_, Setting> {
        self.setting.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change(&self, change: impl FnOnce(&mut Setting)) -> std::io::Result<()> {
        let mut setting = self.setting();
        let mut next = setting.clone();
        change(&mut next);
        if next.key.is_empty() {
            next.key = new_key();
        }
        write_private(&self.file, &serde_json::to_vec(&next)?)?;
        let on = next.on;
        *setting = next;
        drop(setting);
        self.wanted.send_replace(on);
        Ok(())
    }

    fn remember_port(&self, port: u16) {
        let mut setting = self.setting();
        if setting.port == port {
            return;
        }
        setting.port = port;
        // Without it a phone may have to scan again after a restart.
        if let Err(error) = serde_json::to_vec(&*setting)
            .map_err(std::io::Error::from)
            .and_then(|bytes| write_private(&self.file, &bytes))
        {
            eprintln!("Pawket could not save the phone setting: {error}");
        }
    }

    fn view(&self) -> View {
        let setting = self.setting();
        let place = *self.place.borrow();
        let address = |host: String, port: u16| format!("http://{host}:{port}/#k={}", setting.key);
        View {
            on: setting.on,
            link: place
                .filter(|_| setting.on)
                .map(|place| address(place.ip().to_string(), place.port())),
            lasting: place
                .filter(|_| setting.on)
                .and_then(|place| Some(address(self.name.clone()?, place.port()))),
            problem: (setting.on && place.is_none()).then_some(NO_NETWORK),
        }
    }

    pub fn is_on(&self) -> bool {
        self.setting().on
    }

    fn allows(&self, key: &str) -> bool {
        let setting = self.setting();
        setting.on && is_key(&setting.key) && same(key.as_bytes(), setting.key.as_bytes())
    }

    /// The phone's way of writing this computer's address: its number, or
    /// its name on the home network. A page on the internet that points its
    /// own name at this computer is neither.
    fn is_ours(&self, host: &str) -> bool {
        let Some(place) = *self.place.borrow() else {
            return false;
        };
        let Some(name) = host.strip_suffix(&format!(":{}", place.port())) else {
            return false;
        };
        name == place.ip().to_string()
            || name
                .to_ascii_lowercase()
                .strip_suffix(".local")
                .is_some_and(|label| {
                    !label.is_empty()
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
    }
}

fn new_key() -> String {
    Uuid::new_v4().simple().to_string()
}

fn is_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Compares without telling by its duration how much was right.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |all, (a, b)| all | (a ^ b)) == 0
}

/// Readable by this person only, and never half written.
fn write_private(path: &FilePath, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let folder = path.parent().unwrap_or(FilePath::new("."));
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    file.write_all(bytes)?;
    file.persist(path)?;
    Ok(())
}

/// How likely an address is to be the home network; `None` when it isn't a
/// private one. Virtual machines and containers like the last two ranges.
fn rank(ip: Ipv4Addr) -> Option<u8> {
    match ip.octets() {
        [192, 168, ..] => Some(0),
        [10, ..] => Some(1),
        [172, 16..=31, ..] => Some(2),
        _ => None,
    }
}

/// An address someone chose. Never one that the internet can reach; this
/// computer's own is for trying the link without a network.
fn chosen_address(text: &str) -> Option<Ipv4Addr> {
    let ip: Ipv4Addr = text.trim().parse().ok()?;
    (rank(ip).is_some() || ip.is_loopback()).then_some(ip)
}

/// This computer's address on the home network. Connecting a UDP socket
/// sends nothing; it only makes the system pick the address it would use.
fn home_address() -> Option<Ipv4Addr> {
    if let Some(text) = std::env::var(ADDRESS).ok().filter(|text| !text.is_empty()) {
        return chosen_address(&text);
    }
    ["224.0.0.251:5353", "192.0.2.1:9"]
        .into_iter()
        .filter_map(|target| {
            let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
            socket.connect(target).ok()?;
            match socket.local_addr().ok()?.ip() {
                IpAddr::V4(ip) => Some(ip),
                IpAddr::V6(_) => None,
            }
        })
        .filter(|ip| rank(*ip).is_some())
        .min_by_key(|ip| rank(*ip))
}

/// The name phones on the same network can use, like `Kitchen-Mac.local`.
pub(super) async fn network_name() -> Option<String> {
    let (program, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("/usr/sbin/scutil", &["--get", "LocalHostName"])
    } else {
        ("hostname", &[])
    };
    let mut command = tokio::process::Command::new(program);
    command.args(args).stdin(Stdio::null()).kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(2), command.output())
        .await
        .ok()?
        .ok()?;
    let said = String::from_utf8(output.stdout).ok()?;
    let label = said.trim().split('.').next()?;
    let is_label = !label.is_empty()
        && label.len() <= 63
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    is_label.then(|| format!("{label}.local"))
}

impl PhoneLink {
    pub fn named(mut self, name: Option<String>) -> Self {
        self.name = name;
        self
    }
}

/// Listen while the link is on, at whatever address the computer has. Ends
/// with the server that started it.
pub(super) async fn keep(state: AppState, assets: Option<PathBuf>) {
    let mut wanted = state.phone.wanted.subscribe();
    loop {
        if !*wanted.borrow_and_update() {
            if wanted.changed().await.is_err() {
                return;
            }
            continue;
        }
        let last = state.phone.setting().port;
        let listener = match home_address() {
            Some(ip) => listen(ip, last).await,
            None => None,
        };
        if let Some((listener, place)) = listener {
            state.phone.remember_port(place.port());
            state.phone.place.send_replace(Some(place));
            let router = router(state.clone(), assets.as_deref());
            tokio::select! {
                _ = axum::serve(listener, router).into_future() => {}
                _ = until_over(&mut wanted, *place.ip()) => {}
            }
            state.phone.place.send_replace(None);
        } else {
            let _ = tokio::time::timeout(LOOK, wanted.changed()).await;
        }
    }
}

async fn listen(ip: Ipv4Addr, last: u16) -> Option<(tokio::net::TcpListener, SocketAddrV4)> {
    let last = PORTS.contains(&last).then_some(last);
    for port in last.into_iter().chain(PORTS) {
        let place = SocketAddrV4::new(ip, port);
        if let Ok(listener) = tokio::net::TcpListener::bind(place).await {
            return Some((listener, place));
        }
    }
    None
}

/// Wait until the link is turned off or the computer changes networks.
async fn until_over(wanted: &mut watch::Receiver<bool>, ip: Ipv4Addr) {
    loop {
        match tokio::time::timeout(LOOK, wanted.changed()).await {
            Ok(Err(_)) => return,
            Ok(Ok(())) if !*wanted.borrow() => return,
            Ok(Ok(())) => {}
            Err(_) if home_address() != Some(ip) => return,
            Err(_) => {}
        }
    }
}

// ---- for the computer's own page

pub(super) async fn status(State(state): State<AppState>) -> Response {
    Json(state.phone.view()).into_response()
}

pub(super) async fn set(State(state): State<AppState>, Path(action): Path<String>) -> Response {
    let changed = match action.as_str() {
        "on" => state.phone.change(|setting| setting.on = true),
        // Nor does Pawket have to open by itself for phones any more.
        "off" => state
            .phone
            .change(|setting| setting.on = false)
            .and_then(|()| state.always.turn_off()),
        // Phones that scanned the old code can't use it any more.
        "forget" => state.phone.change(|setting| setting.key = new_key()),
        _ => {
            return api_error(
                StatusCode::NOT_FOUND,
                "not_found",
                "This Pawket endpoint does not exist.",
            )
        }
    };
    if let Err(error) = changed {
        return api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_error",
            format!("Could not save the phone setting: {error}"),
        );
    }
    let on = state.phone.is_on();
    let mut place = state.phone.place.subscribe();
    let _ = tokio::time::timeout(PATIENCE, place.wait_for(|place| place.is_some() == on)).await;
    Json(state.phone.view()).into_response()
}

// ---- for the phone

fn router(state: AppState, assets: Option<&FilePath>) -> Router {
    page_files(assets)
        .route("/", get(index))
        .route("/health", get(|| async { Json(json!({ "status": "ok" })) }))
        // Its own address, for the iPhone shortcut.
        .route("/v1/phone", get(address))
        .route("/v1/inspect", post(inspect))
        .route("/v1/jobs", get(list).post(start))
        .route("/v1/jobs/{id}/{action}", post(act))
        .route("/v1/share", post(share))
        .route("/v1/share/{id}", get(shared))
        .route("/v1/files/{id}", get(fetch))
        .fallback(|| async {
            api_error(
                StatusCode::NOT_FOUND,
                "not_found",
                "Phones can’t do that. Use Pawket on your computer.",
            )
        })
        .method_not_allowed_fallback(|| async {
            api_error(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "Use the documented HTTP method for this endpoint.",
            )
        })
        .layer(DefaultBodyLimit::max(8192))
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state)
}

async fn guard(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let refuse =
        |status, code, message: &str| response_headers(api_error(status, code, message), None);
    let headers = request.headers();
    let one = |name: header::HeaderName| {
        let mut values = headers.get_all(name).iter();
        let first = values.next().and_then(|value| value.to_str().ok());
        first.filter(|_| values.next().is_none())
    };
    let Some(host) = one(header::HOST).filter(|host| state.phone.is_ours(host)) else {
        return refuse(
            StatusCode::FORBIDDEN,
            "invalid_host",
            "Scan the code on your computer’s Pawket page again.",
        );
    };
    // The phone's own page, or no page at all, as with a shortcut.
    if headers.contains_key(header::ORIGIN)
        && one(header::ORIGIN) != Some(format!("http://{host}").as_str())
    {
        return refuse(
            StatusCode::FORBIDDEN,
            "origin_denied",
            "This origin is not allowed.",
        );
    }
    if shared_from_another_site(&request) {
        return response_headers(
            (StatusCode::SEE_OTHER, [(header::LOCATION, "/")]).into_response(),
            None,
        );
    }
    // A finished file has a ticket of its own, so the phone can open it.
    let path = request.uri().path();
    let needs_key = path.starts_with("/v1/") && !path.starts_with("/v1/files/");
    let key = headers.get("x-pawket-token").and_then(|v| v.to_str().ok());
    if needs_key && !key.is_some_and(|key| state.phone.allows(key)) {
        return refuse(
            StatusCode::UNAUTHORIZED,
            "pairing_required",
            "Scan the code on your computer’s Pawket page again.",
        );
    }
    response_headers(next.run(request).await, None)
}

/// The same page, without any code in it: the phone brings its own.
async fn index() -> Html<String> {
    let page = INDEX
        .replace("__SESSION_TOKEN__", "")
        .replace(r#" data-surface="web""#, r#" data-surface="phone""#)
        // With it, a Home Screen icon would open the page without its key.
        .replace(r#"<link rel="manifest" href="/manifest.webmanifest">"#, "");
    Html(page)
}

async fn address(State(state): State<AppState>) -> Response {
    Json(state.phone.view()).into_response()
}

fn jobs_of(state: &AppState, client: &str) -> Vec<crate::jobs::JobView> {
    let mut jobs = state.jobs.list();
    jobs.retain(|job| job.client == client);
    jobs
}

fn job_of(state: &AppState, client: &str, id: &str) -> Option<crate::jobs::JobView> {
    jobs_of(state, client).into_iter().find(|job| job.id == id)
}

async fn list(State(state): State<AppState>) -> Response {
    prune_files(&state).await;
    Json(json!({ "jobs": jobs_of(&state, PAGE) })).into_response()
}

async fn start(
    State(state): State<AppState>,
    payload: Result<Json<DownloadInput>, JsonRejection>,
) -> Response {
    let input = match payload {
        // What a phone saves goes to the phone.
        Ok(Json(input)) => DownloadInput {
            client: Some(PAGE.into()),
            save_to_folder: false,
            folder: None,
            ..input
        },
        Err(error) => return json_error(error),
    };
    match enqueue(&state, input).await {
        Ok(id) => Json(json!({ "id": id, "jobs": jobs_of(&state, PAGE) })).into_response(),
        Err(refusal) => refusal,
    }
}

async fn act(
    State(state): State<AppState>,
    Path((id, action)): Path<(String, String)>,
) -> Response {
    if job_of(&state, PAGE, &id).is_none() {
        return job_error(StoreError::Missing);
    }
    let done = match action.as_str() {
        "delivered" => return job_delivered(State(state), Path(id)).await,
        "cancel" => cancel_job(State(state.clone()), Path(id.clone())).await,
        "retry" => retry_job(State(state.clone()), Path(id.clone())).await,
        _ => {
            return api_error(
                StatusCode::NOT_FOUND,
                "not_found",
                "Phones can’t do that. Use Pawket on your computer.",
            )
        }
    };
    if done.status() != StatusCode::OK {
        return done;
    }
    Json(json!({ "id": id, "jobs": jobs_of(&state, PAGE) })).into_response()
}

#[derive(Deserialize)]
struct ShareInput {
    url: String,
    /// "video" (the usual) or "song".
    want: Option<String>,
}

/// One tap in a share sheet: look the link up and save the easy version.
async fn share(
    State(state): State<AppState>,
    payload: Result<Json<ShareInput>, JsonRejection>,
) -> Response {
    let input = match payload {
        Ok(Json(input)) => input,
        Err(error) => return json_error(error),
    };
    let wanted = match input.want.as_deref() {
        None | Some("video") => MediaKind::Video,
        Some("song") => MediaKind::Audio,
        Some(_) => {
            return api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_request",
                "Ask for a video or a song.",
            )
        }
    };
    if let Err(error) = state.jobs.check_admission() {
        return job_error(error);
    }
    // Apps share a sentence with the link somewhere in it.
    let link = input
        .url
        .split_whitespace()
        .find(|word| word.starts_with("https://") || word.starts_with("http://"))
        .unwrap_or(input.url.trim())
        .to_owned();
    let info = {
        let Ok(_permit) = state.lookups.clone().try_acquire_owned() else {
            return api_error(
                StatusCode::TOO_MANY_REQUESTS,
                "busy",
                "Pawket is looking up three links already. Try again in a moment.",
            );
        };
        state.engine.read_ahead(&link);
        match state.engine.inspect(&link).await {
            Ok(info) => info,
            Err(error) => return api_error(StatusCode::UNPROCESSABLE_ENTITY, error.code(), error),
        }
    };
    let Some(format) = pawket_core::easy_format(&info.formats, wanted)
        .and_then(|index| info.formats.get(index).cloned())
    else {
        return api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "format_unavailable",
            "No files found at that link.",
        );
    };
    let source = match pawket_core::validate_public_url(&link) {
        Ok(url) => url.to_string(),
        Err(error) => return api_error(StatusCode::UNPROCESSABLE_ENTITY, error.code(), error),
    };
    let spec = JobSpec {
        source_url: source,
        selection: Selection::capture(None, &info, &format),
        save_to_folder: false,
        folder: None,
    };
    let title = info.title.clone();
    match queue(&state, SHARE, spec, info, format) {
        Ok(id) => Json(json!({ "id": id, "title": title })).into_response(),
        Err(refusal) => refusal,
    }
}

/// How a share is doing, in as few words as a shortcut can read. The answer
/// comes when it is over, or after a while.
async fn shared(State(state): State<AppState>, method: Method, Path(id): Path<String>) -> Response {
    prune_files(&state).await;
    let since = Instant::now();
    let job = loop {
        let Some(job) = job_of(&state, SHARE, &id) else {
            return job_error(StoreError::Missing);
        };
        let is_over = !matches!(job.status, JobStatus::Queued | JobStatus::Running);
        if is_over || method != Method::GET || since.elapsed() >= HOLD {
            break job;
        }
        tokio::time::sleep(HOLD_LOOK).await;
    };
    let state = match (job.status, &job.url) {
        (JobStatus::Queued | JobStatus::Running, _) => "working",
        (JobStatus::Done, Some(_)) => "done",
        _ => "failed",
    };
    let message = (state == "failed").then(|| {
        job.error
            .map(|error| error.message)
            .unwrap_or_else(|| "That file isn’t here any more. Share the link again.".into())
    });
    let kind = job.filename.as_deref().map(kind_of);
    Json(json!({
        "state": state,
        "title": job.title,
        "bytes_done": job.bytes_done,
        "bytes_total": job.bytes_total,
        "url": job.url,
        "filename": job.filename,
        "kind": kind.map(|(kind, _)| kind),
        "message": message,
    }))
    .into_response()
}

/// What a phone should do with a file, and its proper type, by its name.
fn kind_of(filename: &str) -> (&'static str, &'static str) {
    let extension = filename.rsplit_once('.').map_or("", |(_, end)| end);
    match extension.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => ("video", "video/mp4"),
        "mov" => ("video", "video/quicktime"),
        "webm" => ("video", "video/webm"),
        "mkv" => ("video", "video/x-matroska"),
        "mp3" => ("audio", "audio/mpeg"),
        "m4a" => ("audio", "audio/mp4"),
        "ogg" | "opus" => ("audio", "audio/ogg"),
        "wav" => ("audio", "audio/wav"),
        "flac" => ("audio", "audio/flac"),
        "jpg" | "jpeg" => ("image", "image/jpeg"),
        "png" => ("image", "image/png"),
        "gif" => ("image", "image/gif"),
        "webp" => ("image", "image/webp"),
        "heic" => ("image", "image/heic"),
        _ => ("file", "application/octet-stream"),
    }
}

/// A finished file, if a phone asked for it. Its proper type is what makes a
/// phone offer Photos or Music for it.
async fn fetch(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: Result<Query<FileQuery>, QueryRejection>,
) -> Response {
    let is_on = state.phone.is_on();
    let job = job_of(&state, PAGE, &id).or_else(|| job_of(&state, SHARE, &id));
    let Some(job) = job.filter(|_| is_on) else {
        return api_error(
            StatusCode::NOT_FOUND,
            "file_expired",
            "That file has expired. Save it again.",
        );
    };
    let mut response = file(State(state), Path(id), query).await;
    if response.status() == StatusCode::OK {
        let (_, mime) = kind_of(job.filename.as_deref().unwrap_or_default());
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    }
    response
}

#[cfg(test)]
mod tests;
