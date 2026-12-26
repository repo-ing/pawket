//! Windows: a line in this person's own list of programs that start with
//! Windows, and a request to stay awake.

use std::{
    io,
    path::{Path, PathBuf},
    ptr::null_mut,
    sync::mpsc::{channel, RecvTimeoutError, Sender},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
    System::{
        Power::{
            GetSystemPowerStatus, SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
            SYSTEM_POWER_STATUS,
        },
        Registry::{
            RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
            RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
        },
    },
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Task Manager's Startup page says no to a program in that list.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const NAME: &str = "Pawket";
/// Windows ignores a longer line.
const LONGEST: usize = 260;
const USUAL_PORT: u16 = 3987;

pub struct Starter {
    program: PathBuf,
    line: String,
    name: &'static str,
}

impl Starter {
    pub fn find(port: u16, output: &Path) -> Option<Self> {
        let program = std::env::current_exe()
            .ok()?
            .with_file_name("pawket-quiet.exe");
        let output = std::path::absolute(output).ok()?;
        program
            .is_file()
            .then(|| Self::at(&program, port, &output, NAME))
    }

    fn at(program: &Path, port: u16, output: &Path, name: &'static str) -> Self {
        let mut line = format!("{} --output {}", quoted(program), quoted(output));
        if port != USUAL_PORT {
            line += &format!(" --port {port}");
        }
        Self {
            program: program.to_owned(),
            line,
            name,
        }
    }

    pub fn is_on(&self) -> bool {
        let runs = read(RUN, self.name, RRF_RT_REG_SZ).is_some_and(|bytes| {
            let wide: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .take_while(|unit| *unit != 0)
                .collect();
            String::from_utf16_lossy(&wide)
                .to_lowercase()
                .starts_with(&quoted(&self.program).to_lowercase())
        });
        // An odd first number means someone turned it off in Task Manager.
        let refused = read(APPROVED, self.name, RRF_RT_REG_BINARY)
            .is_some_and(|bytes| bytes.first().is_some_and(|first| first % 2 == 1));
        runs && !refused
    }

    pub fn problem(&self) -> Option<&'static str> {
        (self.line.encode_utf16().count() > LONGEST).then_some(
            "Pawket’s folder is too deep for Windows to open it by itself. Install Pawket with Pawket-Setup.exe.",
        )
    }

    pub fn set(&self, on: bool) -> io::Result<()> {
        remove(APPROVED, self.name)?;
        if !on {
            return remove(RUN, self.name);
        }
        let line = wide(&self.line);
        // SAFETY: every pointer is to a buffer that outlives the call, and the
        // length is that of `line` in bytes, with the zero at its end.
        let code = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                wide(RUN).as_ptr(),
                wide(self.name).as_ptr(),
                REG_SZ,
                line.as_ptr().cast(),
                (line.len() * 2) as u32,
            )
        };
        result(code)
    }
}

/// In quotes, so that a space or a last backslash doesn't end or extend it.
fn quoted(path: &Path) -> String {
    let path = path.to_string_lossy();
    let ends = path.len() - path.trim_end_matches('\\').len();
    format!("\"{path}{}\"", "\\".repeat(ends))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn result(code: u32) -> io::Result<()> {
    match code {
        ERROR_SUCCESS => Ok(()),
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

fn read(key: &str, name: &str, kind: u32) -> Option<Vec<u8>> {
    let mut bytes = vec![0u8; 2048];
    let mut size = bytes.len() as u32;
    // SAFETY: `size` is the room in `bytes`, and both outlive the call.
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            kind,
            null_mut(),
            bytes.as_mut_ptr().cast(),
            &mut size,
        )
    };
    bytes.truncate(size as usize);
    (code == ERROR_SUCCESS).then_some(bytes)
}

fn remove(key: &str, name: &str) -> io::Result<()> {
    // SAFETY: both names end with a zero and outlive the call.
    let code =
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr()) };
    match code {
        ERROR_FILE_NOT_FOUND => Ok(()),
        code => result(code),
    }
}

