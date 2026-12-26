use super::*;
use axum::body::to_bytes;
use tower::ServiceExt;

const HOME: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 5), 3988);
const HOST: &str = "192.168.1.5:3988";

/// A link that is on and reachable, without listening on a real network.
async fn fixture() -> (tempfile::TempDir, AppState, Router, String) {
    let directory = tempfile::tempdir().unwrap();
    let state = AppState::new(Engine::new().unwrap(), 3987, directory.path())
        .await
        .unwrap();
    state.phone.change(|setting| setting.on = true).unwrap();
    state.phone.place.send_replace(Some(HOME));
    let key = state.phone.setting().key.clone();
    let router = router(state.clone(), None);
    (directory, state, router, key)
}

struct Said {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Said {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
    fn code(&self) -> String {
        self.json()["error"]["code"].as_str().unwrap().to_owned()
    }
}

async fn ask(
    router: &Router,
    method: Method,
    path: &str,
    extra: &[(&str, &str)],
    body: &str,
) -> Said {
    let mut request = Request::builder().method(method).uri(path);
    if !extra.iter().any(|(name, _)| *name == "host") {
        request = request.header("host", HOST);
    }
    for (name, value) in extra {
        request = request.header(*name, *value);
    }
    if !body.is_empty() {
        request = request.header("content-type", "application/json");
    }
    let request = request.body(Body::from(body.to_owned())).unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    Said {
        status: response.status(),
        headers: response.headers().clone(),
        body: to_bytes(response.into_body(), 4 << 20)
            .await
            .unwrap()
            .to_vec(),
    }
}

fn queued(state: &AppState, id: &str, client: &str) -> JobRun {
    let format = MediaFormat {
        id: "source-1".into(),
        url: "https://example.com/a.mp4".into(),
        extension: "mp4".into(),
        ..MediaFormat::default()
    };
    let info = MediaInfo {
        source_url: "https://example.com/watch".into(),
        title: "Clip".into(),
        formats: vec![format.clone()],
        ..MediaInfo::default()
    };
    let spec = JobSpec {
        source_url: info.source_url.clone(),
        selection: Selection::capture(None, &info, &format),
        save_to_folder: false,
        folder: None,
    };
    state.jobs.enqueue(id, "Clip", None, client, spec).unwrap()
}

/// A finished job whose file waits to be fetched.
async fn finished(state: &AppState, id: &str, client: &str) {
    let run = queued(state, id, client);
    assert!(state.jobs.start(&run).unwrap());
    let directory = state.session.path().join(id);
    std::fs::create_dir(&directory).unwrap();
    let path = directory.join("clip.mp4");
    std::fs::write(&path, b"media").unwrap();
    let result = DownloadResult {
        path: path.to_string_lossy().into_owned(),
        filename: "clip.mp4".into(),
        bytes: 5,
        source_url: "https://example.com/watch".into(),
        note: None,
    };
    assert!(publish_job(state, &run, &result, None).await.unwrap());
}

#[tokio::test]
async fn it_is_off_until_turned_on_and_remembers() {
    let directory = tempfile::tempdir().unwrap();
    let link = PhoneLink::load(directory.path());
    let view = link.view();
    assert!(!view.on && view.link.is_none() && view.problem.is_none());
    assert!(!directory.path().join(SETTING).exists());
    assert!(!link.allows(""));

    link.change(|setting| setting.on = true).unwrap();
    assert_eq!(link.view().problem, Some(NO_NETWORK));
    link.place.send_replace(Some(HOME));
    let key = link.setting().key.clone();
    assert_eq!(link.view().link.unwrap(), format!("http://{HOST}/#k={key}"));
    assert!(link.allows(&key));

    // The same phone works after a restart.
    let again = PhoneLink::load(directory.path()).named(Some("Kitchen-Mac.local".into()));
    again.place.send_replace(Some(HOME));
    assert!(again.allows(&key) && again.setting().on);
    assert_eq!(
        again.view().lasting.unwrap(),
        format!("http://Kitchen-Mac.local:3988/#k={key}")
    );

    // Forgetting phones makes a new code; off means off.
    again.change(|setting| setting.key = new_key()).unwrap();
    assert!(!again.allows(&key));
    let new = again.setting().key.clone();
    again.change(|setting| setting.on = false).unwrap();
    assert!(!again.allows(&new) && again.view().link.is_none());

    std::fs::write(
        directory.path().join(SETTING),
        br#"{"on":true,"key":"short"}"#,
    )
    .unwrap();
    assert!(!PhoneLink::load(directory.path()).setting().on);
}

#[cfg(unix)]
#[test]
fn only_this_person_can_read_the_key() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let link = PhoneLink::load(directory.path());
    link.change(|setting| setting.on = true).unwrap();
    let mode = std::fs::metadata(directory.path().join(SETTING))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o077, 0);
}

