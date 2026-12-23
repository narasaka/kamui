//! The macOS host: runs the Rune window as an accessory (menu bar) app,
//! owns the status item, and gives the model its backend: the shared
//! [`Engine`] plus toasts, the Dock icon, settings, and updates.
//!
//! The app starts with no window. It opens one for first-run setup, for an
//! SSH prompt, and when the user asks; messages are toasts under the menu
//! bar unless the window is in front. While a window shows, the app has a
//! Dock icon so ⌘Tab reaches it; closing the window hides the icon again.
//! Quitting the app leaves sessions running, because they live in kamui's
//! controller.

mod native;
mod status_item;

use std::rc::Rc;
use std::time::Duration;

use rune::{
    Align, App, Availability, Chrome, OverlayHandle, OverlayInput, OverlayOptions, OverlaySpec,
    ScreenEdge, Tx,
};
use rune_mac::notify;

use crate::core::locator;
use crate::core::prompt::PromptResponder;
use crate::core::update::{self, Release, Updater};
use crate::engine::{self, Engine};
use crate::ui::model::{Backend, Model, UPDATE_INTERVAL};
use crate::ui::toast::{self, Toast, ToastState};

struct MacBackend {
    engine: Engine,
    toasts: OverlayHandle<ToastState>,
}

impl MacBackend {
    fn updater(&self) -> Updater {
        Updater::new(self.engine.environment())
    }
}

impl Backend for MacBackend {
    fn refresh(&self) {
        self.engine.refresh();
    }

    fn connect(&self, destination: String) {
        self.engine.connect(destination);
    }

    fn stop(&self, destination: String, id: u64) {
        self.engine.stop(destination, id);
    }

    fn stop_then_decline(&self, destination: String, responder: PromptResponder, id: u64) {
        self.engine.stop_then_decline(destination, responder, id);
    }

    fn stop_all(&self, id: u64) {
        self.engine.stop_all(id);
    }

    fn stop_ports(&self, destination: String, ports: Vec<u16>, save: bool, id: u64) {
        self.engine.stop_ports(destination, ports, save, id);
    }

    fn sync_menu(&self, m: &Model) {
        status_item::sync(m);
    }

    fn launches_at_login(&self) -> bool {
        native::launches_at_login()
    }

    fn set_launch_at_login(&self, enabled: bool) -> Result<bool, String> {
        native::set_launches_at_login(enabled)
    }

    fn save_executable_override(&self, path: Option<String>) {
        native::set_executable_override(path.as_deref());
        self.engine.set_executable_override(path);
    }

    fn onboarded(&self) -> bool {
        native::onboarded()
    }

    fn save_onboarded(&self, done: bool) {
        native::set_onboarded(done);
    }

    fn save_recents(&self, recents: &[String]) {
        native::set_recents(recents);
    }

    fn show_window(&self) {
        self.engine.handle.set_dock_icon(true);
        self.engine.handle.open();
    }

    fn window_in_front(&self) -> bool {
        self.engine.handle.is_visible() && notify::app_focused()
    }

    fn toast(&self, toast: Toast) -> bool {
        if self.toasts.availability() == Availability::Unavailable {
            return false;
        }
        // Under the menu bar and the notch.
        let margin = native::top_inset() as f32 + 8.0 - toast::GUTTER;
        self.toasts.place(ScreenEdge::Top, margin.max(0.0));
        // Shown from the same update as the toast, so a hide that the last
        // toast's countdown asked for in the meantime can't land after it.
        let overlay = self.toasts.clone();
        self.toasts.update(move |s, _| {
            s.show(toast);
            overlay.fade_in(TOAST_FADE);
        });
        true
    }

    fn window_closed(&self) {
        self.engine.handle.set_dock_icon(false);
    }

    fn check_for_updates(&self, current: String) {
        let (engine, updater) = (self.engine.clone(), self.updater());
        std::thread::spawn(move || {
            let result = updater.check(&current);
            engine.update(move |m, _| m.update_checked(result));
        });
    }

    fn install_update(&self, release: Release) {
        let (engine, updater) = (self.engine.clone(), self.updater());
        std::thread::spawn(move || {
            let installed = std::env::current_exe()
                .ok()
                .and_then(|exe| update::bundle_of(&exe))
                .ok_or_else(|| "Kamui isn't running from Kamui.app, so it can't update itself. Download the update instead.".to_owned())
                .and_then(|app| updater.install(&release, &app).map(|()| app));
            match installed {
                Ok(app) => relaunch(&engine, &app),
                Err(error) => engine.update(move |m, _| m.update_failed(error)),
            }
        });
    }

