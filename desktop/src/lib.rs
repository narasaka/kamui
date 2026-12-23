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

/// The command line for Rune, when it asks for a headless render. Rune reads
/// only text, so one with an argument that isn't text is left to Kamui.
fn headless(arguments: impl Iterator<Item = OsString>) -> Option<Vec<String>> {
    let text: Vec<String> = arguments
        .map(OsString::into_string)
        .collect::<Result<_, _>>()
        .ok()?;
    text.iter()
        .any(|a| HEADLESS.contains(&a.as_str()))
        .then_some(text)
}

pub fn run() -> ExitCode {
    let Some(arguments) = headless(std::env::args_os().skip(1)) else {
        #[cfg(target_os = "macos")]
        mac::run();
        #[cfg(target_os = "linux")]
        return linux::run();
        #[cfg(not(target_os = "linux"))]
        return ExitCode::SUCCESS;
    };
    // Rune would read the process's own arguments otherwise, and panic on a
    // path to the executable that isn't text. `--window toast` renders the
    // toast; the window is the default.
    rune::run_windows_with_args(rune::RunOptions::default(), arguments, |_| {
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
        assert_eq!(
            headless(["out.png".into(), "--snap".into()].into_iter()),
            Some(vec!["out.png".into(), "--snap".into()])
        );
        assert_eq!(headless(["--background".into()].into_iter()), None);
        assert_eq!(headless([bytes()].into_iter()), None);
        assert_eq!(headless([bytes(), "--snap".into()].into_iter()), None);
    }
}
