//! The Linux host: runs the Rune window and gives the model its backend:
//! the shared [`Engine`] plus a tray icon, XDG settings and autostart, and
//! one Kamui per user.
//!
//! Opening Kamui shows its window; `--background`, which opening at login
//! uses, starts in the tray. Closing the window leaves Kamui in the tray
//! when the desktop shows one and quits it otherwise, so it never runs
//! where nobody can reach it; when the tray goes and stays away, the window
//! comes back. Quitting leaves sessions running, because they live in
//! kamui's controller.
//!
//! Messages and prompts show in the window, since Linux has no toast that
//! every desktop draws. They open it when it is hidden. One that is open
//! without the keyboard stays where it is and asks for attention, which
//! Hyprland and sway show as an urgent window. Only the user, from the tray
//! or by starting Kamui again, brings an open window to where they are
//! ([`activate`]). The tray names a prompt for as long as it waits.

mod autostart;
mod instance;
mod prefs;
mod tray;

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{DirBuilder, File, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rune::{App, Tx, tray::TrayEvent};

use crate::core::locator;
use crate::core::prompt::PromptResponder;
use crate::engine::{self, Engine};
use crate::ui::menu::{self, Action};
use crate::ui::model::{self, Backend, Model};
use autostart::Autostart;
use instance::{Launch, Start};
use prefs::Prefs;

/// The Wayland app id, the X11 class, and the name of the .desktop file and
/// icon that packages install.
pub const APP_ID: &str = "dev.narasaka.kamui";

/// How often to look for a tray, which a bar that restarts takes away.
const TRAY_INTERVAL: Duration = Duration::from_secs(2);
/// How long Kamui waits for a tray, at login or while a bar restarts, before
/// it shows the window instead.
const TRAY_PATIENCE: Duration = Duration::from_secs(15);

/// How long a compositor gets to focus the window it was asked to.
const FOCUS_PATIENCE: Duration = Duration::from_millis(250);
/// How long a new window gets for its first focus, from its first frame.
const FIRST_FOCUS_PATIENCE: Duration = Duration::from_secs(1);

const ACTIVATION: [&str; 2] = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"];
/// An open connection to the compositor, by its descriptor.
const WAYLAND_SOCKET: &str = "WAYLAND_SOCKET";

const USAGE: &str = "Kamui, a window for the kamui command-line tool.

Usage: kamui-app [--background]

  --background  Start in the tray, without a window
  --version     Print the version
  --help        Print this help";

type SharedIcon = Arc<Mutex<Option<tray::Icon>>>;

struct LinuxBackend {
    engine: Engine,
    prefs: Prefs,
    autostart: Autostart,
    icon: SharedIcon,
    /// What Rune last reported. It stays as it is when the window closes:
    /// Wayland reports no lost focus then, and Rune, which reports only
    /// changes, says nothing when the next window gets the keyboard. It is
    /// wrong for a next window that opens without the keyboard, such as
    /// behind a fullscreen one, until that window has had it once. Until
    /// then a prompt doesn't mark it urgent and [`activate`] doesn't open it
    /// anew. Resetting this on close is no fix: Rune stays silent for a
    /// window that does get the keyboard, and [`activate`] would open that
    /// one anew.
    focused: Cell<bool>,
    quitting: Arc<AtomicBool>,
}

impl Backend for LinuxBackend {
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
        if let Some(icon) = &mut *self.icon.lock().unwrap() {
            icon.show(tray::Shown::of(m));
        }
    }

    fn launches_at_login(&self) -> bool {
        self.autostart.enabled()
    }

    fn set_launch_at_login(&self, enabled: bool) -> Result<bool, String> {
        self.autostart.set(enabled)?;
        Ok(self.autostart.enabled())
    }

    fn save_executable_override(&self, path: Option<String>) {
        self.prefs.set_executable(path.as_deref());
        self.engine.set_executable_override(path);
    }

    fn onboarded(&self) -> bool {
        self.prefs.onboarded()
    }

    fn save_onboarded(&self, done: bool) {
        self.prefs.set_onboarded(done);
    }

    fn save_recents(&self, recents: &[String]) {
        self.prefs.set_recents(recents);
    }

    /// Opens a hidden window, which most compositors give the keyboard, or
    /// asks for attention for an open one, which on Wayland marks it urgent
    /// where it is. Unlike [`activate`], it never opens an open window anew:
    /// a prompt or message comes on its own, and that would take the keyboard
    /// from what the user is doing. Menu items that show the window call this
    /// too, and the tray follows them with [`activate`].
    fn show_window(&self) {
        // Asking for a window that has the keyboard would mark it urgent.
        if !self.window_in_front() && !self.quitting.load(Ordering::SeqCst) {
            self.engine.handle.open();
        }
    }

    fn window_in_front(&self) -> bool {
        self.engine.handle.is_visible() && self.focused.get()
    }

    fn focus_changed(&self, focused: bool) {
        self.focused.set(focused);
    }

    fn quit(&self) {
        self.quitting.store(true, Ordering::SeqCst);
        self.engine.handle.quit();
    }
}

