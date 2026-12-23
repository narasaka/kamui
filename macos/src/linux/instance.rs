//! One Kamui per user. The first holds a lock and listens on a socket
//! beside it; opening Kamui again asks that one to show its window, with
//! the launcher's activation token so the compositor lets it take focus.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long opening Kamui again waits for one that starts, quits or hangs.
const PATIENCE: Duration = Duration::from_secs(5);
const REPLY: Duration = Duration::from_secs(1);
/// The longest request read. Activation tokens are far shorter.
const LIMIT: u64 = 4096;

/// Holds the lock while it lives.
pub struct Instance {
    _lock: File,
    listener: UnixListener,
}

/// How Kamui was started, for when it already runs.
#[derive(Clone, Copy)]
pub enum Start<'a> {
    /// Opened, with the launcher's activation token if it gave one.
    Window(Option<&'a str>),
    /// At login: one that runs is left as it is.
    Background,
}

pub enum Launch {
    First(Instance),
    /// Kamui already runs, and was asked to show its window unless this was a
    /// background start.
    Running,
}

/// Takes the lock in `directory`, or asks the Kamui that has it to open its
/// window.
pub fn launch(directory: &Path, start: Start) -> io::Result<Launch> {
    launch_within(directory, start, PATIENCE)
}

fn launch_within(directory: &Path, start: Start, patience: Duration) -> io::Result<Launch> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    // Another user must not be able to reach the socket, whatever the
    // directory was before.
    std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))?;
    let socket = directory.join("app.sock");
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(directory.join("app.lock"))?;
    let deadline = Instant::now() + patience;
    loop {
        match lock.try_lock() {
            Ok(()) => {
                // Only the holder listens, so a socket left here is stale.
                match std::fs::remove_file(&socket) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                    _ => {}
                }
                return Ok(Launch::First(Instance {
                    _lock: lock,
                    listener: UnixListener::bind(&socket)?,
                }));
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
            Err(std::fs::TryLockError::WouldBlock) => {}
        }
        let Start::Window(token) = start else {
            return Ok(Launch::Running);
        };
        // The other one may not listen yet, or may be quitting.
        match ask(&socket, token) {
            Ok(()) => return Ok(Launch::Running),
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn ask(socket: &Path, token: Option<&str>) -> io::Result<()> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(REPLY))?;
    stream.set_write_timeout(Some(REPLY))?;
    let token = token.filter(|t| !t.chars().any(char::is_control));
    writeln!(stream, "open {}", token.unwrap_or_default())?;
    let mut reply = String::new();
    BufReader::new(stream.take(LIMIT)).read_line(&mut reply)?;
    if reply == "ok\n" {
        Ok(())
    } else {
        Err(io::Error::other("Kamui is running but did not answer"))
    }
}

impl Instance {
    /// Calls `open` with the launcher's activation token whenever Kamui is
    /// opened again, until `quitting` is set. Returns the lock, to hold
    /// until the process ends.
    pub fn serve(
        self,
        quitting: Arc<AtomicBool>,
        open: impl Fn(Option<String>) + Send + 'static,
    ) -> File {
        let listener = self.listener;
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                };
                if quitting.load(Ordering::SeqCst) {
                    // No answer: that launch waits for the lock and starts
                    // a new Kamui.
                    continue;
                }
                let _ = answer(stream, &open);
            }
        });
        self._lock
    }
}

fn answer(mut stream: UnixStream, open: &impl Fn(Option<String>)) -> io::Result<()> {
    stream.set_read_timeout(Some(REPLY))?;
    stream.set_write_timeout(Some(REPLY))?;
    let mut line = String::new();
    BufReader::new((&stream).take(LIMIT)).read_line(&mut line)?;
    let Some(token) = line
        .strip_suffix('\n')
        .and_then(|line| line.strip_prefix("open "))
    else {
        return Ok(());
    };
    open(Some(token.to_owned()).filter(|t| !t.is_empty()));
    stream.write_all(b"ok\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    type Opened = Arc<Mutex<Vec<Option<String>>>>;

    fn first(directory: &Path) -> (File, Opened, Arc<AtomicBool>) {
        let Launch::First(instance) = launch(directory, Start::Window(None)).unwrap() else {
            panic!("nothing else runs");
        };
        let (opened, quitting) = (Opened::default(), Arc::<AtomicBool>::default());
        let seen = opened.clone();
        let lock = instance.serve(quitting.clone(), move |t| seen.lock().unwrap().push(t));
        (lock, opened, quitting)
    }

    #[test]
    fn opening_again_reaches_the_first_with_its_token() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("kamui");
        let (_lock, opened, _) = first(&directory);
        let again = |start| launch(&directory, start).unwrap();
        assert!(matches!(
            again(Start::Window(Some("token-1"))),
            Launch::Running
        ));
        assert!(matches!(again(Start::Window(None)), Launch::Running));
        assert!(
            matches!(again(Start::Window(Some("bad\ntoken"))), Launch::Running),
            "a token that isn't one line still opens the window"
        );
        assert!(
            matches!(again(Start::Background), Launch::Running),
            "a login start only finds out"
        );
        assert_eq!(
            *opened.lock().unwrap(),
            [Some("token-1".to_owned()), None, None]
        );
        let mode = std::fs::metadata(&directory).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn a_stale_socket_does_not_stop_a_start() {
        let root = tempfile::tempdir().unwrap();
        drop(UnixListener::bind(root.path().join("app.sock")).unwrap());
        assert!(matches!(
            launch(root.path(), Start::Window(None)).unwrap(),
            Launch::First(_)
        ));
    }

    #[test]
    fn opening_while_the_first_quits_starts_a_new_one() {
        let root = tempfile::tempdir().unwrap();
        let (lock, opened, quitting) = first(root.path());
        quitting.store(true, Ordering::SeqCst);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(lock);
        });
        assert!(matches!(
            launch(root.path(), Start::Window(Some("t"))).unwrap(),
            Launch::First(_)
        ));
        assert!(opened.lock().unwrap().is_empty());
    }

    #[test]
    fn one_that_never_answers_is_an_error_not_a_hang() {
        let root = tempfile::tempdir().unwrap();
        let (_lock, _, quitting) = first(root.path());
        quitting.store(true, Ordering::SeqCst);
        assert!(
            launch_within(root.path(), Start::Window(None), Duration::from_millis(150)).is_err()
        );
    }
}
