//! The app's settings: Rune's store, one JSON file at
//! `$XDG_CONFIG_HOME/dev.narasaka.kamui/prefs.json`. The kamui CLI's own
//! configuration stays in `$XDG_CONFIG_HOME/kamui`.

use std::cell::RefCell;

use rune::prefs::{Prefs as Store, PrefsError};

use crate::core::destination;
use crate::ui::model::RECENT_LIMIT;

const EXECUTABLE: &str = "executable";
const ONBOARDED: &str = "onboarded";
const RECENTS: &str = "recents";

pub struct Prefs(RefCell<Store>);

impl Prefs {
    pub fn new(store: Store) -> Self {
        Self(RefCell::new(store))
    }

    pub fn executable(&self) -> Option<String> {
        self.0
            .borrow()
            .get::<String>(EXECUTABLE)
            .filter(|path| !path.is_empty())
    }

    pub fn set_executable(&self, path: Option<&str>) {
        let mut store = self.0.borrow_mut();
        report(match path {
            Some(path) => store.set(EXECUTABLE, path),
            None => store.remove(EXECUTABLE),
        });
    }

    pub fn onboarded(&self) -> bool {
        self.0.borrow().get(ONBOARDED).unwrap_or(false)
    }

    pub fn set_onboarded(&self, done: bool) {
        report(self.0.borrow_mut().set(ONBOARDED, &done));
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
        report(self.0.borrow_mut().set(RECENTS, recents));
    }
}

/// A setting that can't be saved still holds until Kamui quits.
fn report(saved: Result<(), PrefsError>) {
    if let Err(error) = saved {
        eprintln!("kamui-app: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_outlast_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dev.narasaka.kamui/prefs.json");
        let open = || Prefs::new(Store::at(&path));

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
