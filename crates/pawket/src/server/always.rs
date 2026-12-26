//! "Always ready": Pawket opens by itself when this computer starts, and the
//! computer stays awake while it is plugged in, so a phone always finds it.
//!
//! Off until someone turns it on, and offered only where Pawket can open
//! without getting in the way: the Mac app, and Windows with the starter that
//! has no window. What the system was told is the setting, so nothing else
//! can say something different.

use super::*;

#[cfg(target_os = "macos")]
#[path = "always/mac.rs"]
mod system;
#[cfg(windows)]
#[path = "always/windows.rs"]
mod system;
#[cfg(not(any(target_os = "macos", windows)))]
#[path = "always/none.rs"]
mod system;

use system::{Awake, Starter};

/// How often to see whether the computer should stay awake.
const LOOK: Duration = Duration::from_secs(5);

pub(super) struct Always {
    /// `None` where Pawket can't open by itself.
    starter: Option<Starter>,
}

/// What the computer's own page shows.
#[derive(Serialize)]
struct View {
    can: bool,
    on: bool,
}

impl Always {
    pub fn new(port: u16, output: &FilePath) -> Self {
        Self {
            starter: Starter::find(port, output),
        }
    }

    pub fn is_on(&self) -> bool {
        self.starter.as_ref().is_some_and(Starter::is_on)
    }

    pub fn turn_off(&self) -> std::io::Result<()> {
        match &self.starter {
            Some(starter) if starter.is_on() => starter.set(false),
            _ => Ok(()),
        }
    }

    fn view(&self) -> View {
        View {
            can: self.starter.is_some(),
            on: self.is_on(),
        }
    }
}

pub(super) async fn status(State(state): State<AppState>) -> Response {
    Json(state.always.view()).into_response()
}

pub(super) async fn set(State(state): State<AppState>, Path(action): Path<String>) -> Response {
    let (Some(starter), Some(on)) = (
        &state.always.starter,
        match action.as_str() {
            "on" => Some(true),
            "off" => Some(false),
            _ => None,
        },
    ) else {
        return api_error(
            StatusCode::NOT_FOUND,
            "not_found",
            "This Pawket endpoint does not exist.",
        );
    };
    if on {
        if let Some(problem) = starter.problem() {
            return api_error(StatusCode::CONFLICT, "cannot_start", problem);
        }
    }
    if let Err(error) = starter.set(on) {
        return api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_error",
            format!("Could not change how Pawket opens: {error}"),
        );
    }
    Json(state.always.view()).into_response()
}

/// Keep the computer awake while phones should find it. Ends with the server
/// that started it.
pub(super) async fn keep(state: AppState) {
    let mut awake: Option<Awake> = None;
    loop {
        if !(state.phone.is_on() && state.always.is_on()) {
            awake = None;
        } else if !awake.as_mut().is_some_and(Awake::lasts) {
            awake = Awake::hold();
        }
        tokio::time::sleep(LOOK).await;
    }
}