fn on_close(m: &mut Model, _: &mut Tx) {
    if !REMAPPING.load(Ordering::SeqCst) {
        m.window_closed();
    }
}

fn on_focus(m: &mut Model, focused: bool, _: &mut Tx) {
    NEWEST.lock().unwrap().focus_reported(Instant::now());
    m.backend.focus_changed(focused);
}

/// The window is closing only to open again.
static REMAPPING: AtomicBool = AtomicBool::new(false);

static NEWEST: Mutex<Newest> = Mutex::new(Newest { settles: None });

/// The window opened last, which counts as left behind only once it has had
/// its chance to get the keyboard. Rune calls a window visible from before
/// its first frame, and the compositor focuses it only after that.
struct Newest {
    /// When that chance is over: None until the first frame. No two windows
    /// share this moment, so it also tells whether the window is still the
    /// same one.
    settles: Option<Instant>,
}

impl Newest {
    fn opened(&mut self) {
        self.settles = None;
    }

    fn drawn(&mut self, now: Instant) {
        self.settles.get_or_insert(now + FIRST_FOCUS_PATIENCE);
    }

    /// Losing the keyboard, too, means that the window had it.
    fn focus_reported(&mut self, now: Instant) {
        self.settles = Some(self.settles.map_or(now, |at| at.min(now)));
    }

    /// The window, if asking for it now may leave it where the user doesn't
    /// see it. X11 can focus one that is open.
    fn settled(&self, wayland: bool, visible: bool, now: Instant) -> Option<Instant> {
        self.settles.filter(|at| wayland && visible && *at <= now)
    }

    /// Whether the window that was `asked` for is still the one that is open,
    /// without the keyboard.
    fn left_behind(&self, asked: Instant, visible: bool, in_front: bool) -> bool {
        self.settles == Some(asked) && visible && !in_front
    }
}

/// Shows the window because the user asked for it, with the activation token
/// of the launcher or tray if it gave one.
///
/// Hyprland and sway only mark an open window urgent without a token from
/// real input, and Omarchy's launcher and tray give none. New windows do get
/// the keyboard there, so a window left behind is opened anew, which also
/// brings it to the workspace the user is on. The model keeps everything it
/// shows, such as a prompt. One that is new, or opened since, stays: it only
/// waits for the keyboard. Prompts and messages, which nobody asked for,
/// don't come here but to [`Backend::show_window`].
fn activate(engine: &Engine, wayland: bool, token: Option<String>) {
    let handle = engine.handle.clone();
    let asked = NEWEST
        .lock()
        .unwrap()
        .settled(wayland, handle.is_visible(), Instant::now());
    match token {
        Some(token) => handle.activate(token),
        None => handle.open(),
    }
    let Some(asked) = asked else {
        return;
    };
    std::thread::spawn(move || {
        std::thread::sleep(FOCUS_PATIENCE);
        let closing = handle.clone();
        handle.update_if(move |m, tx| {
            let left_behind = NEWEST.lock().unwrap().left_behind(
                asked,
                closing.is_visible(),
                m.backend.window_in_front(),
            );
            if left_behind && !REMAPPING.swap(true, Ordering::SeqCst) {
                tx.close_window();
                std::thread::spawn(move || {
                    let started = Instant::now();
                    while closing.is_visible() && started.elapsed() < Duration::from_secs(1) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    REMAPPING.store(false, Ordering::SeqCst);
                    closing.open();
                });
            }
            false
        });
    });
}

