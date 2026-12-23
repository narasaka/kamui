//! The window and model, driven headless through Rune's `Runtime` with a
//! backend that records what it was asked to do.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use rune::{Env, Runtime, TextEdit};

use super::menu::{self, Action, Item};
use super::model::{Model, Page, PendingPrompt, RECENT_LIMIT, Snapshot};
use super::onboarding::{ADVANCE_BEAT, Step, Tour};
use super::platform::Platform;
use super::scenes::{self, Recorder};
use super::toast::{self, Toast, ToastState, Tone};
use super::{SIZE, view};
use crate::core::prompt::{PromptKind, PromptResponder, SshPrompt};
use crate::core::runner::CommandInput;
use crate::core::{Indicator, KamuiError, Session, SessionState};

fn runtime(m: Model) -> Runtime<Model> {
    let mut rt = Runtime::new(
        m,
        view,
        SIZE,
        Env {
            system_dark: false,
            scale: 2.0,
        },
    );
    rt.frame(0.0);
    rt
}

fn settle(rt: &mut Runtime<Model>) {
    for _ in 0..90 {
        rt.frame(1.0 / 60.0);
    }
}

fn press(rt: &mut Runtime<Model>, key: &str) {
    let (x, y) = rt
        .find(key)
        .unwrap_or_else(|| panic!("no element keyed {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

/// The fixture with a recorder whose calls the test reads.
fn fixture() -> (Model, Rc<Recorder>) {
    let (mut m, recorder) = scenes::recorded();
    let base = scenes::fixture();
    m.executable = base.executable;
    m.bundled = base.bundled;
    m.hosts = base.hosts;
    m.sessions = base.sessions;
    m.launches_at_login = true;
    m.loaded = true;
    m.page = base.page;
    (m, recorder)
}

fn first_run() -> (Model, Rc<Recorder>) {
    let (mut m, recorder) = fixture();
    m.sessions.clear();
    m.page = Page::Connect;
    m.tour = Some(Tour::new());
    (m, recorder)
}

/// A responder whose replies land in `written`.
fn responder(id: i64) -> (PromptResponder, Arc<Mutex<String>>) {
    let input = CommandInput::new();
    let written = Arc::new(Mutex::new(String::new()));
    let sink = written.clone();
    input.attach(Box::new(move |data: &[u8]| {
        sink.lock()
            .unwrap()
            .push_str(&String::from_utf8_lossy(data));
        Ok(())
    }));
    (PromptResponder::new(id, input), written)
}

fn ask(m: &mut Model, destination: &str, kind: PromptKind) -> Arc<Mutex<String>> {
    let (responder, written) = responder(1);
    m.prompt_arrived(
        destination,
        SshPrompt {
            id: 1,
            kind,
            text: "Password: ".into(),
        },
        responder,
    );
    written
}

/// Everything the window says.
fn words(rt: &Runtime<Model>) -> String {
    rt.elements()
        .into_iter()
        .flat_map(|e| [e.text, e.label])
        .flatten()
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn every_scene_draws_in_both_appearances_on_both_platforms() {
    for (name, scene) in scenes::SCENES {
        for (dark, platform) in [
            (false, Platform::Mac),
            (true, Platform::Mac),
            (false, Platform::Linux),
            (true, Platform::Linux),
        ] {
            let mut m = scenes::fixture();
            scenes::on(&mut m, platform);
            scene(&mut m);
            let platform = scenes::only_on(name).unwrap_or(platform);
            assert_eq!(m.platform, platform, "scene {name} changed desktop");
            let mut rt = Runtime::new(
                m,
                view,
                SIZE,
                Env {
                    system_dark: dark,
                    scale: 2.0,
                },
            );
            // As `--snap` does.
            rt.poll = Some(super::poll);
            rt.frame(0.0);
            settle(&mut rt);
            let words = words(&rt);
            assert!(!words.is_empty(), "scene {name} drew nothing");
            let foreign: &[&str] = match platform {
                Platform::Mac => &["this computer", "tray", "/home/"],
                Platform::Linux => &["Mac", "menu bar", "/Users/", "brew", "inside Kamui"],
            };
            for word in foreign {
                assert!(!words.contains(word), "{platform:?} {name} says {word:?}");
            }
        }
    }
}

#[test]
fn the_connected_scene_keeps_its_check_while_the_app_polls() {
    let mut m = scenes::fixture();
    let (_, scene) = scenes::SCENES
        .iter()
        .find(|(name, _)| *name == "connected")
        .unwrap();
    scene(&mut m);
    let mut rt = runtime(m);
    rt.poll = Some(super::poll);
    settle(&mut rt);
    assert!(
        rt.state.clock > ADVANCE_BEAT,
        "polled past the beat the live tour holds for"
    );
    assert_eq!(rt.state.tour.as_ref().unwrap().step, Step::Connect);
    assert!(rt.find("connected").is_some(), "the check still shows");
}

#[test]
fn the_tour_walks_forward_and_back_and_the_vortex_turns_each_step() {
    let (m, _) = first_run();
    let mut rt = runtime(m);
    press(&mut rt, "continue");
    assert_eq!(rt.state.tour.as_ref().unwrap().step, Step::HowItWorks);
    press(&mut rt, "continue");
    assert_eq!(rt.state.tour.as_ref().unwrap().step, Step::Setup);
    press(&mut rt, "back");
    assert_eq!(rt.state.tour.as_ref().unwrap().step, Step::HowItWorks);
    press(&mut rt, "continue");
    press(&mut rt, "continue");
    let tour = rt.state.tour.as_ref().unwrap();
    assert_eq!(tour.step, Step::Connect);
    assert_eq!(
        tour.turns, 4,
        "one third of a turn per step forward, none back"
    );
}

#[test]
fn setup_waits_for_the_cli_before_continuing() {
    let (mut m, _) = first_run();
    m.executable = None;
    m.tour = Some(Tour::at(Step::Setup));
    let mut rt = runtime(m);
    press(&mut rt, "continue");
    assert_eq!(
        rt.state.tour.as_ref().unwrap().step,
        Step::Setup,
        "Continue is disabled without kamui"
    );
    assert!(rt.find("choose").is_some(), "and offers to choose it");
}

#[test]
fn connecting_in_the_tour_holds_the_check_for_a_beat_then_shows_ports() {
    let (mut m, recorder) = first_run();
    m.tour = Some(Tour::at(Step::Connect));
    let mut rt = runtime(m);
    press(&mut rt, "host-reyna");
    press(&mut rt, "connect");
    assert!(recorder.calls().contains(&"connect reyna".to_owned()));
    assert_eq!(
        rt.state.tour.as_ref().unwrap().host.as_deref(),
        Some("reyna")
    );
    assert!(
        rt.find("host-lab").is_none(),
        "the picker folds to the host it connects to"
    );

    rt.update(|m, tx| {
        m.sessions = vec![Session::new("reyna", SessionState::Connected)];
        m.clock = 10.0;
        m.connect_finished("reyna", Ok(Vec::new()), tx);
    });
    settle(&mut rt);
    assert!(rt.find("connected").is_some(), "the check shows");
    rt.update(|m, tx| {
        m.poll(10.0 + ADVANCE_BEAT / 2.0, tx);
    });
    assert_eq!(
        rt.state.tour.as_ref().unwrap().step,
        Step::Connect,
        "and holds"
    );
    rt.update(|m, tx| {
        m.poll(10.0 + ADVANCE_BEAT, tx);
    });
    settle(&mut rt);
    assert_eq!(rt.state.tour.as_ref().unwrap().step, Step::Ports);
    assert!(
        recorder.calls().iter().filter(|c| *c == "refresh").count() >= 2,
        "ports poll faster"
    );
}

#[test]
fn a_typed_destination_wins_over_the_picked_host() {
    let (mut m, recorder) = first_run();
    m.tour = Some(Tour::at(Step::Connect));
    m.tour.as_mut().unwrap().choice = Some("reyna".into());
    m.destination = TextEdit::new("nathan@192.168.1.50");
    let mut rt = runtime(m);
    press(&mut rt, "connect");
    assert!(
        recorder
            .calls()
            .contains(&"connect nathan@192.168.1.50".to_owned())
    );
}

#[test]
fn a_failure_in_the_tour_shows_on_the_page_not_in_a_dialog() {
    let (mut m, _) = first_run();
    m.tour = Some(Tour::at(Step::Connect));
    m.tour.as_mut().unwrap().choice = Some("lab".into());
    let mut rt = runtime(m);
    press(&mut rt, "connect");
    rt.update(|m, tx| {
        m.connect_finished(
            "lab",
            Err(KamuiError::CommandFailed(
                "Permission denied (publickey).".into(),
            )),
            tx,
        )
    });
    settle(&mut rt);
    assert!(rt.state.notes.is_empty());
    assert!(rt.find("failure").is_some());
    assert!(rt.find("connect").is_some(), "Try again stays");
}

#[test]
fn a_failure_outside_the_tour_is_a_message() {
    let (mut m, recorder) = fixture();
    m.connect("pi");
    let mut rt = runtime(m);
    rt.update(|m, tx| {
        m.connect_finished("pi", Err(KamuiError::CommandFailed("timed out".into())), tx)
    });
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].title, "Could not connect to pi");
    assert!(
        recorder.calls().contains(&"show".to_owned()),
        "the window comes forward"
    );
    press(&mut rt, "ok");
    assert!(rt.state.notes.is_empty());
}

#[test]
fn the_tour_answers_its_hosts_prompt_inline_and_clears_the_answer() {
    let (mut m, _) = first_run();
    m.tour = Some(Tour::at(Step::Connect));
    m.tour.as_mut().unwrap().host = Some("reyna".into());
    m.pending.insert("reyna".into());
    let written = ask(&mut m, "reyna", PromptKind::Secret);
    m.answer = TextEdit::new("open sesame");
    let mut rt = runtime(m);
    assert!(super::prompt_is_inline(&rt.state));
    assert!(rt.find("prompt").is_some() && rt.find("prompt-1-dialog").is_none());
    press(&mut rt, "accept");
    assert_eq!(
        *written.lock().unwrap(),
        "{\"answer\":\"open sesame\",\"id\":1}\n"
    );
    assert!(rt.state.prompts.is_empty());
    assert_eq!(
        rt.state.answer.text, "",
        "the answer leaves memory with the prompt"
    );
}

#[test]
fn cancel_stops_connecting_before_declining() {
    let (mut m, recorder) = fixture();
    m.pending.insert("pi".into());
    ask(&mut m, "pi", PromptKind::Secret);
    let mut rt = runtime(m);
    assert!(
        rt.find("prompt-1-dialog").is_some(),
        "outside the tour it is a dialog"
    );
    press(&mut rt, "decline");
    assert!(
        recorder
            .calls()
            .contains(&"stop-then-decline pi 1".to_owned())
    );
    assert!(
        rt.state.stopping.contains("pi"),
        "so the failure that follows is expected"
    );
    rt.update(|m, tx| {
        m.connect_finished("pi", Err(KamuiError::CommandFailed("cancelled".into())), tx)
    });
    assert!(rt.state.notes.is_empty());
}

#[test]
fn deny_answers_a_confirmation_without_stopping() {
    let (mut m, recorder) = fixture();
    m.pending.insert("pi".into());
    let written = ask(&mut m, "pi", PromptKind::Confirm);
    let mut rt = runtime(m);
    press(&mut rt, "decline");
    assert_eq!(*written.lock().unwrap(), "{\"declined\":true,\"id\":1}\n");
    assert!(!recorder.calls().iter().any(|c| c.starts_with("stop")));
}

#[test]
fn allow_answers_yes() {
    let (mut m, _) = fixture();
    let written = ask(&mut m, "pi", PromptKind::Confirm);
    let mut rt = runtime(m);
    press(&mut rt, "accept");
    assert_eq!(*written.lock().unwrap(), "{\"answer\":\"yes\",\"id\":1}\n");
}

#[test]
fn a_withdrawn_prompt_closes_and_forgets_the_typed_answer() {
    let (mut m, _) = fixture();
    ask(&mut m, "pi", PromptKind::Secret);
    m.answer = TextEdit::new("half typed");
    m.prompt_withdrawn("pi", 1);
    assert!(m.prompts.is_empty());
    assert_eq!(m.answer.text, "");
}

#[test]
fn a_connection_stopped_before_it_reached_the_controller_is_stopped_after() {
    let (mut m, recorder) = fixture();
    m.connect("pi");
    m.stop("pi");
    let mut rt = runtime(m);
    rt.update(|m, tx| m.connect_finished("pi", Ok(Vec::new()), tx));
    assert_eq!(
        recorder.calls().iter().filter(|c| *c == "stop pi").count(),
        2
    );
    assert!(rt.state.notes.is_empty());
}

#[test]
fn warnings_after_connecting_are_shown() {
    let (mut m, _) = fixture();
    m.connect("pi");
    let mut rt = runtime(m);
    rt.update(|m, tx| {
        m.connect_finished(
            "pi",
            Ok(vec![
                "WARNING: SSH agent forwarding is enabled for pi".into(),
            ]),
            tx,
        )
    });
    assert_eq!(rt.state.notes[0].title, "Connected to pi");
    assert_eq!(
        rt.state.notes[0].detail, "WARNING: SSH agent forwarding is enabled for pi",
        "the window keeps kamui's marker"
    );
}

/// The fixture with the window closed, where toasts show.
fn toasting() -> (Model, Rc<Recorder>) {
    let (m, recorder) = fixture();
    recorder.toasts.set(true);
    (m, recorder)
}

fn shown(recorder: &Recorder) -> bool {
    recorder.calls().contains(&"show".to_owned())
}

#[test]
fn connecting_from_the_menu_reports_in_a_toast_not_the_window() {
    let (m, recorder) = toasting();
    let mut rt = runtime(m);
    rt.update(|m, tx| menu::pick(m, Action::Connect("pi".into()), tx));
    assert!(recorder.calls().contains(&"connect pi".to_owned()));
    rt.update(|m, tx| m.connect_finished("pi", Ok(Vec::new()), tx));
    assert!(
        recorder
            .calls()
            .contains(&"toast Connected Connected to pi (pi)".to_owned())
    );
    assert!(!shown(&recorder));
    assert!(rt.state.notes.is_empty());
}

#[test]
fn warnings_after_connecting_from_the_menu_are_a_toast() {
    let (mut m, recorder) = toasting();
    m.connect("pi");
    let mut rt = runtime(m);
    rt.update(|m, tx| {
        m.connect_finished(
            "pi",
            Ok(vec![
                "WARNING: SSH agent forwarding is enabled for pi".into(),
            ]),
            tx,
        )
    });
    assert!(
        recorder
            .calls()
            .contains(&"toast Warning Connected to pi (pi)".to_owned())
    );
    assert!(!shown(&recorder));
    assert!(rt.state.notes.is_empty());
}

#[test]
fn a_failure_with_the_window_closed_is_a_toast() {
    let (mut m, recorder) = toasting();
    m.connect("pi");
    let mut rt = runtime(m);
    rt.update(|m, tx| {
        m.connect_finished("pi", Err(KamuiError::CommandFailed("timed out".into())), tx)
    });
    assert!(
        recorder
            .calls()
            .contains(&"toast Failed Could not connect to pi (pi)".to_owned())
    );
    assert!(!shown(&recorder));
    assert!(rt.state.notes.is_empty());
}

#[test]
fn with_the_window_in_front_messages_stay_in_it() {
    let (mut m, recorder) = toasting();
    recorder.in_front.set(true);
    m.connect("pi");
    m.connect("lab");
    let mut rt = runtime(m);
    rt.update(|m, tx| m.connect_finished("pi", Ok(Vec::new()), tx));
    rt.update(|m, tx| {
        m.connect_finished(
            "lab",
            Err(KamuiError::CommandFailed("timed out".into())),
            tx,
        )
    });
    assert!(!recorder.calls().iter().any(|c| c.starts_with("toast")));
    assert_eq!(rt.state.notes.len(), 1);
    assert_eq!(rt.state.notes[0].title, "Could not connect to lab");
}

fn a_toast(destination: &str, tone: Tone) -> Toast {
    Toast {
        title: format!("About {destination}"),
        detail: "In full".into(),
        destination: Some(destination.into()),
        tone,
    }
}

#[test]
fn clicking_a_toast_opens_its_session() {
    let (mut m, recorder) = toasting();
    m.page = Page::Settings;
    m.toast_clicked(vec![a_toast("lab", Tone::Connected)]);
    assert_eq!(m.page, Page::Session("lab".into()));
    assert!(shown(&recorder));
    assert!(m.notes.is_empty(), "the page says it connected");
}

#[test]
fn clicking_a_warning_or_failure_toast_shows_it_in_full() {
    let (mut m, recorder) = toasting();
    m.page = Page::Settings;
    m.toast_clicked(vec![a_toast("lab", Tone::Warning)]);
    assert_eq!(m.page, Page::Session("lab".into()));
    assert_eq!(m.notes[0].title, "About lab");
    m.dismiss_note();
    // A host that never connected has no page; only the dialog has the error.
    m.page = Page::Settings;
    m.toast_clicked(vec![a_toast("gitlab.com", Tone::Failed)]);
    assert_eq!(m.page, Page::Settings);
    assert_eq!(m.notes[0].title, "About gitlab.com");
    assert_eq!(m.notes[0].detail, "In full");
    assert!(shown(&recorder));
}

#[test]
fn clicking_shows_the_toasts_still_waiting_in_full() {
    let (mut m, _) = toasting();
    m.toast_clicked(vec![
        a_toast("lab", Tone::Failed),
        a_toast("pi", Tone::Connected),
        a_toast("gitlab.com", Tone::Failed),
    ]);
    let titles: Vec<&str> = m.notes.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(titles, ["About lab", "About gitlab.com"]);
}

/// A host that connected but isn't a session yet, its toast clicked, and a
/// refresh that reports it.
fn clicked_before_known() -> (Model, Snapshot) {
    let (mut m, _) = toasting();
    m.page = Page::Settings;
    m.connect("new");
    m.connect_finished("new", Ok(Vec::new()), &mut rune::Tx::default());
    m.toast_clicked(vec![a_toast("new", Tone::Connected)]);
    let old = m.sessions.clone();
    let mut new = old[0].clone();
    new.destination = "new".into();
    let fresh = Snapshot {
        sessions: Some([old, vec![new]].concat()),
        problem: None,
        executable: m.executable.clone(),
        hosts: m.hosts.clone(),
        launches_at_login: true,
    };
    (m, fresh)
}

/// A refresh that started before the host connected.
fn older(m: &Model, fresh: &Snapshot) -> Snapshot {
    Snapshot {
        sessions: Some(m.sessions.clone()),
        ..fresh.clone()
    }
}

#[test]
fn clicking_a_toast_before_its_session_is_known_opens_its_page() {
    let (mut m, fresh) = clicked_before_known();
    assert_eq!(m.page, Page::Session("new".into()));
    m.apply(fresh);
    assert_eq!(m.page, Page::Session("new".into()));
    assert!(m.opening.is_none(), "the session is known now");
}

#[test]
fn an_older_refresh_keeps_the_new_sessions_page() {
    let (mut m, fresh) = clicked_before_known();
    // It also lacks a session that has since gone, which is no reason to
    // leave the page either.
    let mut stale = older(&m, &fresh);
    stale.sessions.as_mut().unwrap().remove(0);
    m.apply(stale);
    assert_eq!(m.page, Page::Session("new".into()));
    m.apply(fresh);
    assert_eq!(m.page, Page::Session("new".into()));
}

#[test]
fn going_elsewhere_ends_the_wait() {
    let (mut m, fresh) = clicked_before_known();
    m.page = Page::Settings;
    m.apply(older(&m, &fresh));
    assert!(m.opening.is_none());
    assert_eq!(m.page, Page::Settings);
}

#[test]
fn closing_the_window_ends_the_wait() {
    let (mut m, fresh) = clicked_before_known();
    m.window_closed();
    m.apply(older(&m, &fresh));
    assert_ne!(m.page, Page::Session("new".into()));
}

#[test]
fn stopping_the_new_session_ends_the_wait() {
    for stop_all in [false, true] {
        let (mut m, fresh) = clicked_before_known();
        if stop_all {
            m.stop_all();
        } else {
            m.stop("new");
        }
        m.apply(older(&m, &fresh));
        assert_ne!(m.page, Page::Session("new".into()), "stop_all: {stop_all}");
    }
}

#[test]
fn a_session_that_never_appears_leaves_its_page() {
    let (mut m, fresh) = clicked_before_known();
    let stale = older(&m, &fresh);
    let unanswered = Snapshot {
        sessions: None,
        ..stale.clone()
    };
    m.apply(unanswered);
    for _ in 0..3 {
        m.apply(stale.clone());
        assert_eq!(m.page, Page::Session("new".into()), "it waits a while");
    }
    m.apply(stale);
    assert_ne!(m.page, Page::Session("new".into()));
}

#[test]
fn a_connection_during_setup_reports_in_the_window_not_a_toast() {
    let (mut m, recorder) = first_run();
    recorder.toasts.set(true);
    m.tour = Some(Tour::at(Step::Connect));
    m.connect("lab");
    let mut rt = runtime(m);
    rt.update(|m, tx| {
        m.connect_finished(
            "lab",
            Ok(vec![
                "WARNING: SSH agent forwarding is enabled for lab".into(),
            ]),
            tx,
        )
    });
    assert!(!recorder.calls().iter().any(|c| c.starts_with("toast")));
    assert_eq!(rt.state.notes[0].title, "Connected to lab");
}

#[test]
fn other_errors_with_the_window_closed_are_toasts() {
    let (mut m, recorder) = toasting();
    m.stop("pi");
    let id = m.stop_serial;
    m.stop_finished(id, Err(KamuiError::CommandFailed("no session pi".into())));
    assert!(
        recorder
            .calls()
            .contains(&"toast Failed Kamui ()".to_owned())
    );
    assert!(!shown(&recorder));
    assert!(m.notes.is_empty());
}

#[test]
fn without_a_toast_messages_open_the_window() {
    let (mut m, recorder) = fixture();
    m.connect("pi");
    let mut rt = runtime(m);
    rt.update(|m, tx| {
        m.connect_finished("pi", Err(KamuiError::CommandFailed("timed out".into())), tx)
    });
    assert!(shown(&recorder));
    assert_eq!(rt.state.notes[0].title, "Could not connect to pi");
}

/// A toast in its own runtime, with what it asked of the host.
fn toast_runtime(scene: usize) -> (Runtime<ToastState>, Rc<RefCell<Vec<String>>>) {
    let host = Rc::new(RefCell::new(Vec::new()));
    let mut s = ToastState::default();
    (toast::SCENES[scene].1)(&mut s);
    let dismissed = host.clone();
    s.on_dismiss = Some(Box::new(move || {
        dismissed.borrow_mut().push("dismiss".into())
    }));
    let opened = host.clone();
    s.on_open = Some(Box::new(move |toasts: Vec<Toast>| {
        let destinations: Vec<String> = toasts
            .into_iter()
            .map(|t| t.destination.unwrap_or_default())
            .collect();
        opened
            .borrow_mut()
            .push(format!("open {}", destinations.join(" ")))
    }));
    let mut rt = Runtime::new(
        s,
        toast::view,
        toast::SIZE,
        Env {
            system_dark: false,
            scale: 2.0,
        },
    );
    rt.frame(0.0);
    (rt, host)
}

#[test]
fn a_toast_goes_on_its_own() {
    let (mut rt, host) = toast_runtime(0);
    let mut tx = rune::Tx::default();
    assert!(
        !toast::poll(&mut rt.state, 10.0, &mut tx),
        "the countdown starts"
    );
    assert!(!toast::poll(&mut rt.state, 12.0, &mut tx));
    assert!(host.borrow().is_empty());
    assert!(toast::poll(&mut rt.state, 14.0, &mut tx));
    assert_eq!(*host.borrow(), ["dismiss"]);
    assert!(!rt.state.showing);
}

#[test]
fn a_new_toast_replaces_a_connected_one_with_its_own_countdown() {
    let (mut rt, host) = toast_runtime(0);
    let mut tx = rune::Tx::default();
    toast::poll(&mut rt.state, 10.0, &mut tx);
    (toast::SCENES[2].1)(&mut rt.state);
    toast::poll(&mut rt.state, 13.0, &mut tx);
    assert!(
        !toast::poll(&mut rt.state, 15.0, &mut tx),
        "an error stays longer"
    );
    assert!(host.borrow().is_empty());
    assert!(toast::poll(&mut rt.state, 21.0, &mut tx));
    assert_eq!(*host.borrow(), ["dismiss"]);
}

#[test]
fn a_later_toast_waits_for_an_error_to_be_seen_then_goes_on_its_own() {
    let (mut rt, host) = toast_runtime(2);
    rt.poll = Some(toast::poll);
    let showing = |rt: &Runtime<ToastState>| {
        rt.state
            .toast
            .as_ref()
            .filter(|_| rt.state.showing)
            .and_then(|t| t.destination.clone())
    };
    rt.frame(0.5);
    rt.update(|s, _| (toast::SCENES[0].1)(s));
    assert_eq!(showing(&rt).as_deref(), Some("pi"), "the error stays");
    // Only Rune's frames drive the countdowns from here.
    let mut seen = Vec::new();
    for _ in 0..60 {
        rt.frame(0.5);
        if let Some(d) = showing(&rt) {
            // A shell sleeps until a wake, so a toast without one stays.
            assert!(rt.wake_deadline().is_some(), "{d} has a countdown");
            if seen.last() != Some(&d) {
                seen.push(d);
            }
        }
    }
    assert_eq!(seen, ["pi", "reyna"]);
    assert!(!rt.state.showing, "the waiting toast went too");
    assert_eq!(*host.borrow(), ["dismiss"]);
}

#[test]
fn toasts_keep_their_order_and_a_repeat_is_dropped() {
    let (mut rt, _) = toast_runtime(2);
    let failed = |d: &str| a_toast(d, Tone::Failed);
    rt.state.show(a_toast("reyna", Tone::Connected));
    rt.state.show(failed("lab"));
    rt.state.show(failed("lab"));
    rt.state.dismiss();
    assert_eq!(
        rt.state.toast.as_ref().unwrap().destination.as_deref(),
        Some("reyna")
    );
    // A connected toast on screen gives way, but not ahead of one waiting.
    rt.state.show(failed("gitlab.com"));
    let mut order = Vec::new();
    while rt.state.showing {
        order.push(rt.state.toast.clone().unwrap().destination.unwrap());
        rt.state.dismiss();
    }
    assert_eq!(order, ["reyna", "lab", "gitlab.com"]);
}

#[test]
fn a_warning_toast_drops_kamuis_marker() {
    let warning = Toast {
        detail: "WARNING: one\nWARNING: two".into(),
        ..a_toast("pi", Tone::Warning)
    };
    assert_eq!(warning.shown_detail(), "one\ntwo");
    let failed = Toast {
        detail: "WARNING: as kamui said it".into(),
        ..a_toast("pi", Tone::Failed)
    };
    assert_eq!(failed.shown_detail(), "WARNING: as kamui said it");
}

#[test]
fn clicking_the_toast_opens_its_session_and_dismisses_it() {
    let (mut rt, host) = toast_runtime(2);
    (toast::SCENES[1].1)(&mut rt.state);
    press_toast(&mut rt);
    assert_eq!(*host.borrow(), ["dismiss", "open pi reyna"]);
    assert!(!rt.state.showing);
}

#[test]
fn a_press_on_a_toast_that_was_replaced_opens_nothing() {
    let (mut rt, host) = toast_runtime(0);
    let (x, y) = rt.find(&rt.state.key()).expect("the card");
    rt.pointer_down(x, y);
    rt.update(|s, _| (toast::SCENES[2].1)(s));
    rt.frame(1.0 / 60.0);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert!(host.borrow().is_empty());
    assert!(rt.state.showing);
}

fn press_toast(rt: &mut Runtime<ToastState>) {
    let (x, y) = rt.find(&rt.state.key()).expect("the card");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}

#[test]
fn a_tailscale_link_opens_and_any_other_waits_for_a_yes() {
    let (m, recorder) = fixture();
    let mut rt = runtime(m);
    rt.update(|m, tx| {
        m.sign_in_requested(
            "lab",
            url::Url::parse("https://login.tailscale.com/a/x").unwrap(),
            tx,
        )
    });
    assert!(rt.state.sign_ins.is_empty());
    rt.update(|m, tx| {
        m.sign_in_requested(
            "lab",
            url::Url::parse("https://headscale.example.com/a/x").unwrap(),
            tx,
        )
    });
    settle(&mut rt);
    assert!(!rt.state.sign_ins.is_empty());
    assert!(recorder.calls().contains(&"show".to_owned()));
    press(&mut rt, "cancel");
    assert!(rt.state.sign_ins.is_empty());
}

#[test]
fn skipping_setup_remembers_it() {
    let (m, recorder) = first_run();
    let mut rt = runtime(m);
    press(&mut rt, "skip");
    assert!(rt.state.tour.is_none());
    assert!(recorder.calls().contains(&"onboarded true".to_owned()));
}

#[test]
fn done_ends_on_the_session_the_tour_connected() {
    let (mut m, recorder) = first_run();
    m.sessions = vec![Session::new("reyna", SessionState::Connected)];
    let mut tour = Tour::at(Step::Done);
    tour.host = Some("reyna".into());
    m.tour = Some(tour);
    let mut rt = runtime(m);
    press(&mut rt, "open");
    assert!(rt.state.tour.is_none());
    assert_eq!(rt.state.page, Page::Session("reyna".into()));
    assert!(recorder.calls().contains(&"onboarded true".to_owned()));
}

#[test]
fn run_setup_again_starts_from_welcome() {
    let (mut m, recorder) = fixture();
    m.page = Page::Settings;
    let mut rt = runtime(m);
    press(&mut rt, "restart");
    assert_eq!(rt.state.tour.as_ref().map(|t| t.step), Some(Step::Welcome));
    assert!(recorder.calls().contains(&"onboarded false".to_owned()));
}

#[test]
fn the_sidebar_switches_pages() {
    let (m, _) = fixture();
    let mut rt = runtime(m);
    press(&mut rt, "session-lab");
    assert_eq!(rt.state.page, Page::Session("lab".into()));
    assert!(
        rt.find("reconnect").is_some(),
        "a session that needs authentication offers Reconnect"
    );
    press(&mut rt, "nav-settings");
    assert_eq!(rt.state.page, Page::Settings);
    press(&mut rt, "nav-connect");
    assert_eq!(rt.state.page, Page::Connect);
}

#[test]
fn the_connect_page_connects_and_shows_the_session() {
    let (mut m, recorder) = fixture();
    m.page = Page::Connect;
    m.destination = TextEdit::new("  work-box ");
    let mut rt = runtime(m);
    press(&mut rt, "connect");
    assert!(recorder.calls().contains(&"connect work-box".to_owned()));
    assert_eq!(rt.state.page, Page::Session("work-box".into()));
    assert_eq!(rt.state.destination.text, "");
}

// Recent destinations.

fn connected(rt: &mut Runtime<Model>, destination: &str) {
    rt.update(|m, _| {
        m.connect(destination);
    });
    rt.update(|m, tx| m.connect_finished(destination, Ok(Vec::new()), tx));
}

#[test]
fn destinations_outside_ssh_config_are_remembered_most_recent_first() {
    let (m, recorder) = fixture();
    let mut rt = runtime(m);
    connected(&mut rt, "nathan@192.168.1.50");
    connected(&mut rt, "dev@build.example.com");
    connected(&mut rt, "pi");
    connected(&mut rt, "nathan@192.168.1.50");
    assert_eq!(
        rt.state.recents,
        ["nathan@192.168.1.50", "dev@build.example.com"],
        "a host from ~/.ssh/config is listed there already, and a repeat moves to the front"
    );
    assert_eq!(
        recorder
            .calls()
            .iter()
            .rfind(|c| c.starts_with("recents"))
            .unwrap(),
        "recents nathan@192.168.1.50 dev@build.example.com"
    );
}

#[test]
fn a_failed_destination_is_not_remembered() {
    let (m, _) = fixture();
    let mut rt = runtime(m);
    rt.update(|m, _| {
        m.connect("typo@nowhere");
    });
    rt.update(|m, tx| {
        m.connect_finished(
            "typo@nowhere",
            Err(KamuiError::CommandFailed("timed out".into())),
            tx,
        )
    });
    assert!(rt.state.recents.is_empty());
}

#[test]
fn the_recent_list_keeps_the_newest_few() {
    let (m, _) = fixture();
    let mut rt = runtime(m);
    for i in 0..RECENT_LIMIT + 3 {
        connected(&mut rt, &format!("user@10.0.0.{i}"));
    }
    assert_eq!(rt.state.recents.len(), RECENT_LIMIT);
    assert_eq!(
        rt.state.recents[0],
        format!("user@10.0.0.{}", RECENT_LIMIT + 2)
    );
}

#[test]
fn a_recent_destination_added_to_ssh_config_is_listed_once() {
    let (mut m, _) = fixture();
    m.recents = vec!["nathan@192.168.1.50".into(), "lab".into()];
    assert_eq!(m.recent_destinations(), ["nathan@192.168.1.50"]);
}

#[test]
fn the_menu_offers_recent_destinations_and_clears_them() {
    let (mut m, recorder) = fixture();
    m.recents = vec!["nathan@192.168.1.50".into()];
    let items = menu::items(&m);
    let connect = submenu(&items, "Connect");
    assert_eq!(
        titles(connect),
        [
            "Recent",
            "nathan@192.168.1.50",
            "From ~/.ssh/config",
            "reyna",
            "lab",
            "work-box",
            "pi",
            "Other Destination…",
            "Clear Recent Destinations"
        ]
    );
    let mut rt = runtime(m);
    rt.update(|m, tx| menu::pick(m, Action::Connect("nathan@192.168.1.50".into()), tx));
    assert!(
        recorder
            .calls()
            .contains(&"connect nathan@192.168.1.50".to_owned())
    );
    rt.update(|m, tx| menu::pick(m, Action::ClearRecents, tx));
    assert!(rt.state.recents.is_empty());
    assert!(recorder.calls().contains(&"recents ".to_owned()));
    let items = menu::items(&rt.state);
    assert!(!titles(submenu(&items, "Connect")).contains(&"Recent".to_owned()));
}

#[test]
fn the_connect_page_lists_recent_destinations() {
    let (mut m, recorder) = fixture();
    m.page = Page::Connect;
    m.recents = vec!["nathan@192.168.1.50".into()];
    let mut rt = runtime(m);
    settle(&mut rt);
    press(&mut rt, "recent-nathan@192.168.1.50/action");
    assert!(
        recorder
            .calls()
            .contains(&"connect nathan@192.168.1.50".to_owned()),
        "{:?}",
        recorder.calls()
    );
    assert_eq!(rt.state.page, Page::Session("nathan@192.168.1.50".into()));
}

#[test]
fn setup_offers_recent_destinations() {
    let (mut m, recorder) = first_run();
    m.recents = vec!["nathan@192.168.1.50".into()];
    m.tour = Some(Tour::at(Step::Connect));
    let mut rt = runtime(m);
    press(&mut rt, "host-nathan@192.168.1.50");
    press(&mut rt, "connect");
    assert!(
        recorder
            .calls()
            .contains(&"connect nathan@192.168.1.50".to_owned())
    );
}

#[test]
fn an_option_like_destination_is_refused_before_kamui_runs() {
    let (mut m, recorder) = fixture();
    assert_eq!(m.connect("-oProxyCommand=evil"), None);
    assert!(!recorder.calls().iter().any(|c| c.starts_with("connect")));
    assert_eq!(m.notes.len(), 1);
}

#[test]
fn refreshes_report_only_changes_and_leave_a_vanished_session() {
    let (mut m, _) = fixture();
    let same = Snapshot {
        sessions: Some(m.sessions.clone()),
        problem: None,
        executable: m.executable.clone(),
        hosts: m.hosts.clone(),
        launches_at_login: true,
    };
    assert!(
        !m.apply_if_changed(same.clone()),
        "an idle poll redraws nothing"
    );
    let gone = Snapshot {
        sessions: Some(vec![m.sessions[1].clone()]),
        ..same.clone()
    };
    assert!(m.apply_if_changed(gone));
    assert_eq!(
        m.page,
        Page::Session("lab".into()),
        "the page leaves reyna once it is gone"
    );
    let failed = Snapshot {
        sessions: None,
        problem: Some("kamui returned status this app could not read".into()),
        ..same
    };
    assert!(m.apply_if_changed(failed));
    assert_eq!(
        m.sessions.len(),
        1,
        "a failed status keeps the last sessions"
    );
}

#[test]
fn the_window_opens_on_the_first_session_once_known() {
    let (mut m, _) = scenes::recorded();
    assert_eq!(m.page, Page::Connect);
    m.apply(Snapshot {
        sessions: Some(vec![Session::new("reyna", SessionState::Connected)]),
        ..Snapshot::default()
    });
    assert_eq!(m.page, Page::Session("reyna".into()));
}

// The menu.

fn titles(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Action { title, .. } | Item::Label(title) | Item::Submenu { title, .. } => {
                Some(title.clone())
            }
            Item::Separator => None,
        })
        .collect()
}

