//! The menu bar item's and the tray's menu, as data. The macOS host draws
//! [`items`] as a native `NSMenu`, the Linux host draws [`flat_items`] in the
//! tray, and both send picks back through [`pick`], so the menus and what they
//! do are tested without a desktop. Native menus keep the macOS title-case
//! convention; the window uses sentence case.

use rune::Tx;

use super::model::{Model, Page, truncated};
use crate::core::{Indicator, Session, SessionState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    ShowWindow,
    /// Opens the window on the sessions, first one that needs the user.
    ShowSessions,
    ShowSession(String),
    OpenPort(u16),
    Connect(String),
    OtherDestination,
    ClearRecents,
    Stop(String),
    StopAll,
    Settings,
    ToggleLogin,
    /// Opens Settings on the available update.
    ShowUpdate,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Action {
        title: String,
        action: Action,
        enabled: bool,
        checked: bool,
        key: Option<&'static str>,
    },
    /// Text that does nothing when picked, such as a notice.
    Label(String),
    Separator,
    Submenu {
        title: String,
        symbol: Option<&'static str>,
        items: Vec<Item>,
    },
}

fn action(title: impl Into<String>, action: Action) -> Item {
    Item::Action {
        title: title.into(),
        action,
        enabled: true,
        checked: false,
        key: None,
    }
}

fn with(item: Item, enabled: bool, key: Option<&'static str>) -> Item {
    match item {
        Item::Action {
            title,
            action,
            checked,
            ..
        } => Item::Action {
            title,
            action,
            enabled,
            checked,
            key,
        },
        other => other,
    }
}

/// What the menu bar icon shows. A prompt waiting for an answer needs the
/// user too.
pub fn indicator(m: &Model) -> Indicator {
    Indicator::new(
        &m.sessions,
        !m.pending.is_empty(),
        m.problem.is_some() || !m.prompts.is_empty(),
    )
}