/// Windows ties the request to the thread that makes it, so it has its own.
/// Dropping this ends both. The screen may still go dark.
pub struct Awake(#[allow(dead_code)] Sender<()>);

impl Awake {
    pub fn hold() -> Option<Self> {
        let (keep, over) = channel();
        std::thread::Builder::new()
            .name("stay-awake".into())
            .spawn(move || {
                while over.recv_timeout(Duration::from_secs(if ask(is_plugged_in()) {
                    30
                } else {
                    5
                })) == Err(RecvTimeoutError::Timeout)
                {}
                ask(false);
            })
            .ok()?;
        Some(Self(keep))
    }

    pub fn lasts(&mut self) -> bool {
        true
    }
}

fn ask(awake: bool) -> bool {
    let wanted = if awake { ES_SYSTEM_REQUIRED } else { 0 };
    // SAFETY: takes a number and touches no memory of ours.
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | wanted) != 0 }
}

/// Only a computer that says it runs on its battery isn't.
fn is_plugged_in() -> bool {
    // SAFETY: plain numbers, for which zero is a value.
    let mut power: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    // SAFETY: `power` outlives the call.
    let known = unsafe { GetSystemPowerStatus(&mut power) } != 0;
    !known || power.ACLineStatus != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name of its own, so a test never touches a real Pawket.
    const TEST: &str = "Pawket test";

    #[test]
    fn a_line_windows_can_read() {
        let line = |output: &str, port| {
            Starter::at(
                Path::new(r"C:\Program Files\Pawket\pawket-quiet.exe"),
                port,
                Path::new(output),
                TEST,
            )
            .line
        };
        assert_eq!(
            line(r"C:\Users\Ann Lee\AppData\Local\Pawket", USUAL_PORT),
            r#""C:\Program Files\Pawket\pawket-quiet.exe" --output "C:\Users\Ann Lee\AppData\Local\Pawket""#
        );
        assert_eq!(
            line(r"D:\", 4100),
            r#""C:\Program Files\Pawket\pawket-quiet.exe" --output "D:\\" --port 4100"#
        );
    }

    #[test]
    fn starts_with_windows_until_it_is_turned_off() {
        let starter = Starter::at(
            Path::new(r"C:\Pawket\pawket-quiet.exe"),
            USUAL_PORT,
            Path::new(r"C:\Saves"),
            TEST,
        );
        starter.set(false).unwrap();
        assert!(!starter.is_on());
        starter.set(true).unwrap();
        assert!(starter.is_on());
        let other = Starter::at(
            Path::new(r"C:\Other\pawket-quiet.exe"),
            USUAL_PORT,
            Path::new(r"C:\Saves"),
            TEST,
        );
        assert!(!other.is_on(), "another copy's line");

        // As Task Manager writes it.
        let refuse = [3u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        // SAFETY: as in `set`.
        let code = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                wide(APPROVED).as_ptr(),
                wide(TEST).as_ptr(),
                windows_sys::Win32::System::Registry::REG_BINARY,
                refuse.as_ptr().cast(),
                refuse.len() as u32,
            )
        };
        result(code).unwrap();
        assert!(!starter.is_on(), "turned off in Task Manager");
        starter.set(true).unwrap();
        assert!(starter.is_on());
        starter.set(false).unwrap();
        assert!(!starter.is_on());
    }

    #[test]
    fn a_folder_too_deep_is_said_before_anything_is_written() {
        let deep = format!(r"C:\{}", "a".repeat(250));
        let starter = Starter::at(
            Path::new(r"C:\Pawket\pawket-quiet.exe"),
            USUAL_PORT,
            Path::new(&deep),
            TEST,
        );
        assert!(starter.problem().is_some());
    }

    #[test]
    fn asks_to_stay_awake() {
        assert!(ask(true));
        assert!(ask(false));
        let mut awake = Awake::hold().unwrap();
        assert!(awake.lasts());
    }
}
