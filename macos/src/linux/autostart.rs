//! Open at login: an XDG autostart entry in the user's configuration, which
//! GNOME, KDE and other desktops read, and systemd turns into a service on
//! desktops such as Hyprland under uwsm.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::APP_ID;

pub struct Autostart {
    file: PathBuf,
    /// The app to start; None when its path is unknown.
    executable: Option<PathBuf>,
}

impl Autostart {
    /// `config` is the XDG configuration directory.
    pub fn new(config: &Path, executable: Option<PathBuf>) -> Self {
        Self {
            file: config.join("autostart").join(format!("{APP_ID}.desktop")),
            executable,
        }
    }

    pub fn enabled(&self) -> bool {
        std::fs::read_to_string(&self.file).is_ok_and(|entry| is_on(&entry))
    }

    pub fn set(&self, on: bool) -> Result<(), String> {
        if on {
            let executable = self
                .executable
                .as_deref()
                .ok_or("Kamui could not tell where it is installed, so it can't open at login.")?;
            let entry = entry(executable)?;
            write(&self.file, &entry)
        } else {
            match std::fs::remove_file(&self.file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        }
        .map_err(|error| format!("Kamui could not change {}: {error}", self.file.display()))
    }
}

/// Desktops turn an entry off with either key instead of deleting it.
fn is_on(entry: &str) -> bool {
    let mut on = false;
    for line in entry.lines().map(str::trim) {
        if line.starts_with('[') {
            if on {
                break;
            }
            on = line == "[Desktop Entry]";
        } else if let Some((key, value)) = line.split_once('=')
            && matches!(
                (key.trim(), value.trim()),
                ("Hidden", "true") | ("X-GNOME-Autostart-enabled", "false")
            )
        {
            return false;
        }
    }
    on
}

fn entry(executable: &Path) -> Result<String, String> {
    let path = executable
        .to_str()
        .filter(|path| !path.chars().any(char::is_control))
        .ok_or("Kamui's own path has characters an autostart entry can't hold.")?;
    // Exec spells it "%%", but GLib looks for the program before it reads that
    // and drops the whole entry.
    if path.contains('%') {
        return Err(format!(
            "Kamui can't open at login from {path}, because desktops can't start a path with \"%\" in it. Move Kamui and try again."
        ));
    }
    // Exec quotes its argument, then the file format escapes backslashes.
    let mut argument = String::new();
    for c in path.chars() {
        match c {
            '"' | '`' | '$' | '\\' => argument.extend(['\\', c]),
            c => argument.push(c),
        }
    }
    let escaped = |value: &str| value.replace('\\', r"\\");
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName=Kamui\nComment=Use a remote machine's localhost over SSH\nExec=\"{}\" --background\nTryExec={}\nIcon={APP_ID}\nTerminal=false\nStartupNotify=false\n",
        escaped(&argument),
        escaped(path),
    ))
}

/// Replaces the file whole, so a crash never leaves half an entry.
fn write(file: &Path, contents: &str) -> io::Result<()> {
    let directory = file.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(directory)?;
    let mut staged = tempfile::NamedTempFile::new_in(directory)?;
    staged.write_all(contents.as_bytes())?;
    staged.persist(file)?;
    Ok(())
}

/// The path to start the app with. A link on PATH, such as `/usr/bin` or a
/// package manager's profile, outlives the versioned file it points to.
pub fn stable_path(executable: &Path, path: Option<&std::ffi::OsStr>) -> PathBuf {
    let Some(name) = executable.file_name() else {
        return executable.to_owned();
    };
    let real = std::fs::canonicalize(executable).ok();
    std::env::split_paths(path.unwrap_or_default())
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(name))
        .find(|candidate| real.is_some() && std::fs::canonicalize(candidate).ok() == real)
        .unwrap_or_else(|| executable.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_it_on_and_off_writes_and_removes_the_entry() {
        let config = tempfile::tempdir().unwrap();
        let autostart = Autostart::new(config.path(), Some("/usr/bin/kamui-app".into()));
        assert!(!autostart.enabled());
        autostart.set(false).unwrap();
        autostart.set(true).unwrap();
        assert!(autostart.enabled());
        let file = config.path().join("autostart/dev.narasaka.kamui.desktop");
        let entry = std::fs::read_to_string(&file).unwrap();
        assert!(entry.contains("\nExec=\"/usr/bin/kamui-app\" --background\n"));
        assert!(entry.contains("\nTryExec=/usr/bin/kamui-app\n"));
        autostart.set(false).unwrap();
        assert!(!autostart.enabled() && !file.exists());
    }

    #[test]
    fn an_entry_a_desktop_turned_off_is_off() {
        assert!(is_on("[Desktop Entry]\nName=Kamui\n"));
        assert!(!is_on("[Desktop Entry]\nHidden=true\n"));
        assert!(!is_on(
            "[Desktop Entry]\nX-GNOME-Autostart-enabled = false\n"
        ));
        assert!(
            is_on("[Desktop Entry]\nName=Kamui\n[Desktop Action x]\nHidden=true\n"),
            "only the entry's own group counts"
        );
        assert!(!is_on(""));
    }

    #[test]
    fn a_path_is_quoted_for_exec() {
        let entry = entry(Path::new(r#"/opt/My $App/a"b\c"#)).unwrap();
        assert!(
            entry.contains(r#"Exec="/opt/My \\$App/a\\"b\\\\c" --background"#),
            "{entry}"
        );
        assert!(entry.contains("TryExec=/opt/My $App/a\"b\\\\c\n"));
        assert!(super::entry(Path::new("/opt/a\nExec=evil")).is_err());
    }

    #[test]
    fn a_path_desktops_cannot_start_is_refused_and_nothing_is_written() {
        let config = tempfile::tempdir().unwrap();
        let autostart = Autostart::new(config.path(), Some("/opt/100%/kamui-app".into()));
        let error = autostart.set(true).unwrap_err();
        assert!(error.contains("/opt/100%/kamui-app"), "{error}");
        assert!(!autostart.enabled());
        assert_eq!(std::fs::read_dir(config.path()).unwrap().count(), 0);
        autostart.set(false).unwrap();
    }

    #[test]
    fn starts_the_link_on_path_not_the_version_behind_it() {
        let root = tempfile::tempdir().unwrap();
        let (cellar, bin) = (root.path().join("1.2.3"), root.path().join("bin"));
        std::fs::create_dir(&cellar).unwrap();
        std::fs::create_dir(&bin).unwrap();
        let real = cellar.join("kamui-app");
        std::fs::write(&real, "").unwrap();
        std::os::unix::fs::symlink(&real, bin.join("kamui-app")).unwrap();
        assert_eq!(
            stable_path(&real, Some(bin.as_os_str())),
            bin.join("kamui-app")
        );
        assert_eq!(stable_path(&real, None), real);
        std::fs::remove_file(bin.join("kamui-app")).unwrap();
        std::fs::write(bin.join("kamui-app"), "another").unwrap();
        assert_eq!(stable_path(&real, Some(bin.as_os_str())), real);
    }
}
