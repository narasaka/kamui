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

use std::ffi::OsString;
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

/// Whether Rune gets the command line. It reads only text and panics on
/// anything else, so an argument that isn't text leaves it to Kamui.
fn is_headless(arguments: impl Iterator<Item = OsString>) -> bool {
    let text: Result<Vec<String>, _> = arguments.map(OsString::into_string).collect();
    text.is_ok_and(|text| text.iter().any(|a| HEADLESS.contains(&a.as_str())))
}

pub fn run() -> ExitCode {
    let headless = is_headless(std::env::args_os().skip(1));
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn arguments_that_are_not_text_do_not_reach_rune() {
        let bytes = || OsString::from_vec(vec![b'-', 0xff]);
        assert!(is_headless(["out.png".into(), "--snap".into()].into_iter()));
        assert!(!is_headless(["--background".into()].into_iter()));
        assert!(!is_headless([bytes()].into_iter()));
        assert!(!is_headless([bytes(), "--snap".into()].into_iter()));
    }
}