fn submenu<'a>(items: &'a [Item], title: &str) -> &'a [Item] {
    items
        .iter()
        .find_map(|item| match item {
            Item::Submenu {
                title: t, items, ..
            } if t == title => Some(items.as_slice()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no submenu {title}"))
}

#[test]
fn the_menu_lists_sessions_ports_and_actions() {
    let (m, _) = fixture();
    let items = menu::items(&m);
    assert_eq!(
        titles(&items),
        [
            "reyna — Connected",
            "lab — Authentication required",
            "Connect",
            "Stop All Sessions",
            "Open Kamui…",
            "Settings…",
            "Open at Login",
            "Quit Kamui"
        ]
    );
    let reyna = submenu(&items, "reyna — Connected");
    assert!(reyna.contains(&Item::Action {
        title: "localhost:3000".into(),
        action: Action::OpenPort(3000),
        enabled: true,
        checked: false,
        key: None
    }));
    assert!(titles(reyna).contains(&"Ports Held Elsewhere".to_owned()));
    let lab = submenu(&items, "lab — Authentication required");
    assert_eq!(titles(lab)[0], "Reconnect");
    let connect = submenu(&items, "Connect");
    let enabled: Vec<(String, bool)> = connect
        .iter()
        .filter_map(|i| match i {
            Item::Action { title, enabled, .. } => Some((title.clone(), *enabled)),
            _ => None,
        })
        .collect();
    assert_eq!(
        enabled[0],
        ("reyna".to_owned(), false),
        "a connected host can't be connected again"
    );
    assert_eq!(enabled[1], ("lab".to_owned(), true));
    assert_eq!(enabled.last().unwrap().0, "Other Destination…");
    assert!(items.contains(&Item::Action {
        title: "Open at Login".into(),
        action: Action::ToggleLogin,
        enabled: true,
        checked: true,
        key: None
    }));
}

#[test]
fn the_menu_says_when_nothing_runs_and_leads_with_a_waiting_prompt() {
    let (mut m, _) = fixture();
    m.sessions.clear();
    assert_eq!(titles(&menu::items(&m))[0], "No Active Sessions");
    assert_eq!(menu::indicator(&m), Indicator::Idle);
    m.pending.insert("pi".into());
    m.notices
        .insert("pi".into(), "Confirm user presence for key".into());
    assert_eq!(menu::indicator(&m), Indicator::Connecting);
    ask(&mut m, "pi", PromptKind::Secret);
    let items = menu::items(&m);
    assert_eq!(titles(&items)[0], "Answer pi's SSH Prompt…");
    assert!(titles(&items).contains(&"pi — Confirm user presence for key".to_owned()));
    assert_eq!(menu::indicator(&m), Indicator::Attention);
}

#[test]
fn menu_picks_change_the_model() {
    let (m, recorder) = fixture();
    let mut rt = runtime(m);
    rt.update(|m, tx| menu::pick(m, Action::ShowSession("lab".into()), tx));
    assert_eq!(rt.state.page, Page::Session("lab".into()));
    rt.update(|m, tx| menu::pick(m, Action::Connect("lab".into()), tx));
    rt.update(|m, tx| menu::pick(m, Action::Stop("reyna".into()), tx));
    rt.update(|m, tx| menu::pick(m, Action::ToggleLogin, tx));
    rt.update(|m, tx| menu::pick(m, Action::Settings, tx));
    rt.update(|m, tx| menu::pick(m, Action::Quit, tx));
    assert_eq!(rt.state.page, Page::Settings);
    assert!(!rt.state.launches_at_login);
    let calls = recorder.calls();
    for call in ["connect lab", "stop reyna", "login false", "quit"] {
        assert!(calls.contains(&call.to_owned()), "{call} in {calls:?}");
    }
}

#[test]
fn pending_prompts_are_kept_in_order() {
    let (mut m, _) = fixture();
    ask(&mut m, "pi", PromptKind::Secret);
    let (second, _) = responder(2);
    m.prompt_arrived(
        "lab",
        SshPrompt {
            id: 2,
            kind: PromptKind::Confirm,
            text: "Allow?".into(),
        },
        second,
    );
    let front: Option<&PendingPrompt> = m.front_prompt();
    assert_eq!(front.map(|p| p.destination.as_str()), Some("pi"));
    let serial = m.front_prompt().unwrap().serial;
    m.answer_prompt(serial);
    assert_eq!(
        m.front_prompt().map(|p| p.destination.as_str()),
        Some("lab")
    );
}

#[test]
fn many_ports_scroll_inside_the_tour_and_keep_continue_in_the_window() {
    let mut m = scenes::fixture();
    let (_, scene) = scenes::SCENES
        .iter()
        .find(|(name, _)| *name == "ports-many")
        .unwrap();
    scene(&mut m);
    let mut rt = runtime(m);
    settle(&mut rt);
    for key in ["title", "continue"] {
        let (rect, _) = rt.presented(key).unwrap_or_else(|| panic!("no {key}"));
        assert!(
            rect[1] >= 0.0 && rect[1] + rect[3] <= SIZE.1,
            "{key} at {rect:?} is outside the window"
        );
    }
}

#[test]
fn a_host_that_is_already_connected_goes_straight_to_its_ports() {
    let (mut m, recorder) = first_run();
    m.sessions = vec![Session::new("reyna", SessionState::Connected)];
    m.tour = Some(Tour::at(Step::Connect));
    m.tour.as_mut().unwrap().choice = Some("reyna".into());
    let mut rt = runtime(m);
    press(&mut rt, "connect");
    assert_eq!(rt.state.tour.as_ref().unwrap().step, Step::Ports);
    assert!(
        !recorder.calls().iter().any(|c| c.starts_with("connect")),
        "kamui isn't asked to connect again"
    );
}

#[test]
fn a_press_that_began_on_a_withdrawn_prompt_does_not_answer_the_next() {
    let (mut m, _) = fixture();
    let first = ask(&mut m, "pi", PromptKind::Confirm);
    let mut rt = runtime(m);
    settle(&mut rt);
    let (x, y) = rt.find("accept").unwrap();
    rt.pointer_down(x, y);
    let (second, written) = responder(1);
    rt.update(move |m, _| {
        m.prompt_withdrawn("pi", 1);
        m.prompt_arrived(
            "lab",
            SshPrompt {
                id: 1,
                kind: PromptKind::Confirm,
                text: "Allow?".into(),
            },
            second,
        );
    });
    rt.frame(1.0 / 60.0);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(*first.lock().unwrap(), "");
    assert_eq!(
        *written.lock().unwrap(),
        "",
        "lab's prompt was never shown under the press"
    );
    assert_eq!(
        rt.state.front_prompt().map(|p| p.destination.as_str()),
        Some("lab")
    );
    let stale = rt.state.front_prompt().unwrap().serial - 1;
    rt.state.answer_prompt(stale);
    assert_eq!(
        *written.lock().unwrap(),
        "",
        "an answer for an old serial is ignored"
    );
}

#[test]
fn first_run_setup_waits_for_a_status_that_answered() {
    let (mut m, _) = scenes::recorded();
    m.problem = Some("the running Kamui controller belongs to a different kamui build".into());
    assert!(!m.decide_first_run(false, false));
    assert!(
        m.tour.is_none(),
        "a failed status says nothing about running sessions"
    );
    assert!(!m.first_run_decided, "so the next refresh decides");

    m.sessions = vec![Session::new("reyna", SessionState::Connected)];
    assert!(
        m.decide_first_run(false, true),
        "sessions already run: remember setup as done"
    );
    assert!(m.tour.is_none());

    let (mut fresh, recorder) = scenes::recorded();
    assert!(!fresh.decide_first_run(false, true));
    assert!(fresh.tour.is_some());
    assert!(recorder.calls().contains(&"show".to_owned()));
    fresh.tour = None;
    assert!(
        !fresh.decide_first_run(false, true),
        "it decides once per launch"
    );
    assert!(fresh.tour.is_none());

    let (mut done, _) = scenes::recorded();
    assert!(!done.decide_first_run(true, true));
    assert!(done.tour.is_none());
}

#[test]
fn the_tour_shows_what_is_wrong_with_kamui() {
    let (mut m, _) = first_run();
    m.problem = Some("The kamui controller running now is from another build.".into());
    let rt = runtime(m);
    assert!(rt.find("problem").is_some());
}

fn connects(recorder: &Recorder, destination: &str) -> usize {
    recorder
        .calls()
        .iter()
        .filter(|c| **c == format!("connect {destination}"))
        .count()
}

/// Stop is pressed while `pi` connects; the connection then reaches the
/// controller, so a cleanup stop follows. Returns the ids of the user's stop
/// and the cleanup stop.
fn stopped_while_connecting() -> (Runtime<Model>, Rc<Recorder>, u64, u64) {
    let (mut m, recorder) = fixture();
    m.connect("pi");
    m.stop("pi");
    let user = m.stop_serial;
    let mut rt = runtime(m);
    rt.update(|m, tx| m.connect_finished("pi", Ok(Vec::new()), tx));
    let cleanup = rt.state.cleanup["pi"];
    assert_ne!(user, cleanup);
    (rt, recorder, user, cleanup)
}

#[test]
fn a_stopped_connection_stays_busy_until_every_stop_for_it_reports() {
    // The user's stop reports first, then the cleanup stop.
    let (mut rt, recorder, user, cleanup) = stopped_while_connecting();
    assert!(rt.state.is_busy("pi"));
    rt.state
        .stop_finished(user, Err(KamuiError::CommandFailed("no session pi".into())));
    assert!(
        rt.state.is_busy("pi"),
        "the cleanup stop is still on its way"
    );
    assert!(
        rt.state.notes.is_empty(),
        "the early stop had nothing to stop"
    );
    rt.state.connect("pi");
    assert_eq!(
        connects(&recorder, "pi"),
        1,
        "no new attempt for the cleanup stop to end"
    );
    rt.state.stop_finished(cleanup, Ok(()));
    assert!(!rt.state.is_busy("pi"));
    rt.state.connect("pi");
    assert_eq!(connects(&recorder, "pi"), 2);

    // The cleanup stop reports first, then the user's.
    let (mut rt, recorder, user, cleanup) = stopped_while_connecting();
    rt.state.stop_finished(cleanup, Ok(()));
    assert!(
        rt.state.is_busy("pi"),
        "the user's stop is still on its way"
    );
    rt.state.connect("pi");
    assert_eq!(connects(&recorder, "pi"), 1);
    rt.state.stop_finished(user, Ok(()));
    assert!(!rt.state.is_busy("pi"));
}

#[test]
fn a_failed_cleanup_stop_is_reported() {
    // The user's stop came too early to find the session, then the cleanup
    // stop failed too: the session the user stopped is still running.
    let (mut rt, _, user, cleanup) = stopped_while_connecting();
    rt.state.stop_finished(
        user,
        Err(KamuiError::CommandFailed("no Kamui session for pi".into())),
    );
    rt.state.stop_finished(
        cleanup,
        Err(KamuiError::CommandFailed("controller unavailable".into())),
    );
    assert_eq!(rt.state.notes.len(), 1);
}

#[test]
fn stopping_again_during_cleanup_leaves_the_next_connection_alone() {
    for again in ["stop", "stop-all"] {
        let (mut rt, recorder, user, cleanup) = stopped_while_connecting();
        match again {
            "stop" => rt.state.stop("pi"),
            _ => rt.state.stop_all(),
        }
        let repeat = rt.state.stop_serial;
        for id in [user, cleanup, repeat] {
            rt.state.stop_finished(id, Ok(()));
        }
        assert!(
            rt.state.stopping.is_empty(),
            "{again}: nothing is left marked stopping"
        );
        rt.state.connect("pi");
        let stops_before = recorder.calls().iter().filter(|c| *c == "stop pi").count();
        rt.update(|m, tx| m.connect_finished("pi", Ok(Vec::new()), tx));
        let stops_after = recorder.calls().iter().filter(|c| *c == "stop pi").count();
        assert_eq!(
            stops_before, stops_after,
            "{again}: the new session isn't stopped"
        );
        assert!(!rt.state.pending.contains("pi"));
    }
}

#[test]
fn stop_all_holds_every_connection_until_it_reports() {
    let (mut m, recorder) = fixture();
    m.stop_all();
    let id = m.stop_serial;
    assert_eq!(m.connect("pi"), None);
    assert_eq!(connects(&recorder, "pi"), 0);
    m.stop_finished(id, Ok(()));
    assert_eq!(m.connect("pi"), Some("pi".into()));
}

#[test]
fn a_sign_in_click_that_began_on_a_link_that_left_does_not_open_the_next() {
    let (mut m, _) = fixture();
    m.connect("lab");
    m.connect("pi");
    let mut rt = runtime(m);
    let (lab, pi) = (
        url::Url::parse("https://headscale.example.com/a/lab").unwrap(),
        url::Url::parse("https://headscale.example.com/a/pi").unwrap(),
    );
    rt.update(move |m, tx| m.sign_in_requested("lab", lab, tx));
    rt.update(move |m, tx| m.sign_in_requested("pi", pi, tx));
    settle(&mut rt);
    let (x, y) = rt.find("open").unwrap();
    rt.pointer_down(x, y);
    rt.update(|m, tx| {
        m.connect_finished(
            "lab",
            Err(KamuiError::CommandFailed("timed out".into())),
            tx,
        )
    });
    rt.frame(1.0 / 60.0);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(
        rt.state.sign_ins.len(),
        1,
        "pi's link still waits for its own yes"
    );
    assert!(rt.state.sign_ins[0].url.path().ends_with("/pi"));
}

#[test]
fn sign_in_links_queue_and_leave_with_their_connection() {
    let (mut m, _) = fixture();
    m.connect("lab");
    m.connect("pi");
    let mut rt = runtime(m);
    let lab = url::Url::parse("https://headscale.example.com/a/lab").unwrap();
    let pi = url::Url::parse("https://headscale.example.com/a/pi").unwrap();
    let (a, b) = (lab.clone(), pi.clone());
    rt.update(move |m, tx| m.sign_in_requested("lab", a, tx));
    rt.update(move |m, tx| m.sign_in_requested("pi", b, tx));
    assert_eq!(
        rt.state.sign_ins.len(),
        2,
        "the second doesn't replace the first"
    );
    rt.update(|m, tx| {
        m.connect_finished(
            "lab",
            Err(KamuiError::CommandFailed("timed out".into())),
            tx,
        )
    });
    assert_eq!(
        rt.state
            .sign_ins
            .iter()
            .map(|s| s.url.clone())
            .collect::<Vec<_>>(),
        vec![pi.clone()]
    );
    let lab_serial = rt.state.sign_ins[0].serial - 1;
    rt.update(move |m, tx| m.answer_sign_in(lab_serial, true, tx));
    assert_eq!(
        rt.state.sign_ins.len(),
        1,
        "an answer for a link that left does nothing"
    );
    let pi_serial = rt.state.sign_ins[0].serial;
    rt.update(move |m, tx| m.answer_sign_in(pi_serial, false, tx));
    assert!(rt.state.sign_ins.is_empty());
    let _ = lab;
}

#[test]
fn a_long_prompt_keeps_its_answer_field_and_buttons_in_the_window() {
    for scene_name in ["prompt-long", "sign-in-long"] {
        let mut m = scenes::fixture();
        let (_, scene) = scenes::SCENES
            .iter()
            .find(|(name, _)| *name == scene_name)
            .unwrap();
        scene(&mut m);
        let mut rt = runtime(m);
        settle(&mut rt);
        let keys: &[&str] = if scene_name == "prompt-long" {
            &["answer", "accept", "decline"]
        } else {
            &["sign-in-host", "open", "cancel"]
        };
        for key in keys {
            let (rect, _) = rt
                .presented(key)
                .unwrap_or_else(|| panic!("no {key} in {scene_name}"));
            assert!(
                rect[1] >= 0.0 && rect[1] + rect[3] <= SIZE.1 && rect[0] + rect[2] <= SIZE.0,
                "{key} at {rect:?} in {scene_name}"
            );
        }
    }
}

fn no_session() -> Result<(), KamuiError> {
    Err(KamuiError::CommandFailed("no Kamui session for pi".into()))
}

#[test]
fn stop_all_succeeding_does_not_hide_a_failed_cleanup() {
    let (mut m, _) = fixture();
    m.connect("pi");
    m.stop_all();
    let all = m.stop_serial;
    m.stop_finished(all, Ok(()));
    let mut rt = runtime(m);
    rt.update(|m, tx| m.connect_finished("pi", Ok(Vec::new()), tx));
    let cleanup = rt.state.cleanup["pi"];
    rt.state.stop_finished(
        cleanup,
        Err(KamuiError::CommandFailed("controller unavailable".into())),
    );
    assert_eq!(rt.state.notes.len(), 1, "pi is still running");
}

#[test]
fn connecting_again_to_a_pending_host_keeps_its_cancellation() {
    let (mut m, recorder) = fixture();
    m.connect("pi");
    m.stop("pi");
    let user = m.stop_serial;
    m.stop_finished(user, no_session());
    assert_eq!(m.connect("pi"), Some("pi".into()), "already connecting");
    assert!(m.stopping.contains("pi"), "the earlier Stop still applies");
    let mut rt = runtime(m);
    rt.update(|m, tx| m.connect_finished("pi", Ok(Vec::new()), tx));
    assert_eq!(
        recorder.calls().iter().filter(|c| *c == "stop pi").count(),
        2,
        "the session is stopped once it arrives"
    );
}

#[test]
fn stops_sent_while_connecting_leave_the_verdict_to_the_cleanup_stop() {
    // The user's stop fails or succeeds; either way the cleanup stop's
    // result decides, in either order.
    for (user_result, cleanup_first) in
        [(no_session(), false), (no_session(), true), (Ok(()), false)]
    {
        let (mut rt, _, user, cleanup) = stopped_while_connecting();
        if cleanup_first {
            rt.state.stop_finished(cleanup, Ok(()));
            rt.state.stop_finished(user, user_result.clone());
        } else {
            rt.state.stop_finished(user, user_result.clone());
            rt.state.stop_finished(cleanup, Ok(()));
        }
        assert!(
            rt.state.notes.is_empty(),
            "{user_result:?}, cleanup first: {cleanup_first}"
        );
    }

    // A stop that ended the old session doesn't vouch for the new one.
    let (mut rt, _, user, cleanup) = stopped_while_connecting();
    rt.state.stop_finished(user, Ok(()));
    rt.state.stop_finished(
        cleanup,
        Err(KamuiError::Launch("No such file or directory".into())),
    );
    assert_eq!(rt.state.notes.len(), 1, "the new session may still run");

    // Stop pressed again during cleanup.
    let (mut rt, _, user, cleanup) = stopped_while_connecting();
    rt.state.stop("pi");
    let again = rt.state.stop_serial;
    rt.state.stop_finished(user, no_session());
    rt.state.stop_finished(cleanup, Ok(()));
    rt.state.stop_finished(again, no_session());
    assert!(rt.state.notes.is_empty());
}

#[test]
fn a_stopped_connection_that_failed_is_stopped_again_in_either_order() {
    for stop_first in [true, false] {
        let (mut m, recorder) = fixture();
        m.connect("pi");
        m.stop("pi");
        let user = m.stop_serial;
        if stop_first {
            m.stop_finished(user, no_session());
        }
        let mut rt = runtime(m);
        rt.update(|m, tx| {
            m.connect_finished("pi", Err(KamuiError::CommandFailed("cancelled".into())), tx)
        });
        if !stop_first {
            rt.state.stop_finished(user, no_session());
        }
        assert_eq!(
            recorder.calls().iter().filter(|c| *c == "stop pi").count(),
            2,
            "a cleanup stop follows"
        );
        assert!(rt.state.is_busy("pi"), "until it reports");
        let cleanup = rt.state.cleanup["pi"];
        // kamui finds nothing to stop, which the client reports as success.
        rt.state.stop_finished(cleanup, Ok(()));
        assert!(rt.state.notes.is_empty(), "stop first: {stop_first}");
        assert!(!rt.state.is_busy("pi"));
    }
}

#[test]
fn a_failed_reconnect_whose_stop_failed_is_not_left_running_silently() {
    // A session that needs authentication is reconnected, the user cancels,
    // the stop can't run, and the reconnect fails, which keeps the session.
    let (mut m, _) = fixture();
    m.connect("lab");
    m.stop("lab");
    let user = m.stop_serial;
    m.stop_finished(
        user,
        Err(KamuiError::Launch("No such file or directory".into())),
    );
    let mut rt = runtime(m);
    rt.update(|m, tx| {
        m.connect_finished(
            "lab",
            Err(KamuiError::CommandFailed("authentication failed".into())),
            tx,
        )
    });
    let cleanup = rt.state.cleanup["lab"];
    rt.state.stop_finished(
        cleanup,
        Err(KamuiError::Launch("No such file or directory".into())),
    );
    assert_eq!(rt.state.notes.len(), 1, "the stop that decides is reported");
}

#[test]
fn a_plain_stop_that_fails_is_reported_at_once() {
    let (mut m, _) = fixture();
    m.stop("reyna");
    let id = m.stop_serial;
    m.stop_finished(
        id,
        Err(KamuiError::CommandFailed(
            "the Kamui controller is unavailable".into(),
        )),
    );
    assert_eq!(m.notes.len(), 1);
}

// Updates.

/// The fixture as a Mac release build, so it can update.
fn release_build() -> (Model, Rc<Recorder>) {
    let (mut m, recorder) = fixture();
    scenes::on(&mut m, Platform::Mac);
    m.version = "1.4.0".into();
    (m, recorder)
}

#[test]
fn automatic_update_checks_respect_the_setting_and_development_builds() {
    let (mut m, recorder) = fixture();
    m.check_for_updates(false);
    m.check_for_updates(true);
    assert!(
        recorder.calls().is_empty(),
        "a development build never checks"
    );

    let (mut m, recorder) = release_build();
    m.check_for_updates(false);
    m.check_for_updates(false);
    assert_eq!(
        recorder.calls(),
        ["check-updates 1.4.0"],
        "one check at a time"
    );
    m.update_checked(Ok(None));
    assert!(m.updates.checked && m.updates.available.is_none());

    m.set_automatic_update_checks(false);
    m.check_for_updates(false);
    assert_eq!(
        recorder.calls(),
        ["check-updates 1.4.0", "automatic-updates false"]
    );
    m.check_for_updates(true);
    assert_eq!(recorder.calls().last().unwrap(), "check-updates 1.4.0");
    m.update_checked(Ok(None));
    m.set_automatic_update_checks(true);
    assert_eq!(
        recorder.calls()[3..],
        ["automatic-updates true", "check-updates 1.4.0"],
        "turning checks on checks now"
    );
}

#[test]
fn a_failed_automatic_check_stays_quiet_but_a_requested_one_says_why() {
    let (mut m, _) = release_build();
    m.check_for_updates(false);
    m.update_checked(Ok(Some(scenes::release())));
    m.check_for_updates(false);
    m.update_checked(Err("offline".into()));
    assert_eq!(m.updates.error, None);
    assert_eq!(
        m.updates.available.as_ref().map(|r| r.version.as_str()),
        Some("1.5.0"),
        "what an earlier check found stays"
    );
    m.check_for_updates(true);
    m.update_checked(Err("offline".into()));
    assert_eq!(m.updates.error.as_deref(), Some("offline"));
}

#[test]
fn the_window_offers_an_available_update_until_later() {
    let (mut m, recorder) = release_build();
    m.updates.available = Some(scenes::release());
    let mut rt = runtime(m);
    settle(&mut rt);
    assert!(rt.find("update").is_some(), "the banner shows");
    assert!(
        super::window::restart_note(&rt.state).ends_with("your sessions keep running."),
        "a terminal kamui is untouched by the update"
    );
    rt.update(|m, _| m.executable = m.bundled.clone());
    assert!(
        super::window::restart_note(&rt.state).contains("until you next connect"),
        "updating the bundled kamui ends sessions at the next connection, and says so"
    );
    press(&mut rt, "later");
    assert!(rt.find("update").is_none(), "Later hides it");
    assert!(recorder.calls().is_empty());
    assert_eq!(
        titles(&menu::items(&rt.state))[0],
        "Update Available: Kamui 1.5.0…",
        "the menu still offers it"
    );
}

#[test]
fn updating_from_the_banner_installs_and_a_failure_offers_a_download() {
    let (mut m, recorder) = release_build();
    m.updates.available = Some(scenes::release());
    let mut rt = runtime(m);
    settle(&mut rt);
    press(&mut rt, "install");
    assert_eq!(recorder.calls(), ["install-update 1.5.0"]);
    assert!(rt.state.updates.installing);
    assert!(
        rt.find("install").is_none(),
        "no second install while one runs"
    );
    assert_eq!(
        titles(&menu::items(&rt.state))[0],
        "Installing Kamui 1.5.0…"
    );

    rt.update(|m, _| m.update_failed("Kamui can't write to /Applications".into()));
    settle(&mut rt);
    assert!(rt.find("download").is_some());
    press(&mut rt, "install");
    assert_eq!(
        recorder.calls(),
        ["install-update 1.5.0", "install-update 1.5.0"],
        "Try again installs again"
    );
}

#[test]
fn the_menu_opens_settings_on_an_update() {
    let (mut m, recorder) = release_build();
    m.updates.available = Some(scenes::release());
    let items = menu::items(&m);
    assert_eq!(
        items[0],
        Item::Action {
            title: "Update Available: Kamui 1.5.0…".into(),
            action: Action::ShowUpdate,
            enabled: true,
            checked: false,
            key: None,
        }
    );
    let mut rt = runtime(m);
    assert_ne!(rt.state.page, Page::Settings);
    rt.update(|m, tx| menu::pick(m, Action::ShowUpdate, tx));
    assert_eq!(rt.state.page, Page::Settings);
    assert_eq!(recorder.calls(), ["show"]);
    settle(&mut rt);
    assert!(
        rt.find("update").is_none() && rt.find("updates").is_some(),
        "Settings shows the update in its own section, without the banner"
    );
}

#[test]
fn settings_checks_now_and_turns_automatic_checks_off() {
    let (mut m, recorder) = release_build();
    m.page = Page::Settings;
    m.updates.checked = true;
    let mut rt = runtime(m);
    settle(&mut rt);
    press(&mut rt, "check");
    assert_eq!(recorder.calls(), ["check-updates 1.4.0"]);
    assert_eq!(rt.state.updates.checking, Some(true));
    rt.update(|m, _| m.update_checked(Ok(None)));
    settle(&mut rt);
    assert!(rt.state.updates.automatic);
    press(&mut rt, "automatic/switch");
    assert!(!rt.state.updates.automatic);
    assert_eq!(recorder.calls().last().unwrap(), "automatic-updates false");
}

// Stopping ports.

#[test]
fn stopping_a_port_asks_for_this_session_or_always() {
    let (m, recorder) = fixture();
    let mut rt = runtime(m);
    press(&mut rt, "port-5173/stop-port");
    assert_eq!(
        rt.state.port_stop.as_ref().map(|s| s.ports.clone()),
        Some(vec![5173])
    );
    press(&mut rt, "cancel");
    assert!(rt.state.port_stop.is_none());
    assert!(!recorder.calls().iter().any(|c| c.starts_with("stop-ports")));

    press(&mut rt, "port-5173/stop-port");
    press(&mut rt, "session");
    assert!(
        recorder
            .calls()
            .contains(&"stop-ports reyna 5173 session".to_owned())
    );
    // The port leaves the page at once and stays off it until a refresh
    // shows it stopped.
    assert!(rt.find("port-5173").is_none());
    let id = *rt.state.port_stops.keys().next().unwrap();
    rt.state.ports_stopped(id, Ok(()));
    assert!(recorder.calls().ends_with(&["refresh".to_owned()]));
    let session = rt.state.session("reyna").unwrap().clone();
    assert_eq!(rt.state.listed_ports(&session), [3000, 8080]);
    let mut refreshed = session.clone();
    refreshed.mirror.mirrored_ports = vec![3000, 8080];
    refreshed.mirror.excluded_ports = vec![22, 5173];
    let mut sessions = rt.state.sessions.clone();
    sessions[0] = refreshed.clone();
    rt.state.apply(Snapshot {
        sessions: Some(sessions),
        ..Snapshot::default()
    });
    assert!(rt.state.stopped_ports.is_empty());
    assert_eq!(rt.state.listed_ports(&refreshed), [3000, 8080]);

    press(&mut rt, "port-3000/stop-port");
    press(&mut rt, "always");
    assert!(
        recorder
            .calls()
            .contains(&"stop-ports reyna 3000 always".to_owned())
    );
}

#[test]
fn a_failed_port_stop_says_why_and_lists_the_port_again() {
    let (mut m, _recorder) = fixture();
    m.ask_stop_ports("reyna", vec![5173]);
    m.stop_ports(false);
    let session = m.session("reyna").unwrap().clone();
    assert_eq!(m.listed_ports(&session), [3000, 8080]);
    let id = *m.port_stops.keys().next().unwrap();
    m.ports_stopped(
        id,
        Err(KamuiError::PortStopUnsupported(
            "/usr/local/bin/kamui".into(),
        )),
    );
    assert_eq!(m.listed_ports(&session), [3000, 5173, 8080]);
    assert_eq!(m.notes.len(), 1);
    assert!(m.notes[0].detail.contains("can't stop single ports"));
}

#[test]
fn selected_ports_stop_together() {
    let (m, recorder) = fixture();
    let mut rt = runtime(m);
    press(&mut rt, "select");
    assert!(rt.find("stop-port").is_none());
    press(&mut rt, "port-3000/pick");
    press(&mut rt, "port-8080/pick");
    assert_eq!(rt.state.selected_ports("reyna"), [3000, 8080]);
    press(&mut rt, "port-8080/pick");
    press(&mut rt, "select-all");
    assert_eq!(rt.state.selected_ports("reyna"), [3000, 5173, 8080]);
    press(&mut rt, "select-all");
    assert!(rt.state.selected_ports("reyna").is_empty());
    press(&mut rt, "port-3000/pick");
    press(&mut rt, "port-8080/pick");
    press(&mut rt, "stop-selected");
    press(&mut rt, "always");
    assert!(
        recorder
            .calls()
            .contains(&"stop-ports reyna 3000,8080 always".to_owned())
    );
    // Stopping ends the selection.
    assert!(rt.state.selection.is_none());
    assert!(rt.find("port-5173/stop-port").is_some());
    // One port left has nothing to select between.
    assert!(rt.find("select").is_none());
}

#[test]
fn selecting_on_one_page_leaves_the_others_alone() {
    let (mut m, _recorder) = fixture();
    m.start_selecting("reyna");
    m.toggle_selected(3000);
    assert!(m.selecting("lab").is_none());
    assert!(m.selected_ports("lab").is_empty());
    // A picked port that stops being mirrored is no longer picked.
    m.sessions[0].mirror.mirrored_ports = vec![8080];
    assert!(m.selected_ports("reyna").is_empty());
    m.ask_stop_selected("reyna");
    assert!(m.port_stop.is_none());
}

// Linux.

fn on_linux(tray: bool) -> (Model, Rc<Recorder>) {
    let (mut m, recorder) = fixture();
    scenes::on(&mut m, Platform::Linux);
    m.version = "1.4.0".into();
    m.tray = tray;
    (m, recorder)
}

#[test]
fn closing_the_window_quits_only_where_nothing_else_shows_kamui() {
    let (mut m, recorder) = on_linux(true);
    m.window_closed();
    assert_eq!(recorder.calls(), ["closed"]);

    let (mut m, recorder) = on_linux(false);
    m.window_closed();
    assert_eq!(recorder.calls(), ["closed", "quit"]);
}

#[test]
fn without_a_tray_setup_does_not_offer_to_close_its_window() {
    let (mut m, _) = on_linux(false);
    m.tour = Some(Tour::at(Step::Done));
    let mut rt = runtime(m);
    settle(&mut rt);
    assert!(rt.find("done").is_none());
    press(&mut rt, "open");
    assert!(rt.state.tour.is_none());

    let (mut m, _) = on_linux(true);
    m.tour = Some(Tour::at(Step::Done));
    assert!(runtime(m).find("done").is_some());
}

#[test]
fn the_package_updates_kamui_on_linux() {
    let (mut m, recorder) = on_linux(true);
    m.check_for_updates(true);
    m.check_for_updates(false);
    assert!(recorder.calls().is_empty());
    m.page = Page::Settings;
    let rt = runtime(m);
    assert!(rt.find("updates").is_none());
}

#[test]
fn linux_settings_do_what_the_mac_menu_does() {
    let (mut m, recorder) = on_linux(false);
    m.page = Page::Settings;
    let mut rt = runtime(m);
    assert!(
        rt.find("bundled").is_none(),
        "the kamui installed with the app is the one it found"
    );
    // The section sits below the fold.
    rt.wheel(500.0, 300.0, -2000.0);
    settle(&mut rt);
    press(&mut rt, "stop-all-button");
    press(&mut rt, "quit-button");
    assert_eq!(recorder.calls(), ["stop-all", "quit"]);

    let (mut m, recorder) = on_linux(false);
    m.page = Page::Connect;
    m.recents = vec!["a@b".into()];
    let mut rt = runtime(m);
    press(&mut rt, "clear-recents");
    assert!(rt.state.recents.is_empty());
    assert_eq!(recorder.calls(), ["recents "]);
}

/// What each position in the tray's menu does.
fn tray_actions(m: &Model) -> Vec<Option<Action>> {
    menu::flat_items(m)
        .into_iter()
        .map(|item| match item {
            Item::Action { action, .. } => Some(action),
            _ => None,
        })
        .collect()
}

/// The tray menu's line on the sessions.
fn tray_status(m: &Model) -> String {
    titles(&menu::flat_items(m))[1].clone()
}

#[test]
fn a_position_in_the_tray_menu_never_changes_its_action() {
    let (mut m, _) = on_linux(true);
    let actions = tray_actions(&m);
    assert_eq!(
        titles(&menu::flat_items(&m)),
        [
            "Open Kamui…",
            "2 Sessions — Needs Attention",
            "Connect…",
            "Stop All Sessions",
            "Settings…",
            "Quit Kamui",
        ]
    );
    m.sessions.truncate(1);
    assert_eq!(tray_status(&m), "reyna — Connected, 3 Ports");
    assert_eq!(tray_actions(&m), actions);

    m.pending.insert("pi".into());
    assert_eq!(tray_status(&m), "2 Sessions — Connecting");
    ask(&mut m, "pi", PromptKind::Secret);
    assert_eq!(tray_status(&m), "Answer pi's SSH Prompt…");
    assert_eq!(menu::summary(&m), "Kamui: pi is waiting for an answer");
    assert_eq!(tray_actions(&m), actions);

    m.prompts.clear();
    m.problem = Some("kamui was not found".into());
    assert_eq!(tray_status(&m), "kamui was not found");
    assert_eq!(tray_actions(&m), actions);

    m.problem = None;
    m.pending.clear();
    m.sessions.clear();
    assert_eq!(tray_status(&m), "No Active Sessions");
    assert_eq!(tray_actions(&m), actions);
}

#[test]
fn the_tray_opens_the_sessions_on_the_one_that_needs_the_user() {
    let (mut m, recorder) = on_linux(true);
    let mut tx = rune::Tx::default();
    menu::pick(&mut m, Action::ShowSessions, &mut tx);
    assert_eq!(m.page, Page::Session("lab".into()));
    m.sessions.truncate(1);
    m.page = Page::Settings;
    menu::pick(&mut m, Action::ShowSessions, &mut tx);
    assert_eq!(m.page, Page::Session("reyna".into()));
    m.sessions.clear();
    m.page = Page::Settings;
    menu::pick(&mut m, Action::ShowSessions, &mut tx);
    assert_eq!(m.page, Page::Connect);
    assert_eq!(recorder.calls(), ["show", "show", "show"]);
}

#[test]
fn setup_waits_for_the_window_when_kamui_started_in_the_background() {
    for (background, calls) in [(true, &[][..]), (false, &["show"][..])] {
        let (mut m, recorder) = on_linux(true);
        m.sessions.clear();
        m.background = background;
        assert!(!m.decide_first_run(false, true));
        assert!(m.tour.is_some());
        assert_eq!(recorder.calls(), calls);
    }
}
