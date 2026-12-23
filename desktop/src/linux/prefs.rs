//! The app's settings: one JSON file at
//! `$XDG_CONFIG_HOME/dev.narasaka.kamui/prefs.json`. The kamui CLI's own
//! configuration stays in `$XDG_CONFIG_HOME/kamui`.
//!
//! The settings name the user's hosts, so only the user can read the file
//! and its directory. Rune's own store has the same format, but makes both
//! readable by everyone. Where the directory can't be made private the
//! settings last until Kamui quits.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::private_directory;
use crate::core::destination;
use crate::ui::model::RECENT_LIMIT;

const FILE: &str = "prefs.json";
const EXECUTABLE: &str = "executable";
const ONBOARDED: &str = "onboarded";
const RECENTS: &str = "recents";

type Values = BTreeMap<String, Value>;

pub struct Prefs {
    values: RefCell<Values>,
    /// Where they are saved; None keeps them until Kamui quits.
    directory: RefCell<Option<PathBuf>>,
}

impl Prefs {
    /// The settings kept in `directory`, which is Kamui's own.
    pub fn open(directory: &Path) -> Self {
        let (values, directory) = match private_directory(directory) {
            Ok(()) => (load(&directory.join(FILE)), Some(directory.to_owned())),
            Err(error) => {
                not_saved(directory, &error);
                (Values::new(), None)
            }
        };
        Self {
            values: RefCell::new(values),
            directory: RefCell::new(directory),
        }
    }

    fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        serde_json::from_value(self.values.borrow().get(key)?.clone()).ok()
    }

    /// Changes a setting, or removes it, and saves at once. One that can't be
    /// saved still holds until Kamui quits.
    fn set(&self, key: &str, value: Option<Value>) {
        let mut values = self.values.borrow_mut();
        match value {
            Some(value) => values.insert(key.into(), value),
            None => values.remove(key),
        };
        let mut kept_in = self.directory.borrow_mut();
        let Some(directory) = kept_in.as_deref() else {
            return;
        };
        if let Err(error) = private_directory(directory) {
            not_saved(directory, &error);
            *kept_in = None;
        } else if let Err(error) = write(directory, &values) {
            eprintln!("kamui-app: can't save settings: {error}");
        }
    }

    pub fn executable(&self) -> Option<String> {
        self.get::<String>(EXECUTABLE)
            .filter(|path| !path.is_empty())
    }

    pub fn set_executable(&self, path: Option<&str>) {
        self.set(EXECUTABLE, path.map(Value::from));
    }

    pub fn onboarded(&self) -> bool {
        self.get(ONBOARDED).unwrap_or(false)
    }

    pub fn set_onboarded(&self, done: bool) {
        self.set(ONBOARDED, Some(done.into()));
    }

    /// Recent destinations, most recent first. Values that are not valid
    /// destinations are dropped, so an edited file can't pass an option to
    /// ssh.
    pub fn recents(&self) -> Vec<String> {
        let stored: Vec<String> = self.get(RECENTS).unwrap_or_default();
        let mut recents: Vec<String> = Vec::new();
        for value in stored {
            if let Ok(destination) = destination::validate(&value)
                && !recents.contains(&destination)
            {
                recents.push(destination);
            }
        }
        recents.truncate(RECENT_LIMIT);
        recents
    }

    pub fn set_recents(&self, recents: &[String]) {
        self.set(RECENTS, Some(recents.into()));
    }
}

fn not_saved(directory: &Path, error: &io::Error) {
    eprintln!(
        "kamui-app: settings will not be saved: {} can't be made private: {error}",
        directory.display()
    );
}

/// What `file` holds. One that isn't settings is moved to `prefs.json.bad`
/// rather than written over.
fn load(file: &Path) -> Values {
    let Ok(bytes) = std::fs::read(file) else {
        return Values::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        eprintln!("kamui-app: {} can't be read: {error}", file.display());
        let _ = std::fs::rename(file, file.with_added_extension("bad"));
        Values::new()
    })
}