pub fn items(m: &Model) -> Vec<Item> {
    let mut items = Vec::new();
    if let Some(release) = &m.updates.available {
        items.push(if m.updates.installing {
            Item::Label(format!("Installing Kamui {}…", release.version))
        } else {
            action(
                format!("Update Available: Kamui {}…", release.version),
                Action::ShowUpdate,
            )
        });
        items.push(Item::Separator);
    }
    if let Some(problem) = &m.problem {
        items.push(action(truncated(problem, 70), Action::ShowWindow));
        items.push(Item::Separator);
    }
    if let Some(prompt) = m.front_prompt() {
        items.push(action(
            format!("Answer {}'s SSH Prompt…", prompt.destination),
            Action::ShowWindow,
        ));
        items.push(Item::Separator);
    }

    if m.sessions.is_empty() && m.pending.is_empty() {
        items.push(Item::Label("No Active Sessions".into()));
    }
    for session in &m.sessions {
        let destination = &session.destination;
        let mut sub = Vec::new();
        if let Some(notice) = m.notices.get(destination) {
            sub.push(Item::Label(truncated(notice, 70)));
            sub.push(Item::Separator);
        }
        if session.state.can_reconnect() {
            sub.push(with(
                action("Reconnect", Action::Connect(destination.clone())),
                !m.pending.contains(destination),
                None,
            ));
            sub.push(Item::Separator);
        }
        if session.mirror.mirrored_ports.is_empty() {
            sub.push(Item::Label(if session.mirror.enabled {
                "No Mirrored Ports".into()
            } else {
                "Mirroring Is Off".into()
            }));
        } else {
            sub.push(Item::Label("Open in Browser".into()));
            for port in &session.mirror.mirrored_ports {
                sub.push(action(format!("localhost:{port}"), Action::OpenPort(*port)));
            }
        }
        if !session.mirror.conflicts.is_empty() {
            sub.push(Item::Separator);
            sub.push(Item::Label("Ports Held Elsewhere".into()));
            for conflict in &session.mirror.conflicts {
                sub.push(Item::Label(conflict.port.to_string()));
            }
        }
        if session.mirror.last_error.is_some() || session.last_error.is_some() {
            sub.push(Item::Separator);
            sub.push(action(
                "Show Errors…",
                Action::ShowSession(destination.clone()),
            ));
        }
        sub.push(Item::Separator);
        sub.push(action(
            "Show in Kamui…",
            Action::ShowSession(destination.clone()),
        ));
        sub.push(action(
            format!("Stop {destination}"),
            Action::Stop(destination.clone()),
        ));
        let state = if m.pending.contains(destination) {
            "Connecting"
        } else {
            session.state.label()
        };
        items.push(Item::Submenu {
            title: format!("{destination} — {state}"),
            symbol: Some(symbol(&session.state, session.needs_attention())),
            items: sub,
        });
    }
    for destination in m.pending.iter().filter(|d| m.session(d).is_none()) {
        let line = m
            .notices
            .get(destination)
            .map_or("Connecting…".to_owned(), |n| truncated(n, 50));
        items.push(Item::Submenu {
            title: format!("{destination} — {line}"),
            symbol: Some("circle.dotted"),
            items: vec![
                action("Show in Kamui…", Action::ShowSession(destination.clone())),
                action(
                    format!("Stop {destination}"),
                    Action::Stop(destination.clone()),
                ),
            ],
        });
    }

    items.push(Item::Separator);
    let can_connect = m.executable.is_some();
    let entry = |destination: &String| {
        with(
            action(destination.clone(), Action::Connect(destination.clone())),
            can_connect && !m.is_busy(destination),
            None,
        )
    };
    let recents = m.recent_destinations();
    let mut connect: Vec<Item> = Vec::new();
    if !recents.is_empty() {
        connect.push(Item::Label("Recent".into()));
        connect.extend(recents.iter().map(|d| entry(d)));
        connect.push(Item::Separator);
    }
    if !m.hosts.is_empty() {
        if !recents.is_empty() {
            connect.push(Item::Label("From ~/.ssh/config".into()));
        }
        connect.extend(m.hosts.iter().map(entry));
        connect.push(Item::Separator);
    }
    connect.push(action("Other Destination…", Action::OtherDestination));
    if !recents.is_empty() {
        connect.push(action("Clear Recent Destinations", Action::ClearRecents));
    }
    items.push(Item::Submenu {
        title: "Connect".into(),
        symbol: None,
        items: connect,
    });
    items.push(with(
        action("Stop All Sessions", Action::StopAll),
        !m.sessions.is_empty() || !m.pending.is_empty(),
        None,
    ));

    items.push(Item::Separator);
    items.push(action("Open Kamui…", Action::ShowWindow));
    items.push(with(action("Settings…", Action::Settings), true, Some(",")));
    items.push(Item::Action {
        title: "Open at Login".into(),
        action: Action::ToggleLogin,
        enabled: true,
        checked: m.launches_at_login,
        key: None,
    });
    items.push(with(action("Quit Kamui", Action::Quit), true, Some("q")));
    items
}

/// The Linux tray's menu, without submenus or check marks, which its hosts
/// draw unevenly.
///
/// Rune names an item in this menu by its position, and a click arrives with
/// the position in the menu the user saw, not in the one Kamui has by then.
/// So every position always holds the same action: only titles, and whether
/// Stop All Sessions is enabled, may change. Sessions share one line, which
/// opens the window where each has its page.
pub fn flat_items(m: &Model) -> Vec<Item> {
    vec![
        action("Open Kamui…", Action::ShowWindow),
        action(status(m), Action::ShowSessions),
        Item::Separator,
        action("Connect…", Action::OtherDestination),
        with(
            action("Stop All Sessions", Action::StopAll),
            !m.destinations().is_empty(),
            None,
        ),
        Item::Separator,
        action("Settings…", Action::Settings),
        action("Quit Kamui", Action::Quit),
    ]
}

