//! The Mac app: a login item of this person's own, and `caffeinate`.

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

/// Where the app says it is, when it is the app that started this.
const APP: &str = "PAWKET_APP";
const LABEL: &str = "app.repoing.pawket.start";

pub struct Starter {
    app: PathBuf,
    file: PathBuf,
}

impl Starter {
    pub fn find(_port: u16, _output: &Path) -> Option<Self> {
        let set = |name| std::env::var_os(name).filter(|value| !value.is_empty());
        Some(Self::at(set(APP)?.as_ref(), set("HOME")?.as_ref()))
    }

    fn at(app: &Path, home: &Path) -> Self {
        Self {
            app: app.to_owned(),
            file: home.join(format!("Library/LaunchAgents/{LABEL}.plist")),
        }
    }

    /// The app's program, as the file spells it.
    fn program(&self) -> String {
        self.app
            .join("Contents/MacOS/Pawket")
            .to_string_lossy()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    fn text(&self) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{LABEL}</string>
	<key>AssociatedBundleIdentifiers</key>
	<string>app.repoing.pawket.launcher</string>
	<key>ProgramArguments</key>
	<array>
		<string>{}</string>
		<string>--at-login</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>LimitLoadToSessionType</key>
	<string>Aqua</string>
	<key>ProcessType</key>
	<string>Interactive</string>
</dict>
</plist>
"#,
            self.program()
        )
    }

    pub fn is_on(&self) -> bool {
        std::fs::read_to_string(&self.file)
            .is_ok_and(|text| text.contains(&format!("<string>{}</string>", self.program())))
    }

    /// macOS runs an app that was only just downloaded from a place that is
    /// gone after a restart, and a disk image is no place to stay either.
    pub fn problem(&self) -> Option<&'static str> {
        let passes = self.app.starts_with("/Volumes")
            || self
                .app
                .components()
                .any(|part| part.as_os_str() == "AppTranslocation");
        passes.then_some(
            "Move Pawket to your Applications folder first. Then open it again and turn this on.",
        )
    }

    pub fn set(&self, on: bool) -> io::Result<()> {
        if !on {
            return match std::fs::remove_file(&self.file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        let folder = self.file.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(folder)?;
        let mut file = tempfile::NamedTempFile::new_in(folder)?;
        file.write_all(self.text().as_bytes())?;
        file.persist(&self.file)?;
        Ok(())
    }
}

/// `caffeinate -s` keeps a Mac awake only while it is plugged in, and with
/// `-w` never outlives Pawket. The screen may still go dark.
pub struct Awake(Child);

impl Awake {
    pub fn hold() -> Option<Self> {
        Command::new("/usr/bin/caffeinate")
            .args(["-s", "-w", &std::process::id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
            .map(Self)
    }

    pub fn lasts(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_macos_reads_and_takes_it_back() {
        let home = tempfile::tempdir().unwrap();
        let app = Path::new("/Applications/Mum & Dad/Pawket.app");
        let starter = Starter::at(app, home.path());
        assert!(!starter.is_on());
        starter.set(false).unwrap();
        starter.set(true).unwrap();
        assert!(starter.is_on());
        assert!(!Starter::at(Path::new("/Applications/Pawket.app"), home.path()).is_on());

        let read = Command::new("/usr/bin/plutil")
            .args(["-convert", "json", "-o", "-"])
            .arg(&starter.file)
            .output()
            .unwrap();
        let said: serde_json::Value = serde_json::from_slice(&read.stdout).unwrap();
        assert_eq!(
            said["ProgramArguments"],
            serde_json::json!([
                "/Applications/Mum & Dad/Pawket.app/Contents/MacOS/Pawket",
                "--at-login"
            ])
        );
        assert_eq!(said["RunAtLoad"], true);

        starter.set(false).unwrap();
        assert!(!starter.is_on() && !starter.file.exists());
    }

    #[test]
    fn an_app_that_will_be_gone_after_a_restart_has_to_move_first() {
        let problem = |app| Starter::at(Path::new(app), Path::new("/Users/me")).problem();
        assert!(problem("/Applications/Pawket.app").is_none());
        assert!(problem("/Users/me/Downloads/Pawket.app").is_none());
        assert!(problem("/Volumes/Pawket/Pawket.app").is_some());
        assert!(problem("/private/var/folders/x/T/AppTranslocation/1-2/d/Pawket.app").is_some());
    }

    #[test]
    fn holds_the_mac_awake_until_it_is_dropped() {
        let mut awake = Awake::hold().unwrap();
        assert!(awake.lasts());
        let id = awake.0.id().to_string();
        drop(awake);
        let left = Command::new("/bin/ps").args(["-p", &id]).output().unwrap();
        assert!(!left.status.success(), "caffeinate is still there");
    }
}