/// An absolute directory from the environment, else one under the home
/// directory. The XDG specification has relative paths ignored.
fn xdg(
    var: impl Fn(&str) -> Option<OsString>,
    name: &str,
    under_home: Option<&str>,
) -> Option<PathBuf> {
    let absolute = |name| {
        var(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    absolute(name).or_else(|| Some(absolute("HOME")?.join(under_home?)))
}

/// Makes `directory` one that only the user can read, whatever it was
/// before. Fails rather than follow a link, which could point at a directory
/// that isn't Kamui's, and where the filesystem keeps no permissions.
fn private_directory(directory: &Path) -> io::Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    let opened = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(directory)?;
    let mode = || Ok::<_, io::Error>(opened.metadata()?.permissions().mode() & 0o777);
    if mode()? != 0o700 {
        opened.set_permissions(Permissions::from_mode(0o700))?;
        if mode()? != 0o700 {
            return Err(io::Error::other("its permissions can't be changed"));
        }
    }
    Ok(())
}

/// The environment kamui starts with, without what is for Kamui's own window
/// and works once.
fn environment(vars: impl Iterator<Item = (OsString, OsString)>) -> HashMap<String, String> {
    vars.filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .filter(|(name, _)| name != WAYLAND_SOCKET && !ACTIVATION.contains(&name.as_str()))
        .collect()
}

enum Command {
    Run { background: bool },
    Print(String),
    Refuse(String),
}

fn parse(arguments: impl Iterator<Item = OsString>) -> Command {
    let mut background = false;
    for argument in arguments {
        match argument.to_str() {
            Some("--background") => background = true,
            Some("--version") => return Command::Print(format!("Kamui {}", model::version())),
            Some("--help" | "-h") => return Command::Print(USAGE.into()),
            _ => {
                return Command::Refuse(format!(
                    "kamui-app: unknown argument {argument:?}\n\n{USAGE}"
                ));
            }
        }
    }
    Command::Run { background }
}

pub fn run() -> ExitCode {
    match parse(std::env::args_os().skip(1)) {
        Command::Print(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Command::Refuse(text) => {
            eprintln!("{text}");
            ExitCode::from(2)
        }
        Command::Run { background } => match start(background) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("kamui-app: {error}");
                ExitCode::FAILURE
            }
        },
    }
}

fn on_wayland(var: impl Fn(&str) -> Option<OsString>) -> bool {
    ["WAYLAND_DISPLAY", WAYLAND_SOCKET]
        .iter()
        .any(|name| var(name).is_some_and(|value| !value.is_empty()))
}