/// Replaces the file whole. The new one is the user's alone from the moment
/// it exists, and a directory that has gone is not made again here, where it
/// would be open to everyone.
fn write(directory: &Path, values: &Values) -> io::Result<()> {
    let mut staged = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer_pretty(&mut staged, values)?;
    staged.flush()?;
    staged.as_file().sync_all()?;
    staged.persist(directory.join(FILE))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn settings_outlast_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let open = || Prefs::open(&dir.path().join("dev.narasaka.kamui"));

        let prefs = open();
        assert_eq!(prefs.executable(), None);
        assert!(!prefs.onboarded());
        assert!(prefs.recents().is_empty());
        prefs.set_executable(Some("/opt/kamui"));
        prefs.set_onboarded(true);
        prefs.set_recents(&["a@b".into(), "c".into()]);

        let prefs = open();
        assert_eq!(prefs.executable().as_deref(), Some("/opt/kamui"));
        assert!(prefs.onboarded());
        assert_eq!(prefs.recents(), ["a@b", "c"]);
        prefs.set_executable(None);
        assert_eq!(open().executable(), None);
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn only_the_user_can_read_the_settings() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("config/kamui");
        std::fs::create_dir_all(&directory).unwrap();
        let open = Permissions::from_mode(0o755);
        std::fs::set_permissions(root.path(), open.clone()).unwrap();
        std::fs::set_permissions(&directory, open).unwrap();

        let prefs = Prefs::open(&directory);
        assert_eq!(mode(&directory), 0o700, "one an older Kamui made");
        assert_eq!(mode(root.path()), 0o755, "only Kamui's own changes");
        std::fs::remove_dir(&directory).unwrap();
        prefs.set_recents(&["a@b".into()]);
        assert_eq!(mode(&directory), 0o700, "one that went away meanwhile");
        assert_eq!(mode(&directory.join("prefs.json")), 0o600);
        assert_eq!(Prefs::open(&directory).recents(), ["a@b"]);
    }

    #[test]
    fn a_directory_lost_after_the_check_is_not_made_again() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("kamui");
        let values = Values::from([(ONBOARDED.into(), true.into())]);

        private_directory(&directory).unwrap();
        std::fs::remove_dir(&directory).unwrap();
        let error = write(&directory, &values).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(!directory.exists());

        // Even in a directory others can read, the file is the user's alone.
        std::fs::create_dir(&directory).unwrap();
        std::fs::set_permissions(&directory, Permissions::from_mode(0o755)).unwrap();
        write(&directory, &values).unwrap();
        assert_eq!(mode(&directory.join(FILE)), 0o600);
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
    }

    #[test]
    fn settings_an_older_or_newer_kamui_wrote_are_kept() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join(FILE);
        std::fs::write(&file, r#"{"recents": ["a@b"], "later": {"x": 1}}"#).unwrap();
        std::fs::set_permissions(&file, Permissions::from_mode(0o644)).unwrap();

        let prefs = Prefs::open(directory.path());
        assert_eq!(prefs.recents(), ["a@b"]);
        prefs.set_onboarded(true);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "{\n  \"later\": {\n    \"x\": 1\n  },\n  \"onboarded\": true,\n  \"recents\": [\n    \"a@b\"\n  ]\n}"
        );
        assert_eq!(mode(&file), 0o600);
    }

    #[test]
    fn a_file_that_is_not_settings_is_set_aside() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join(FILE), "{ not json").unwrap();
        let prefs = Prefs::open(directory.path());
        assert!(!prefs.onboarded());
        prefs.set_onboarded(true);
        assert!(Prefs::open(directory.path()).onboarded());
        assert_eq!(
            std::fs::read(directory.path().join("prefs.json.bad")).unwrap(),
            b"{ not json"
        );
    }

    #[test]
    fn a_link_is_neither_followed_nor_written_through() {
        let root = tempfile::tempdir().unwrap();
        let (elsewhere, link) = (root.path().join("elsewhere"), root.path().join("kamui"));
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::set_permissions(&elsewhere, Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();

        let prefs = Prefs::open(&link);
        prefs.set_recents(&["a@b".into()]);
        assert_eq!(prefs.recents(), ["a@b"], "kept until Kamui quits");
        assert_eq!(mode(&elsewhere), 0o755);
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
    }

    #[test]
    fn settings_hold_when_the_directory_is_lost_meanwhile() {
        let root = tempfile::tempdir().unwrap();
        let (directory, moved) = (root.path().join("kamui"), root.path().join("moved"));
        let prefs = Prefs::open(&directory);
        prefs.set_executable(Some("/opt/kamui"));
        prefs.set_onboarded(true);
        prefs.set_recents(&["a@b".into()]);

        std::fs::rename(&directory, &moved).unwrap();
        std::fs::write(&directory, "someone else's").unwrap();
        std::fs::set_permissions(&directory, Permissions::from_mode(0o644)).unwrap();
        let saved = std::fs::read(moved.join("prefs.json")).unwrap();

        prefs.set_recents(&["c".into(), "a@b".into()]);
        assert_eq!(prefs.recents(), ["c", "a@b"], "the change that found out");
        assert_eq!(prefs.executable().as_deref(), Some("/opt/kamui"));
        assert!(prefs.onboarded());
        prefs.set_executable(None);
        assert_eq!(prefs.executable(), None, "and those after it");

        assert_eq!(std::fs::read(&directory).unwrap(), b"someone else's");
        assert_eq!(mode(&directory), 0o644);
        assert_eq!(std::fs::read(moved.join("prefs.json")).unwrap(), saved);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 2);
    }

    #[test]
    fn an_edited_file_cannot_pass_ssh_an_option() {
        let directory = tempfile::tempdir().unwrap();
        let prefs = Prefs::open(directory.path());
        let many = (0..20).map(|i| format!("host{i}"));
        let stored: Vec<String> = ["-oProxyCommand=evil", "a b", "pi", "pi"]
            .map(String::from)
            .into_iter()
            .chain(many)
            .collect();
        prefs.set_recents(&stored);
        prefs.set(ONBOARDED, Some("not a bool".into()));
        let recents = prefs.recents();
        assert_eq!(recents[..2], ["pi", "host0"]);
        assert_eq!(recents.len(), RECENT_LIMIT);
        assert!(!prefs.onboarded());
    }
}
