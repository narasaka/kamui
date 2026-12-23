//! What every host runs behind the model: kamui itself, on background
//! threads that report back with `AppHandle::update`. The macOS and Linux
//! hosts wrap it in their [`Backend`](crate::ui::model::Backend) and add
//! only what differs between desktops: windows, menus, and settings.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rune::{AppHandle, Tx};

use crate::core::prompt::{PromptHandler, PromptReply, PromptResponder, SshPrompt};
use crate::core::{KamuiClient, KamuiError, locator, ssh_config};
use crate::ui::model::{Model, POLL_INTERVAL, Snapshot};

/// What background threads need to run kamui.
struct Context {
    environment: HashMap<String, String>,
    override_path: Option<String>,
    executable: Option<PathBuf>,
    bundled: Option<PathBuf>,
}

struct Shared {
    context: Mutex<Context>,
    /// The login shell's PATH and SSH agent have been read.
    ready: AtomicBool,
    refreshing: AtomicBool,
    /// A refresh was asked for while one ran; it runs again when done.
    again: AtomicBool,
}

impl Shared {
    fn client(&self) -> Option<KamuiClient> {
        let context = self.context.lock().unwrap();
        context
            .executable
            .clone()
            .map(|executable| KamuiClient::new(executable, context.environment.clone()))
    }
}

/// The window's poll: the model's, then the native menu.
pub fn poll(m: &mut Model, now: f64, tx: &mut Tx) -> bool {
    let changed = m.poll(now, tx);
    m.sync_menu();
    changed
}

#[derive(Clone)]
pub struct Engine {
    pub handle: AppHandle<Model>,
    shared: Arc<Shared>,
}

/// Relays one connection's prompts to the window.
struct WindowPrompts {
    engine: Engine,
    destination: String,
}

impl PromptHandler for WindowPrompts {
    fn ask(&self, prompt: SshPrompt, responder: PromptResponder) {
        let destination = self.destination.clone();
        self.engine.update(move |m, _| {
            m.prompt_arrived(&destination, prompt, responder);
        });
    }
    fn withdraw(&self, id: i64) {
        let destination = self.destination.clone();
        self.engine.update(move |m, _| {
            m.prompt_withdrawn(&destination, id);
        });
    }
    fn notice(&self, text: &str) {
        let (destination, text) = (self.destination.clone(), text.to_owned());
        self.engine
            .update(move |m, _| m.notice(&destination, &text));
    }
}

impl Engine {
    /// `environment` is what kamui runs with until the login shell's PATH
    /// and SSH agent replace this process's.
    pub fn new(
        handle: AppHandle<Model>,
        environment: HashMap<String, String>,
        override_path: Option<String>,
        bundled: Option<PathBuf>,
    ) -> Self {
        Self {
            handle,
            shared: Arc::new(Shared {
                context: Mutex::new(Context {
                    environment,
                    override_path,
                    executable: None,
                    bundled,
                }),
                ready: AtomicBool::new(false),
                refreshing: AtomicBool::new(false),
                again: AtomicBool::new(false),
            }),
        }
    }

    /// Reads the login shell's environment off the UI thread, runs `ready`,
    /// then polls status for the app's life.
    pub fn start(&self, ready: impl FnOnce() + Send + 'static) {
        let engine = self.clone();
        std::thread::spawn(move || {
            let base = engine.environment();
            let environment =
                locator::login_environment(&crate::core::runner::ProcessRunner, &base);
            engine.shared.context.lock().unwrap().environment = environment;
            engine.shared.ready.store(true, Ordering::SeqCst);
            ready();
            loop {
                engine.refresh();
                std::thread::sleep(POLL_INTERVAL);
            }
        });
    }

    pub fn environment(&self) -> HashMap<String, String> {
        self.shared.context.lock().unwrap().environment.clone()
    }

    /// Runs `f` on the UI thread and brings the native menu up to date.
    pub fn update(&self, f: impl FnOnce(&mut Model, &mut Tx) + Send + 'static) {
        self.handle.update(move |m, tx| {
            f(m, tx);
            m.sync_menu();
        });
    }

