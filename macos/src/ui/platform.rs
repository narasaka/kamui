//! What the window says and leaves room for on each desktop. It is data on
//! the model, not `cfg`, so tests and scenes on one system cover the other.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Linux,
}

impl Platform {
    /// The desktop this build runs on.
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else {
            Self::Linux
        }
    }

    /// The machine Kamui runs on, inside a sentence.
    pub fn computer(self) -> &'static str {
        match self {
            Self::Mac => "this Mac",
            Self::Linux => "this computer",
        }
    }

    /// Where kamui is usually installed, for the file dialog.
    pub fn executables(self) -> &'static str {
        match self {
            Self::Mac => "/opt/homebrew/bin",
            Self::Linux => "/usr/bin",
        }
    }

    /// The kamui that comes with the app, inside a sentence.
    pub fn bundled(self) -> &'static str {
        match self {
            Self::Mac => "the copy inside Kamui",
            Self::Linux => "the one installed with Kamui",
        }
    }

    /// Whether the app downloads and installs its own updates. On Linux the
    /// package that installed it does.
    pub fn updates_itself(self) -> bool {
        self == Self::Mac
    }

    /// Room above the sidebar: the Mac's traffic lights sit in it.
    pub(super) fn sidebar_top(self) -> f32 {
        match self {
            Self::Mac => 44.0,
            Self::Linux => 20.0,
        }
    }

    /// Room left of setup's top bar, for the same reason.
    pub(super) fn top_bar_left(self) -> f32 {
        match self {
            Self::Mac => 84.0,
            Self::Linux => 16.0,
        }
    }
}