    fn save_automatic_update_checks(&self, on: bool) {
        native::set_automatic_update_checks(on);
    }

    fn quit(&self) {
        self.engine.handle.quit();
    }
}

/// Opens the updated app once this one has quit, then quits. Sessions keep
/// running in kamui's controller.
fn relaunch(engine: &Engine, app: &std::path::Path) {
    let (program, arguments) = update::relaunch_command(std::process::id(), app);
    let started = std::process::Command::new(program)
        .args(arguments)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    match started {
        Ok(_) => engine.handle.quit(),
        Err(error) => {
            let error = format!(
                "Kamui updated, but could not restart itself ({error}). Quit Kamui and open it again."
            );
            engine.update(move |m, _| m.update_failed(error));
        }
    }
}

/// Closing the window keeps the app in the menu bar, without a Dock icon.
fn on_close(m: &mut Model, _: &mut Tx) {
    m.window_closed();
}

/// Opening Kamui again from Finder, Spotlight or the Dock shows the window,
/// which an accessory app would not do by itself.
fn on_reopen(m: &mut Model, _: bool, _: &mut Tx) -> bool {
    m.backend.show_window();
    true
}

const TOAST_FADE: Duration = Duration::from_millis(180);

/// The toast's overlay, at the top centre of the main display. Only the card
/// takes clicks; one opens the window on the toast's session and messages.
fn toast_overlay(app: &mut App<Model>, engine: &Engine) -> OverlayHandle<ToastState> {
    let spec = OverlaySpec {
        align: Align::Center,
        ..OverlaySpec::new("Kamui", toast::SIZE, toast::view)
    };
    let toasts = app.overlay(
        spec.options(OverlayOptions {
            input: OverlayInput::Regions,
            // Made at launch, so a toast that can't show is known before
            // one is needed and the window shows the message instead.
            prewarm: true,
            ..OverlayOptions::default()
        })
        .poll(toast::poll),
        ToastState::default(),
    );
    let (overlay, engine) = (toasts.clone(), engine.clone());
    toasts.update(move |s, _| {
        s.on_dismiss = Some(Box::new(move || overlay.fade_out(TOAST_FADE)));
        s.on_open = Some(Box::new(move |toasts| {
            engine.update(move |m, _| m.toast_clicked(toasts))
        }));
    });
    toasts
}

pub fn run() {
    rune_mac::launch();
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.ancestors().nth(3).map(locator::bundled_executable))
        .filter(|path| locator::is_executable(path));
    let override_path = native::executable_override();
    let mut spec = crate::ui::spec();
    spec.poll = Some(engine::poll);
    let mut app = App::new(spec)
        .args(Vec::new())
        .accessory()
        .windowless()
        .keep_running()
        .standard_menus()
        .chrome(Chrome {
            full_size_content: true,
            traffic_lights: Some((18.0, 18.0)),
            drag_regions: true,
        })
        .on_close(on_close)
        .on_reopen(on_reopen);
    let engine = Engine::new(
        app.handle(),
        std::env::vars().collect(),
        override_path.clone(),
        bundled.clone(),
    );
    let toasts = toast_overlay(&mut app, &engine);
    let backend_engine = engine.clone();
    let app = app.init(move || {
        let backend = Rc::new(MacBackend {
            engine: backend_engine,
            toasts,
        });
        let mut m = Model::new(backend);
        m.bundled = bundled;
        m.executable_override = override_path;
        m.recents = native::recents();
        m.launches_at_login = native::launches_at_login();
        m.version = native::version().unwrap_or(m.version);
        m.updates.automatic = native::automatic_update_checks();
        m
    });

    // `on_ready` waits for a native window, which a menu bar app may never
    // open, so the status item and the poller start with the first update
    // the event loop runs.
    let handle = engine.handle.clone();
    handle.update_if(move |m, _| {
        status_item::install(engine.handle.clone());
        m.sync_menu();
        // Once the login shell's environment is known, checks for a newer
        // Kamui now and every few hours; the model skips them while
        // automatic checks are off.
        let updates = engine.clone();
        engine.start(move || {
            std::thread::spawn(move || {
                loop {
                    updates.update(|m, _| m.check_for_updates(false));
                    std::thread::sleep(UPDATE_INTERVAL);
                }
            });
        });
        false
    });
    app.run();
}
