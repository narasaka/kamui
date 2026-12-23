//! The tray icon, a StatusNotifierItem, and whether the desktop shows one:
//! Hyprland and sway only with a bar that has a tray, GNOME only with an
//! extension.

use std::time::Duration;

use rune::tray::{Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};
use zbus::{Connection, OwnedVariant, Variant};

use super::APP_ID;
use crate::core::glyph;
use crate::ui::menu::{self, Action, Item};
use crate::ui::model::Model;

/// What the tray shows, to send only what changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shown {
    items: Vec<TrayItem>,
    tooltip: String,
}

impl Shown {
    pub fn of(m: &Model) -> Self {
        Self {
            items: menu::flat_items(m).iter().map(tray_item).collect(),
            tooltip: menu::summary(m),
        }
    }
}

pub struct Icon {
    tray: Tray,
    shown: Shown,
}

impl Icon {
    /// Works without a tray to show it: the icon appears once one starts.
    /// Fails without a session bus.
    pub fn new(on_event: impl Fn(TrayEvent) + Send + Sync + 'static) -> Result<Self, String> {
        let icon = TrayIcon::rgba(ICON, ICON, icon(ICON));
        Tray::new(TraySpec::new(APP_ID, "Kamui", icon), on_event)
            .map(|tray| Self {
                tray,
                shown: Shown::default(),
            })
            .map_err(|error| error.to_string())
    }

    pub fn show(&mut self, shown: Shown) {
        if self.shown.items != shown.items {
            self.tray.set_menu(shown.items.clone());
        }
        if self.shown.tooltip != shown.tooltip {
            self.tray.set_tooltip(shown.tooltip.clone());
        }
        self.shown = shown;
    }
}

/// The action's own form names it, so a click finds the item it was for in
/// a menu that has changed since, or finds nothing.
fn id(action: &Action) -> String {
    format!("{action:?}")
}

/// What a picked item does now; None when it has left the menu.
pub fn picked(m: &Model, picked: &str) -> Option<Action> {
    menu::flat_items(m).into_iter().find_map(|item| match item {
        Item::Action {
            action,
            enabled: true,
            ..
        } if id(&action) == picked => Some(action),
        _ => None,
    })
}

fn tray_item(item: &Item) -> TrayItem {
    // A single underscore marks an access key in these menus.
    let label = |text: &str| text.replace('_', "__");
    match item {
        Item::Action {
            title,
            action,
            enabled,
            ..
        } => TrayItem::action(id(action), label(title)).enabled(*enabled),
        Item::Label(text) => TrayItem::action("label", label(text)).enabled(false),
        Item::Submenu { title, .. } => TrayItem::action("submenu", label(title)).enabled(false),
        Item::Separator => TrayItem::Separator,
    }
}

const ICON: u32 = 64;

/// The white mark on a dark tile, which reads on light and dark bars alike.
/// Trays draw the pixels as they are and scale them down.
fn icon(px: u32) -> Vec<u8> {
    const TILE: f32 = 28.0;
    let size = px as f32;
    let radius = size * 0.22;
    let inset = px / 8;
    let mark_px = px - 2 * inset;
    let mark = glyph::coverage(mark_px);
    let mut pixels = Vec::with_capacity((px * px * 4) as usize);
    for y in 0..px {
        for x in 0..px {
            let edge = |v: u32| {
                let v = v as f32 + 0.5;
                (radius - v).max(v - (size - radius)).max(0.0)
            };
            let tile = (radius - edge(x).hypot(edge(y)) + 0.5).clamp(0.0, 1.0);
            let cover = match (x.checked_sub(inset), y.checked_sub(inset)) {
                (Some(x), Some(y)) if x < mark_px && y < mark_px => {
                    mark[(y * mark_px + x) as usize]
                }
                _ => 0.0,
            };
            let shade = (TILE + (255.0 - TILE) * cover.clamp(0.0, 1.0)).round() as u8;
            pixels.extend([shade, shade, shade, (tile * 255.0).round() as u8]);
        }
    }
    pixels
}

/// Asks the session bus whether something shows tray icons.
pub struct Host(Connection);

impl Host {
    pub fn connect() -> Option<Self> {
        zbus::block_on(async {
            zbus::connection::Builder::session()
                .method_timeout(Duration::from_secs(2))
                .build()
                .await
        })
        .ok()
        .map(Self)
    }

    pub fn present(&self) -> bool {
        const WATCHER: &str = "org.kde.StatusNotifierWatcher";
        let reply = zbus::block_on(self.0.call_method(
            Some(WATCHER),
            "/StatusNotifierWatcher",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(WATCHER, "IsStatusNotifierHostRegistered"),
        ));
        reply.is_ok_and(|reply| {
            reply
                .body()
                .deserialize::<OwnedVariant>()
                .is_ok_and(|value| matches!(&*value, Variant::Bool(true)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::scenes;

    #[test]
    fn a_click_means_what_was_clicked_or_nothing() {
        let mut m = scenes::fixture();
        let show = id(&Action::ShowSession("lab".into()));
        assert_eq!(picked(&m, &show), Some(Action::ShowSession("lab".into())));
        assert_eq!(picked(&m, &id(&Action::StopAll)), Some(Action::StopAll));
        m.sessions.clear();
        assert_eq!(picked(&m, &show), None, "that session is gone");
        assert_eq!(picked(&m, &id(&Action::StopAll)), None, "nothing to stop");
        assert_eq!(picked(&m, "label"), None);
    }

    #[test]
    fn underscores_in_hosts_are_not_access_keys() {
        let mut m = scenes::fixture();
        m.sessions[0].destination = "work_box".into();
        let shown = Shown::of(&m);
        let labelled = |text: &str| {
            shown
                .items
                .iter()
                .any(|i| matches!(i, TrayItem::Action { label, .. } if label.starts_with(text)))
        };
        assert!(labelled("work__box — "), "{:?}", shown.items);
    }

    #[test]
    fn the_icon_is_a_tile_with_the_mark_on_it() {
        let pixels = icon(ICON);
        assert_eq!(pixels.len(), (ICON * ICON * 4) as usize);
        assert_eq!(pixels[3], 0, "the corner is clear");
        let opaque = pixels.as_chunks::<4>().0.iter().filter(|p| p[3] == 255);
        let light = opaque.clone().filter(|p| p[0] > 200).count();
        assert!(light > 300 && light * 2 < opaque.count());
    }
}