    pub fn refresh(&self) {
        let shared = &self.shared;
        if !shared.ready.load(Ordering::SeqCst) {
            return;
        }
        if shared.refreshing.swap(true, Ordering::SeqCst) {
            // The running refresh may have read settings from before this call.
            shared.again.store(true, Ordering::SeqCst);
            return;
        }
        let engine = self.clone();
        std::thread::spawn(move || {
            let shared = &engine.shared;
            let hosts = ssh_config::load_default();
            let executable = {
                let mut context = shared.context.lock().unwrap();
                let located = locator::locate(
                    context.override_path.as_deref(),
                    &context.environment,
                    context.bundled.as_deref(),
                    locator::is_executable,
                );
                context.executable = located.clone();
                located
            };
            // Without kamui there is nothing to ask, which is an answer: setup
            // starts there and offers to choose it.
            let (sessions, problem, answered) = match shared.client() {
                None => (
                    Some(Vec::new()),
                    Some(KamuiError::ExecutableNotFound.to_string()),
                    true,
                ),
                Some(client) => match client.status() {
                    Ok(document) => (Some(document.sessions), None, true),
                    Err(error) => (None, Some(error.to_string()), false),
                },
            };
            shared.refreshing.store(false, Ordering::SeqCst);
            if shared.again.swap(false, Ordering::SeqCst) {
                engine.refresh();
            }
            engine.handle.update_if(move |m, _| {
                let backend = m.backend.clone();
                let snapshot = Snapshot {
                    sessions,
                    problem,
                    executable,
                    hosts,
                    launches_at_login: backend.launches_at_login(),
                };
                let first = !m.loaded;
                let changed = m.apply_if_changed(snapshot);
                let had_tour = m.tour.is_some();
                if m.decide_first_run(backend.onboarded(), answered) {
                    backend.save_onboarded(true);
                }
                m.sync_menu();
                changed || first || had_tour != m.tour.is_some()
            });
        });
    }

    pub fn connect(&self, destination: String) {
        let engine = self.clone();
        let Some(client) = self.shared.client() else {
            // The model counts this destination as pending until it hears.
            self.update(move |m, tx| {
                m.connect_finished(&destination, Err(KamuiError::ExecutableNotFound), tx)
            });
            return;
        };
        std::thread::spawn(move || {
            let prompts = Arc::new(WindowPrompts {
                engine: engine.clone(),
                destination: destination.clone(),
            });
            let sign_in = engine.clone();
            let target = destination.clone();
            let result = client.connect(&destination, Some(prompts), move |url| {
                let target = target.clone();
                sign_in.update(move |m, tx| m.sign_in_requested(&target, url, tx));
            });
            engine.update(move |m, tx| m.connect_finished(&destination, result, tx));
        });
    }

    /// Runs `work` with kamui on a background thread, then `done` with its
    /// result on the UI thread.
    fn run(
        &self,
        work: impl FnOnce(&KamuiClient) -> Result<(), KamuiError> + Send + 'static,
        done: impl FnOnce(&mut Model, Result<(), KamuiError>) + Send + 'static,
    ) {
        let engine = self.clone();
        let Some(client) = self.shared.client() else {
            self.update(move |m, _| done(m, Err(KamuiError::ExecutableNotFound)));
            return;
        };
        std::thread::spawn(move || {
            let result = work(&client);
            engine.update(move |m, _| done(m, result));
        });
    }

    pub fn stop(&self, destination: String, id: u64) {
        self.run(
            move |client| client.stop(&destination),
            move |m, result| m.stop_finished(id, result),
        );
    }

    pub fn stop_then_decline(&self, destination: String, responder: PromptResponder, id: u64) {
        let client = self.shared.client();
        let engine = self.clone();
        std::thread::spawn(move || {
            let result = client.map_or(Err(KamuiError::ExecutableNotFound), |c| {
                c.stop(&destination)
            });
            responder.reply(PromptReply::Decline);
            engine.update(move |m, _| m.stop_finished(id, result));
        });
    }

    pub fn stop_all(&self, id: u64) {
        self.run(KamuiClient::stop_all, move |m, result| {
            m.stop_finished(id, result)
        });
    }

    pub fn stop_ports(&self, destination: String, ports: Vec<u16>, save: bool, id: u64) {
        self.run(
            move |client| client.stop_ports(&destination, &ports, save),
            move |m, result| m.ports_stopped(id, result),
        );
    }

    /// Commands use the new choice from now on, not after the next poll.
    pub fn set_executable_override(&self, path: Option<String>) {
        let mut context = self.shared.context.lock().unwrap();
        context.executable = locator::locate(
            path.as_deref(),
            &context.environment,
            context.bundled.as_deref(),
            locator::is_executable,
        );
        context.override_path = path;
    }
}