/// The tray menu's line on the sessions, or on what needs the user first.
fn status(m: &Model) -> String {
    if let Some(prompt) = m.front_prompt() {
        return format!("Answer {}'s SSH Prompt…", prompt.destination);
    }
    if let Some(problem) = &m.problem {
        return truncated(problem, 70);
    }
    let destinations = m.destinations();
    match &destinations[..] {
        [] => "No Active Sessions".into(),
        [destination] => {
            let session = m
                .session(destination)
                .filter(|_| !m.pending.contains(destination));
            let state = session.map_or("Connecting", |s| s.state.label());
            let ports = match session.map_or(0, |s| s.mirror.mirrored_ports.len()) {
                0 => String::new(),
                1 => ", 1 Port".into(),
                n => format!(", {n} Ports"),
            };
            format!("{destination} — {state}{ports}")
        }
        all => {
            let state = if m.sessions.iter().any(Session::needs_attention) {
                " — Needs Attention"
            } else if !m.pending.is_empty() {
                " — Connecting"
            } else {
                ""
            };
            format!("{} Sessions{state}", all.len())
        }
    }
}

/// One line on what Kamui is doing, for the tray's tooltip.
pub fn summary(m: &Model) -> String {
    if let Some(prompt) = m.front_prompt() {
        return format!("Kamui: {} is waiting for an answer", prompt.destination);
    }
    if m.problem.is_some() || m.sessions.iter().any(Session::needs_attention) {
        return "Kamui: needs attention".into();
    }
    if !m.pending.is_empty() {
        return "Kamui: connecting".into();
    }
    match m.sessions.len() {
        0 => "Kamui: no active sessions".into(),
        1 => format!("Kamui: {}", m.sessions[0].destination),
        n => format!("Kamui: {n} sessions"),
    }
}

/// SF Symbols for a session's state.
fn symbol(state: &SessionState, attention: bool) -> &'static str {
    match state {
        _ if attention => "exclamationmark.circle",
        SessionState::Connected => "circle.fill",
        _ => "circle.dotted",
    }
}

/// Runs a picked menu item.
pub fn pick(m: &mut Model, action: Action, tx: &mut Tx) {
    match action {
        Action::ShowWindow => {
            if m.tour.is_none() && m.problem.is_some() && m.prompts.is_empty() {
                // The banner under the panel explains it.
                m.page = m
                    .destinations()
                    .into_iter()
                    .next()
                    .map_or(Page::Connect, Page::Session);
            }
            m.backend.show_window();
        }
        Action::ShowSessions => {
            if m.tour.is_none() {
                let attention = m.sessions.iter().find(|s| s.needs_attention());
                if let Some(session) = attention {
                    m.page = Page::Session(session.destination.clone());
                } else if !matches!(m.page, Page::Session(_)) {
                    m.page = m.default_page();
                }
            }
            m.backend.show_window();
        }
        Action::ShowSession(destination) => {
            if m.tour.is_none() {
                m.page = Page::Session(destination);
            }
            m.backend.show_window();
        }
        Action::OpenPort(port) => Model::open_port(port, tx),
        Action::Connect(destination) => {
            m.connect(&destination);
        }
        Action::OtherDestination => {
            if m.tour.is_none() {
                m.page = Page::Connect;
            }
            m.backend.show_window();
        }
        Action::ClearRecents => m.clear_recents(),
        Action::Stop(destination) => m.stop(&destination),
        Action::StopAll => m.stop_all(),
        Action::Settings | Action::ShowUpdate => {
            if m.tour.is_none() {
                m.page = Page::Settings;
            }
            m.backend.show_window();
        }
        Action::ToggleLogin => {
            let on = !m.launches_at_login;
            m.set_launch_at_login(on);
        }
        Action::Quit => m.backend.quit(),
    }
}
