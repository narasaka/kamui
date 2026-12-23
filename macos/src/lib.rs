//! Kamui's desktop app: a menu bar app on macOS, a window and tray icon on
//! Linux. It drives the `kamui` CLI through its public
//! contract (`status --json`, `mirror --json-prompts`, `stop`) and never talks
//! to the controller socket (ADR 0012, ADR 0015, ADR 0016).

pub mod core;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod engine;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
pub mod ui;

use std::process::ExitCode;

/// Flags that make Rune render the window headless instead of opening it.
const HEADLESS: [&str; 7] = [
    "--snap",
    "--tree",
    "--list-scenes",
    "--script",
    "--video",
    "--out",
    "--trace",
];

pub fn run() -> ExitCode {
    let headless = std::env::args()
        .skip(1)
        .any(|a| HEADLESS.contains(&a.as_str()));
    #[cfg(target_os = "macos")]
    if !headless {
        mac::run();
        return ExitCode::SUCCESS;
    }
    #[cfg(target_os = "linux")]
    if !headless {
        return linux::run();
    }
    // `--window toast` renders the toast; the window is the default.
    rune::run_windows(|_| {
        [
            rune::WindowSpec::new("main", ui::spec()).boxed(),
            rune::WindowSpec::new("toast", ui::toast::spec()).boxed(),
        ]
    });
    ExitCode::SUCCESS
}