fn start(background: bool) -> Result<(), String> {
    let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    // Asked now, because connecting takes WAYLAND_SOCKET out of the
    // environment.
    let wayland = on_wayland(var);
    if !wayland && var("DISPLAY").is_none() {
        return Err("there is no Wayland or X11 display to open a window on".into());
    }
    let config = xdg(var, "XDG_CONFIG_HOME", Some(".config")).ok_or("HOME is not set")?;
    let runtime = xdg(var, "XDG_RUNTIME_DIR", None)
        .or_else(|| xdg(var, "XDG_STATE_HOME", Some(".local/state")))
        .ok_or("HOME is not set")?
        .join(APP_ID);
    let token = ACTIVATION
        .iter()
        .find_map(|name| var(name)?.into_string().ok());
    let start = if background {
        Start::Background
    } else {
        Start::Window(token.as_deref())
    };
    let instance = match instance::launch(&runtime, start) {
        Ok(Launch::First(instance)) => instance,
        Ok(Launch::Running) => return Ok(()),
        Err(error) => return Err(format!("could not start in {}: {error}", runtime.display())),
    };

    let executable = std::env::current_exe().ok();
    let bundled = executable
        .as_ref()
        .and_then(|path| Some(path.parent()?.join("kamui")))
        .filter(|path| locator::is_executable(path));
    let autostart = Autostart::new(
        &config,
        executable.map(|path| autostart::stable_path(&path, var("PATH").as_deref())),
    );
    let prefs = Prefs::open(&config.join(APP_ID));

    rune::set_app_id(APP_ID);
    let mut spec = crate::ui::spec();
    spec.poll = Some(engine::poll);
    let mut app = App::new(spec)
        // Kamui reads its own command line.
        .args(Vec::new())
        .keep_running()
        .on_close(on_close)
        .on_focus(on_focus)
        .on_window(|_| NEWEST.lock().unwrap().opened())
        .on_ready(|_| NEWEST.lock().unwrap().drawn(Instant::now()));
    if background {
        app = app.windowless();
    }
    let engine = Engine::new(
        app.handle(),
        environment(std::env::vars_os()),
        prefs.executable(),
        bundled.clone(),
    );
    let icon = SharedIcon::default();
    let quitting = Arc::new(AtomicBool::new(false));
    let opener = engine.clone();
    let _lock = instance.serve(quitting.clone(), move |token| {
        activate(&opener, wayland, token)
    });
    let failure = Arc::new(Mutex::new(None));
    watch_desktop(&engine, &icon, &failure, wayland);

    let polling = engine.clone();
    let app = app.init(move || {
        let recents = prefs.recents();
        let executable_override = prefs.executable();
        let mut m = Model::new(Rc::new(LinuxBackend {
            engine,
            prefs,
            autostart,
            icon,
            focused: Cell::new(false),
            quitting,
        }));
        m.background = background;
        m.launches_at_login = m.backend.launches_at_login();
        m.bundled = bundled;
        m.executable_override = executable_override;
        m.recents = recents;
        // Until the session bus says there is one.
        m.tray = false;
        m
    });
    polling.start(|| {});
    app.try_run()?;
    match failure.lock().unwrap().take() {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Puts the icon in the tray and keeps the model told whether the desktop
/// shows one, for as long as Kamui runs.
fn watch_desktop(
    engine: &Engine,
    icon: &SharedIcon,
    failure: &Arc<Mutex<Option<String>>>,
    wayland: bool,
) {
    let (engine, icon, failure) = (engine.clone(), icon.clone(), failure.clone());
    std::thread::spawn(move || {
        let events = engine.clone();
        match tray::Icon::new(move |event| tray_event(&events, wayland, event)) {
            Ok(made) => *icon.lock().unwrap() = Some(made),
            Err(error) => eprintln!("kamui-app: no tray icon: {error}"),
        }
        let has_icon = icon.lock().unwrap().is_some();
        let host = has_icon.then(tray::Host::connect).flatten();
        let mut absence = Absence::new(Instant::now());
        let mut shown = None;
        loop {
            let present = host.as_ref().is_some_and(tray::Host::present);
            if shown != Some(present) {
                shown = Some(present);
                engine.update(move |m, _| m.tray = present);
            }
            if absence.lasted(present, Instant::now()) {
                let handle = engine.handle.clone();
                engine.update(move |m, _| {
                    // One that is open stays where the user left it.
                    if !handle.is_visible() {
                        m.backend.show_window();
                    }
                });
            }
            if let Some(error) = engine.handle.window_error() {
                // Without a window Kamui can ask nothing and show nothing.
                let error = format!(
                    "could not open the window: {error}. Kamui needs a display and a Vulkan driver."
                );
                *failure.lock().unwrap() = Some(error);
                engine.update(|m, _| m.backend.quit());
                return;
            }
            std::thread::sleep(TRAY_INTERVAL);
        }
    });
}

/// How long nothing has shown the tray icon. Closing the window without a
/// tray quits, so a window that is hidden once the wait is over went to a
/// tray that has gone, or never opened.
struct Absence {
    present: bool,
    /// When the wait is over; None once it was, or while a tray shows.
    deadline: Option<Instant>,
}

impl Absence {
    fn new(now: Instant) -> Self {
        Self {
            present: false,
            deadline: Some(now + TRAY_PATIENCE),
        }
    }

    /// Whether the tray has just been gone for too long: once per absence.
    fn lasted(&mut self, present: bool, now: Instant) -> bool {
        if present {
            self.deadline = None;
        } else if self.present {
            self.deadline = Some(now + TRAY_PATIENCE);
        }
        self.present = present;
        self.deadline.take_if(|deadline| now >= *deadline).is_some()
    }
}

fn tray_event(engine: &Engine, wayland: bool, event: TrayEvent) {
    match event {
        TrayEvent::Activate { token } => activate(engine, wayland, token),
        TrayEvent::Menu(id) => {
            let opener = engine.clone();
            engine.update(move |m, tx| {
                let action = tray::picked(m, &id);
                // Stop All Sessions has no action once there are none; the
                // window shows that.
                let opens = !matches!(action, Some(Action::StopAll | Action::Quit));
                if let Some(action) = action {
                    menu::pick(m, action, tx);
                }
                if opens {
                    activate(&opener, wayland, None);
                }
            });
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &'static [(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        move |name| pairs.iter().find(|p| p.0 == name).map(|p| p.1.into())
    }

    #[test]
    fn xdg_directories_must_be_absolute() {
        let config = |pairs| xdg(vars(pairs), "XDG_CONFIG_HOME", Some(".config"));
        assert_eq!(
            config(&[("HOME", "/h"), ("XDG_CONFIG_HOME", "/x")]),
            Some("/x".into())
        );
        assert_eq!(
            config(&[("HOME", "/h"), ("XDG_CONFIG_HOME", "x")]),
            Some("/h/.config".into())
        );
        assert_eq!(config(&[]), None);
        assert_eq!(xdg(vars(&[("HOME", "/h")]), "XDG_RUNTIME_DIR", None), None);
    }

    #[test]
    fn closing_the_window_keeps_the_focus_rune_last_reported() {
        let root = tempfile::tempdir().unwrap();
        let app = App::new(crate::ui::spec());
        let backend = Rc::new(LinuxBackend {
            engine: Engine::new(app.handle(), HashMap::new(), None, None),
            prefs: Prefs::open(&root.path().join("prefs")),
            autostart: Autostart::new(root.path(), None),
            icon: SharedIcon::default(),
            focused: Cell::new(false),
            quitting: Arc::default(),
        });
        let mut m = Model::new(backend.clone());
        m.tray = true;
        let mut tx = Tx::default();
        on_focus(&mut m, true, &mut tx);
        on_close(&mut m, &mut tx);
        assert!(!backend.window_in_front(), "nothing is open");
        // Rune doesn't report the next window's focus: nothing changed.
        assert!(backend.focused.get());
        on_focus(&mut m, false, &mut tx);
        assert!(!backend.focused.get());
    }

    #[test]
    fn a_window_waiting_for_its_first_focus_is_not_left_behind() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut newest = Newest { settles: None };
        newest.opened();
        assert_eq!(newest.settled(true, true, at(5000)), None, "no frame yet");
        newest.drawn(at(5000));
        assert_eq!(newest.settled(true, true, at(5900)), None, "no focus yet");
        let never_focused = newest.settled(true, true, at(6000)).unwrap();
        assert!(newest.left_behind(never_focused, true, false));

        newest.opened();
        newest.drawn(at(7000));
        newest.focus_reported(at(7300));
        assert_eq!(newest.settled(true, true, at(7300)), Some(at(7300)));
        assert_eq!(newest.settled(true, false, at(7300)), None, "it is closed");
        assert_eq!(newest.settled(false, true, at(7300)), None, "X11");
    }

    #[test]
    fn only_the_window_that_was_asked_for_opens_anew() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut newest = Newest { settles: None };
        newest.opened();
        newest.drawn(start);
        newest.focus_reported(at(10));
        newest.focus_reported(at(2000));
        let asked = newest.settled(true, true, at(3000)).unwrap();
        assert!(newest.left_behind(asked, true, false));
        assert!(!newest.left_behind(asked, true, true), "it has focus now");
        assert!(!newest.left_behind(asked, false, false), "it was closed");
        // Closed and opened again before the wait is over.
        newest.opened();
        assert!(!newest.left_behind(asked, true, false), "no frame yet");
        newest.drawn(at(3150));
        assert!(!newest.left_behind(asked, true, false), "no focus yet");
        newest.focus_reported(at(3200));
        assert!(!newest.left_behind(asked, true, false), "it is another one");
    }

    #[test]
    fn kamui_does_not_get_the_launchers_tokens() {
        let vars = [
            ("PATH", "/bin"),
            ("XDG_ACTIVATION_TOKEN", "t"),
            ("DESKTOP_STARTUP_ID", "s"),
            ("WAYLAND_SOCKET", "3"),
        ];
        let environment = environment(vars.iter().map(|(k, v)| (k.into(), v.into())));
        assert_eq!(
            environment,
            HashMap::from([("PATH".to_owned(), "/bin".to_owned())])
        );
    }

    #[test]
    fn a_connection_the_compositor_opened_is_wayland_too() {
        assert!(on_wayland(vars(&[("WAYLAND_SOCKET", "3")])));
        assert!(on_wayland(vars(&[("WAYLAND_DISPLAY", "wayland-1")])));
        assert!(!on_wayland(vars(&[
            ("WAYLAND_DISPLAY", ""),
            ("DISPLAY", ":0")
        ])));
    }

    #[test]
    fn the_window_shows_once_for_a_tray_that_stays_away() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut absence = Absence::new(start);
        assert!(!absence.lasted(false, at(14)), "it may still start");
        assert!(!absence.lasted(true, at(16)));
        assert!(!absence.lasted(false, at(60)), "the bar restarts");
        assert!(!absence.lasted(true, at(74)));
        assert!(!absence.lasted(false, at(80)));
        assert!(!absence.lasted(false, at(94)));
        assert!(absence.lasted(false, at(95)));
        assert!(!absence.lasted(false, at(97)), "only once");
        assert!(Absence::new(start).lasted(false, at(15)), "at login");
    }

    #[test]
    fn unknown_arguments_are_refused() {
        let parse = |args: &[&str]| parse(args.iter().map(OsString::from));
        assert!(matches!(parse(&[]), Command::Run { background: false }));
        assert!(matches!(
            parse(&["--background"]),
            Command::Run { background: true }
        ));
        assert!(matches!(parse(&["--version"]), Command::Print(_)));
        assert!(matches!(parse(&["pi"]), Command::Refuse(_)));
    }
}