#[tokio::test]
async fn the_page_has_no_code_in_it() {
    let (_directory, state, router, key) = fixture().await;
    let page = ask(&router, Method::GET, "/", &[], "").await;
    let text = String::from_utf8(page.body).unwrap();
    assert_eq!(page.status, StatusCode::OK);
    assert!(text.contains(r#"data-surface="phone""#) && !text.contains(r#"data-surface="web""#));
    assert!(!text.contains("rel=\"manifest\""));
    assert!(!text.contains(&state.token) && !text.contains(&key));
    assert!(!text.contains("__SESSION_TOKEN__"));
    assert_eq!(page.headers["x-frame-options"], "DENY");
}

#[tokio::test]
async fn only_this_computers_own_address_is_answered() {
    let (_directory, _state, router, key) = fixture().await;
    for host in [HOST, "Kitchen-Mac.local:3988", "kitchen-mac.LOCAL:3988"] {
        let said = ask(&router, Method::GET, "/health", &[("host", host)], "").await;
        assert_eq!(said.status, StatusCode::OK, "{host}");
    }
    for host in [
        "evil.example:3988",
        "192.168.1.5",
        "192.168.1.5:3987",
        "192.168.1.6:3988",
        "evil.example.local:3988",
        ".local:3988",
        "127.0.0.1:3988",
    ] {
        let said = ask(&router, Method::GET, "/", &[("host", host)], "").await;
        assert_eq!(said.status, StatusCode::FORBIDDEN, "{host}");
        assert_eq!(said.code(), "invalid_host");
    }
    let key = ("x-pawket-token", key.as_str());
    for (origin, status) in [
        ("http://192.168.1.5:3988", StatusCode::OK),
        ("https://evil.example", StatusCode::FORBIDDEN),
        ("http://127.0.0.1:3987", StatusCode::FORBIDDEN),
        ("null", StatusCode::FORBIDDEN),
    ] {
        let extra = [("origin", origin), key];
        let said = ask(&router, Method::GET, "/v1/jobs", &extra, "").await;
        assert_eq!(said.status, status, "{origin}");
        assert!(!said.headers.contains_key("access-control-allow-origin"));
    }
}

#[tokio::test]
async fn a_phone_needs_its_own_key() {
    let (_directory, state, router, key) = fixture().await;
    let computer = state.token.clone();
    for wrong in ["", "x", &computer, &key[1..]] {
        let said = ask(
            &router,
            Method::GET,
            "/v1/jobs",
            &[("x-pawket-token", wrong)],
            "",
        )
        .await;
        assert_eq!(said.status, StatusCode::UNAUTHORIZED);
        assert_eq!(said.code(), "pairing_required");
    }
    let mine = [("x-pawket-token", key.as_str())];
    assert_eq!(
        ask(&router, Method::GET, "/v1/jobs", &mine, "")
            .await
            .status,
        StatusCode::OK
    );
    state.phone.change(|setting| setting.on = false).unwrap();
    assert_eq!(
        ask(&router, Method::GET, "/v1/jobs", &mine, "")
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
}

/// And the phone's key is no use for the computer's own page.
#[tokio::test]
async fn a_phones_key_opens_nothing_else() {
    let (_directory, state, router, key) = fixture().await;
    let mine = [("x-pawket-token", key.as_str())];
    for path in [
        "/v1/history",
        "/v1/folders",
        "/v1/routes",
        "/v1/capabilities",
        "/v1/always",
    ] {
        let said = ask(&router, Method::GET, path, &mine, "").await;
        assert_eq!(said.status, StatusCode::NOT_FOUND, "{path}");
    }
    for path in [
        "/v1/folder/open",
        "/v1/folder/choose",
        "/v1/folders/open",
        "/v1/phone/off",
        "/v1/always/on",
        "/v1/always/off",
        "/v1/history/clear",
        "/v1/download",
    ] {
        let said = ask(&router, Method::POST, path, &mine, "{}").await;
        assert_eq!(said.status, StatusCode::NOT_FOUND, "{path}");
    }
    // It may read its own address, which it needs the key for, and no more.
    let said = ask(&router, Method::GET, "/v1/phone", &mine, "").await;
    assert!(said.json()["link"].as_str().unwrap().ends_with(&key));
    let said = ask(&router, Method::GET, "/v1/phone", &[], "").await;
    assert_eq!(said.status, StatusCode::UNAUTHORIZED);
    let said = ask(&router, Method::POST, "/v1/phone", &mine, "{}").await;
    assert_eq!(said.status, StatusCode::METHOD_NOT_ALLOWED);
    let local = build_router(state.clone(), None);
    let extra = [("host", "127.0.0.1:3987"), mine[0]];
    let said = ask(&local, Method::GET, "/v1/jobs", &extra, "").await;
    assert_eq!(said.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_phone_sees_and_fetches_only_what_it_saved() {
    let (_directory, state, router, key) = fixture().await;
    let mine = [("x-pawket-token", key.as_str())];
    finished(&state, "private", "web").await;
    finished(&state, "ours", PAGE).await;
    let jobs = ask(&router, Method::GET, "/v1/jobs", &mine, "")
        .await
        .json();
    assert_eq!(jobs["jobs"].as_array().unwrap().len(), 1);
    assert_eq!(jobs["jobs"][0]["id"], "ours");

    for action in ["cancel", "retry", "delivered", "play", "show"] {
        let path = format!("/v1/jobs/private/{action}");
        let said = ask(&router, Method::POST, &path, &mine, "{}").await;
        assert_eq!(
            (said.status, said.code()),
            (StatusCode::NOT_FOUND, "job_not_found".into())
        );
    }
    for action in ["play", "show"] {
        let path = format!("/v1/jobs/ours/{action}");
        let said = ask(&router, Method::POST, &path, &mine, "{}").await;
        assert_eq!(said.code(), "not_found");
    }

    // The ticket is enough, as a phone opens the file without the key.
    let url = jobs["jobs"][0]["url"].as_str().unwrap();
    let said = ask(&router, Method::GET, url, &[], "").await;
    assert_eq!(
        (said.status, said.body.as_slice()),
        (StatusCode::OK, &b"media"[..])
    );
    assert_eq!(said.headers["content-type"], "video/mp4");
    let wrong = ask(&router, Method::GET, "/v1/files/ours?ticket=wrong", &[], "").await;
    assert_eq!(wrong.code(), "invalid_ticket");
    let private = state
        .jobs
        .list()
        .into_iter()
        .find(|job| job.id == "private");
    let url = private.unwrap().url.unwrap();
    assert_eq!(
        ask(&router, Method::GET, &url, &[], "").await.code(),
        "file_expired"
    );
}

#[tokio::test]
async fn a_phones_save_never_lands_in_the_computers_folder() {
    let (_directory, state, router, key) = fixture().await;
    let info = MediaInfo {
        source_url: "https://127.0.0.1/clip.mp4".into(),
        title: "Clip".into(),
        formats: vec![MediaFormat {
            url: "https://127.0.0.1/clip.mp4".into(),
            extension: "mp4".into(),
            ..MediaFormat::default()
        }],
        ..MediaInfo::default()
    };
    let link = "https://example.com/watch";
    let plan = remember_inspection(&state, link, info).await;
    let body = json!({ "url": link, "format_id": plan.formats[0].id, "client": "web",
        "save_to_folder": true, "folder": "gym" });
    let mine = [("x-pawket-token", key.as_str())];
    let said = ask(&router, Method::POST, "/v1/jobs", &mine, &body.to_string()).await;
    assert_eq!(said.status, StatusCode::OK, "{:?}", said.json());
    let job = &said.json()["jobs"][0];
    assert_eq!(job["client"], PAGE);
    assert!(job.get("folder").is_none());
}

#[tokio::test]
async fn a_share_says_how_it_is_doing() {
    let (_directory, state, router, key) = fixture().await;
    let mine = [("x-pawket-token", key.as_str())];
    let run = queued(&state, "busy", SHARE);
    let since = std::time::Instant::now();
    let said = ask(&router, Method::GET, "/v1/share/busy", &mine, "").await;
    assert_eq!(said.json()["state"], "working");
    assert!(since.elapsed() >= HOLD, "it waits a while");
    // It says so the moment it is over.
    let since = std::time::Instant::now();
    let (said, _) = tokio::join!(
        ask(&router, Method::GET, "/v1/share/busy", &mine, ""),
        async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            state.jobs.fail(&run, "x", "It is private.").unwrap();
        }
    );
    assert!(since.elapsed() < HOLD, "without waiting any longer");
    let said = said.json();
    assert_eq!(
        (said["state"].as_str(), said["message"].as_str()),
        (Some("failed"), Some("It is private."))
    );

    finished(&state, "ready", SHARE).await;
    let said = ask(&router, Method::GET, "/v1/share/ready", &mine, "")
        .await
        .json();
    assert_eq!(
        (said["state"].as_str(), said["kind"].as_str()),
        (Some("done"), Some("video"))
    );
    let file = ask(&router, Method::GET, said["url"].as_str().unwrap(), &[], "").await;
    assert_eq!(file.body, b"media");

    // Not the computer's jobs, and not without the key.
    finished(&state, "private", "web").await;
    assert_eq!(
        ask(&router, Method::GET, "/v1/share/private", &mine, "")
            .await
            .code(),
        "job_not_found"
    );
    assert_eq!(
        ask(&router, Method::GET, "/v1/share/ready", &[], "")
            .await
            .code(),
        "pairing_required"
    );
    for (body, code) in [
        (r#"{"url":"nothing here"}"#, "invalid_url"),
        (r#"{"url":"https://127.0.0.1/a.mp4"}"#, "blocked_address"),
        (
            r#"{"url":"https://example.com/a.mp4","want":"cake"}"#,
            "invalid_request",
        ),
    ] {
        let said = ask(&router, Method::POST, "/v1/share", &mine, body).await;
        assert_eq!(said.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(said.code(), code, "{body}");
    }
}

#[test]
fn a_home_address_is_a_private_one() {
    assert_eq!(rank(Ipv4Addr::new(192, 168, 1, 5)), Some(0));
    assert_eq!(rank(Ipv4Addr::new(10, 0, 0, 2)), Some(1));
    assert_eq!(rank(Ipv4Addr::new(172, 17, 0, 1)), Some(2));
    for other in [
        [8, 8, 8, 8],
        [127, 0, 0, 1],
        [172, 32, 0, 1],
        [169, 254, 1, 1],
        [100, 64, 0, 1],
    ] {
        assert_eq!(rank(Ipv4Addr::from(other)), None);
    }
}

#[tokio::test]
async fn a_phone_finds_it_at_the_same_port_again() {
    let directory = tempfile::tempdir().unwrap();
    let link = PhoneLink::load(directory.path());
    link.change(|setting| setting.on = true).unwrap();
    link.remember_port(3993);
    link.change(|setting| setting.on = false).unwrap();
    let last = PhoneLink::load(directory.path()).setting().port;
    assert_eq!(last, 3993);

    let home = Ipv4Addr::LOCALHOST;
    let (first, place) = listen(home, last).await.unwrap();
    // Unless something else has it.
    let (_second, other) = listen(home, place.port()).await.unwrap();
    assert_ne!(place.port(), other.port());
    drop(first);
    // One that isn't a phone link's port is never opened.
    let (_third, usual) = listen(home, 80).await.unwrap();
    assert!(PORTS.contains(&usual.port()));
}

#[test]
fn a_chosen_address_is_never_a_public_one() {
    for good in ["192.168.1.5", " 10.0.0.2 ", "127.0.0.1"] {
        assert!(chosen_address(good).is_some(), "{good}");
    }
    for bad in ["0.0.0.0", "8.8.8.8", "::1", "localhost", ""] {
        assert!(chosen_address(bad).is_none(), "{bad}");
    }
}

#[test]
fn files_have_their_proper_type() {
    assert_eq!(kind_of("a.b.MP4"), ("video", "video/mp4"));
    assert_eq!(kind_of("song.mp3").0, "audio");
    assert_eq!(kind_of("mp4"), ("file", "application/octet-stream"));
}
