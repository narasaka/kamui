//! The app's settings: Rune's store, one JSON file at
//! `$XDG_CONFIG_HOME/dev.narasaka.kamui/prefs.json`. The kamui CLI's own
//! configuration stays in `$XDG_CONFIG_HOME/kamui`.
//!
//! Rune writes the file readable by everyone, and it names the user's
//! hosts, so its directory is made private before every use. Where that
//! can't be done the settings last until Kamui quits.

use std::cell::RefCell;
use std::io;
use std::path::Path;

use rune::prefs::{Prefs as Store, PrefsError};
use serde_json::Value;

use super::private_directory;
use crate::core::destination;
use crate::ui::model::RECENT_LIMIT;

const EXECUTABLE: &str = "executable";
const ONBOARDED: &str = "onboarded";
const RECENTS: &str = "recents";

pub struct Prefs(RefCell<Store>);

impl Prefs {
    /// The settings kept in `directory`, which is Kamui's own.
    pub fn open(directory: &Path) -> Self {
        Self::new(match private_directory(directory) {
            Ok(()) => Store::at(directory.join("prefs.json")),
            Err(error) => {
                not_saved(directory, &error);
                Store::memory()
            }
        })
    }

    fn new(store: Store) -> Self {
        Self(RefCell::new(store))
    }

    /// Makes a change and saves it, which Rune does at once. A setting that
    /// can't be saved still holds until Kamui quits.
    fn save(&self, change: impl FnOnce(&mut Store) -> Result<(), PrefsError>) {
        let mut store = self.0.borrow_mut();
        // Rune would make a directory that has gone since with the usual,
        // open permissions.
        if let Some(directory) = store.path().and_then(Path::parent)
            && let Err(error) = private_directory(directory)
        {
            not_saved(directory, &error);
            *store = in_memory(&store);
        }
        if let Err(error) = change(&mut store) {
            eprintln!("kamui-app: {error}");
        }
    }

    pub fn executable(&self) -> Option<String> {
        self.0
            .borrow()
            .get::<String>(EXECUTABLE)
            .filter(|path| !path.is_empty())
    }

    pub fn set_executable(&self, path: Option<&str>) {
        self.save(|store| match path {
            Some(path) => store.set(EXECUTABLE, path),
            None => store.remove(EXECUTABLE),
        });
    }

    pub fn onboarded(&self) -> bool {
        self.0.borrow().get(ONBOARDED).unwrap_or(false)
    }

    pub fn set_onboarded(&self, done: bool) {
        self.save(|store| store.set(ONBOARDED, &done));
    }

    /// Recent destinations, most recent first. Values that are not valid
    /// destinations are dropped, so an edited file can't pass an option to
    /// ssh.
    pub fn recents(&self) -> Vec<String> {
        let stored: Vec<String> = self.0.borrow().get(RECENTS).unwrap_or_default();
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
        self.save(|store| store.set(RECENTS, recents));
    }
}

fn not_saved(directory: &Path, error: &io::Error) {
    eprintln!(
        "kamui-app: settings will not be saved: {} can't be made private: {error}",
        directory.display()
    );
}

/// The settings in `store`, kept only until Kamui quits.
fn in_memory(store: &Store) -> Store {
    let mut kept = Store::memory();
    for key in [EXECUTABLE, ONBOARDED, RECENTS] {
        if let Some(value) = store.get::<Value>(key) {
            kept.set(key, &value).expect("nothing is written");
        }
    }
    kept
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
        assert_eq!(Prefs::open(&directory).recents(), ["a@b"]);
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
        let mut store = Store::memory();
        let many = (0..20).map(|i| format!("host{i}"));
        let stored: Vec<String> = ["-oProxyCommand=evil", "a b", "pi", "pi"]
            .map(String::from)
            .into_iter()
            .chain(many)
            .collect();
        store.set(RECENTS, &stored).unwrap();
        store.set(ONBOARDED, "not a bool").unwrap();
        let prefs = Prefs::new(store);
        let recents = prefs.recents();
        assert_eq!(recents[..2], ["pi", "host0"]);
        assert_eq!(recents.len(), RECENT_LIMIT);
        assert!(!prefs.onboarded());
    }
}
