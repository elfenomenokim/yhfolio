//! The sign-in window: the installed browser with a data folder of this tool's own, in two steps.
//!
//! 1. The person signs in, in an ordinary window: no debugging port and no automation switch,
//!    which is what sign-in providers refuse.
//! 2. That browser is closed, and the same folder is opened headless with a DevTools port on
//!    127.0.0.1, only to read the cookies. No web page is opened in this step.
//!
//! Nothing about the browser is hidden or faked.
use crate::{
    Error, LoginFailure, Paths, Result,
    cdp::Cdp,
    client::{encoded, now_ms},
    files::private_dir,
    login::signed_in,
};
use serde_json::Value;
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

pub const DEFAULT_WAIT_SECONDS: u64 = 300;
const SIGN_IN: &str = "https://login.yahoo.com/";
/// Where Yahoo sends a person after signing in.
const SIGNED_IN: &str = "https://finance.yahoo.com/portfolios";

pub struct Window {
    /// The browser to start; found by itself when absent.
    pub browser: Option<PathBuf>,
    /// The sign-in page; `.done` is added to it.
    pub url: String,
    /// The page a finished sign-in leads to.
    pub done: String,
    /// How long to wait for the sign-in.
    pub wait: Duration,
    /// Forget the window's earlier sign-in first.
    pub fresh: bool,
    /// Without a visible window in the first step, for tests.
    pub headless: bool,
    /// Further browser arguments for both steps, for tests.
    pub extra_args: Vec<String>,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            browser: None,
            url: SIGN_IN.to_owned(),
            done: SIGNED_IN.to_owned(),
            wait: Duration::from_secs(DEFAULT_WAIT_SECONDS),
            fresh: false,
            headless: false,
            extra_args: Vec::new(),
        }
    }
}

fn places() -> Vec<PathBuf> {
    let mut places = Vec::new();
    if cfg!(target_os = "macos") {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let roots = [Some(PathBuf::from("/")), home];
        for root in roots.into_iter().flatten() {
            for app in ["Google Chrome", "Microsoft Edge", "Chromium"] {
                places.push(root.join(format!("Applications/{app}.app/Contents/MacOS/{app}")));
            }
        }
    } else if cfg!(windows) {
        let roots = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"];
        for app in [
            "Google/Chrome/Application/chrome.exe",
            "Microsoft/Edge/Application/msedge.exe",
            "Chromium/Application/chrome.exe",
        ] {
            for root in roots.iter().filter_map(std::env::var_os) {
                places.push(PathBuf::from(root).join(app));
            }
        }
    } else {
        let path = std::env::var_os("PATH").unwrap_or_default();
        for name in [
            "google-chrome",
            "google-chrome-stable",
            "microsoft-edge",
            "microsoft-edge-stable",
            "chromium",
            "chromium-browser",
        ] {
            places.extend(std::env::split_paths(&path).map(|dir| dir.join(name)));
        }
    }
    places
}

/// The installed Chrome, Edge or Chromium.
pub fn find_browser() -> Option<PathBuf> {
    places().into_iter().find(|p| p.is_file())
}

fn failed(kind: LoginFailure, message: impl Into<String>) -> Error {
    Error::Login(kind, message.into())
}

/// The browser this tool started, and no other. Dropping it closes it.
struct Browser {
    child: Child,
    /// Only the reading step has a DevTools connection.
    cdp: Option<Cdp>,
}

impl Browser {
    fn exited(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    /// Asks the process to quit, as quitting it by hand would. Not with SIGTERM: Chrome takes
    /// that for the end of the computer's session and leaves in a hurry, and on a folder used
    /// before it then loses the cookies it had not written yet, the new sign-in among them.
    fn ask_to_quit(&self) {
        let pid = self.child.id().to_string();
        let mut ask = if cfg!(windows) {
            let mut ask = Command::new("taskkill");
            ask.args(["/PID", &pid]);
            ask
        } else {
            let mut ask = Command::new("kill");
            ask.args(["-INT", &pid]);
            ask
        };
        let _ = ask.stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        // Asked to close, the browser writes its cookies down; killed, it may not. Its process
        // id is only used while the child has not been waited for, so it is still ours.
        if !self.exited() {
            match &mut self.cdp {
                Some(cdp) => {
                    let _ = cdp.call("Browser.close");
                }
                None => self.ask_to_quit(),
            }
            let until = Instant::now() + Duration::from_secs(10);
            while !self.exited() && Instant::now() < until {
                sleep(Duration::from_millis(100));
            }
        }
        if !self.exited() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

/// Whether a browser still runs on this data folder, left by a run that was killed. Its lock names
/// the process; Windows keeps no such link.
fn still_open(data: &Path) -> bool {
    let Ok(holder) = fs::read_link(data.join("SingletonLock")) else {
        return false;
    };
    let holder = holder.to_string_lossy();
    let Some(pid) = holder.rsplit('-').next() else {
        return false;
    };
    Command::new("ps")
        .args(["-ww", "-o", "command=", "-p", pid])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("{}", data.display())))
}

/// Whether the browser's history holds a visit of `page`. Only read, never written. The address
/// also travels encoded inside the sign-in page's own address, which does not count; after `=` it
/// is a parameter of another address, which does not count either.
fn visited(data: &Path, page: &str) -> bool {
    let page = page.as_bytes();
    ["History", "History-journal", "History-wal"]
        .iter()
        .filter_map(|name| fs::read(data.join("Default").join(name)).ok())
        .any(|bytes| {
            bytes
                .windows(page.len())
                .enumerate()
                .any(|(at, found)| found == page && (at == 0 || bytes[at - 1] != b'='))
        })
}

/// macOS keeps a browser running after its last window is closed, so the window list is asked.
/// It needs no permission for the number, owner and size of a window.
const LIST_WINDOWS: &str = "ObjC.import('CoreGraphics'); function run(a) { const all = \
    ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo($.kCGWindowListOptionAll, 0))); \
    return all.filter(w => w.kCGWindowOwnerPID === Number(a[0]) && w.kCGWindowLayer === 0 && \
    w.kCGWindowBounds.Width >= 100 && w.kCGWindowBounds.Height >= 100) \
    .map(w => w.kCGWindowNumber + ':' + (w.kCGWindowIsOnscreen ? 1 : 0)).join(' '); }";

/// The number of each window of a process, and whether it is on screen; `None` when that cannot
/// be told. A minimized window is listed, off screen.
fn windows_of(pid: u32) -> Option<Vec<(u32, bool)>> {
    let out = Command::new("osascript")
        .args(["-l", "JavaScript", "-e", LIST_WINDOWS, &pid.to_string()])
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|out| out.status.success())?;
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .map(|window| {
            let (number, on_screen) = window.split_once(':')?;
            Some((number.parse().ok()?, on_screen == "1"))
        })
        .collect()
}

/// Sees the last window go: windows were on screen, and two lists in a row hold none of them.
/// Chrome keeps a hidden helper window after the person's own is closed, so a window counts only
/// once it has been on screen.
#[derive(Default)]
struct LastWindow {
    seen: Vec<u32>,
    empty: u32,
}

impl LastWindow {
    fn closed(&mut self, windows: Option<Vec<(u32, bool)>>) -> bool {
        let Some(windows) = windows else {
            return self.empty >= 2;
        };
        for (number, on_screen) in &windows {
            if *on_screen && !self.seen.contains(number) {
                self.seen.push(*number);
            }
        }
        if windows.iter().any(|(number, _)| self.seen.contains(number)) {
            self.empty = 0;
        } else if !self.seen.is_empty() {
            self.empty += 1;
        }
        self.empty >= 2
    }
}

/// The port the browser chose and the address of its own DevTools target.
fn debugging_port(file: &Path) -> Option<(u16, String)> {
    let text = fs::read_to_string(file).ok()?;
    let mut lines = text.lines();
    let port = lines.next()?.parse().ok()?;
    let path = lines.next().filter(|p| p.starts_with("/devtools/"))?;
    Some((port, path.to_owned()))
}

/// How the first step ended.
enum Ended {
    /// The history shows the page that follows a sign-in.
    SignedIn,
    Closed,
    TimedOut,
}

impl Window {
    fn timed_out(&self) -> Error {
        failed(
            LoginFailure::TimedOut,
            format!(
                "no Yahoo sign-in within {} seconds; run login again, or give more time with --wait SECONDS",
                self.wait.as_secs()
            ),
        )
    }

    fn program(&self) -> Result<PathBuf> {
        match &self.browser {
            Some(path) if path.is_file() => Ok(path.clone()),
            Some(path) => Err(failed(
                LoginFailure::NoBrowser,
                format!("no browser found at {}", path.display()),
            )),
            None => find_browser().ok_or_else(|| {
                failed(
                    LoginFailure::NoBrowser,
                    "no browser found: install Chrome, Edge or Chromium, or set \"browser\" in config.json",
                )
            }),
        }
    }

    /// The arguments of the first step. They never ask for a debugging port.
    fn sign_in_args(&self, data: &Path, page: &str) -> Vec<String> {
        let mut args = vec![
            format!("--user-data-dir={}", data.display()),
            "--no-first-run".to_owned(),
            "--no-default-browser-check".to_owned(),
            // Closing the last window ends the process where the system allows it.
            "--disable-background-mode".to_owned(),
        ];
        if self.headless {
            args.push("--headless=new".to_owned());
        }
        args.extend(self.extra_args.clone());
        let join = if self.url.contains('?') { '&' } else { '?' };
        args.push(format!("{}{join}.done={}", self.url, encoded(page)));
        args
    }

    /// The arguments of the second step: headless, with a port, on an empty page.
    fn reading_args(&self, data: &Path) -> Vec<String> {
        let mut args = vec![
            format!("--user-data-dir={}", data.display()),
            "--headless=new".to_owned(),
            "--remote-debugging-port=0".to_owned(),
            "--remote-debugging-address=127.0.0.1".to_owned(),
            "--no-first-run".to_owned(),
            "--no-default-browser-check".to_owned(),
        ];
        args.extend(self.extra_args.clone());
        args.push("about:blank".to_owned());
        args
    }

    fn start(program: &Path, args: Vec<String>) -> Result<Browser> {
        let child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Browser { child, cdp: None })
    }

    /// Step one: shows the sign-in page until the sign-in is seen, the window is closed or the
    /// time is up, then closes the browser.
    fn show(&self, program: &Path, data: &Path, progress: &mut dyn FnMut(&str)) -> Result<Ended> {
        // A fresh mark for this attempt, so that an earlier visit in the history cannot count.
        let page = format!("{}?pf={}", self.done, now_ms());
        let mut browser = Self::start(program, self.sign_in_args(data, &page))?;
        progress(&format!(
            "sign in to Yahoo in the browser window; it closes by itself, or close it when you are done (waiting up to {} seconds)",
            self.wait.as_secs()
        ));
        let watch_windows = cfg!(target_os = "macos") && !self.headless;
        let mut last_window = LastWindow::default();
        let started = Instant::now();
        loop {
            if browser.exited() {
                return Ok(Ended::Closed);
            }
            if visited(data, &page) {
                return Ok(Ended::SignedIn);
            }
            if watch_windows && last_window.closed(windows_of(browser.child.id())) {
                return Ok(Ended::Closed);
            }
            if started.elapsed() >= self.wait {
                return Ok(Ended::TimedOut);
            }
            sleep(Duration::from_millis(500));
        }
    }

    /// Step two: the yahoo.com cookies of the folder, or `None` without a sign-in.
    fn read(&self, program: &Path, data: &Path) -> Result<Option<Vec<Value>>> {
        let port_file = data.join("DevToolsActivePort");
        if port_file.exists() {
            fs::remove_file(&port_file)?;
        }
        let mut browser = Self::start(program, self.reading_args(data))?;
        let started = Instant::now();
        let (port, path) = loop {
            if let Some(found) = debugging_port(&port_file) {
                break found;
            }
            if browser.exited() || started.elapsed() >= Duration::from_secs(30) {
                return Err(
                    "the browser could not be started to read the sign-in; close a sign-in window left open for this profile and try again"
                        .into(),
                );
            }
            sleep(Duration::from_millis(100));
        };
        let cdp = browser.cdp.insert(Cdp::connect(port, &path)?);
        let jar = cdp.call("Storage.getCookies")?;
        Ok(signed_in(
            jar["cookies"].as_array().cloned().unwrap_or_default(),
        ))
    }

    pub(crate) fn sign_in(
        &self,
        paths: &Paths,
        profile: &str,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<Value>> {
        let program = self.program()?;
        let root = paths.state()?.join("browser");
        private_dir(&root)?;
        let lock = File::create(root.join(format!("{profile}.lock")))?;
        lock.try_lock()
            .map_err(|_| format!("a sign-in for {profile} is already running"))?;
        let data = root.join(profile);
        if still_open(&data) {
            return Err(failed(
                LoginFailure::WindowClosed,
                "a sign-in window of this profile is still open; close it and try again",
            ));
        }
        if self.fresh && data.exists() {
            fs::remove_dir_all(&data)?;
        }
        let used_before = data.join("Default").is_dir();
        private_dir(&data)?;
        // A sign-in that is still there needs no window.
        if used_before && let Some(kept) = self.read(&program, &data)? {
            return Ok(kept);
        }
        let ended = self.show(&program, &data, progress)?;
        // Read however the step ended: a sign-in may be there without having been seen.
        if let Some(kept) = self.read(&program, &data)? {
            return Ok(kept);
        }
        Err(match ended {
            Ended::TimedOut => self.timed_out(),
            Ended::Closed => failed(
                LoginFailure::WindowClosed,
                "the sign-in window was closed without a Yahoo sign-in; run login again, and keep \"Stay signed in\" on",
            ),
            Ended::SignedIn => failed(
                LoginFailure::NotSignedIn,
                "the window reached Yahoo Finance but kept no sign-in; run login again, and keep \"Stay signed in\" on",
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_in_window_has_no_debugging_port() {
        let window = Window::default();
        let data = Path::new("/data");
        let first = window.sign_in_args(data, "https://finance.yahoo.com/portfolios?pf=1");
        assert!(
            first.iter().all(|a| !a.contains("remote-debugging")
                && !a.contains("automation")
                && !a.contains("headless")),
            "{first:?}"
        );
        assert_eq!(
            first.last().map(String::as_str),
            Some(
                "https://login.yahoo.com/?.done=https%3A%2F%2Ffinance.yahoo.com%2Fportfolios%3Fpf%3D1"
            )
        );
        let second = window.reading_args(data);
        assert!(second.contains(&"--headless=new".to_owned()));
        assert!(second.contains(&"--remote-debugging-port=0".to_owned()));
        assert_eq!(second.last().map(String::as_str), Some("about:blank"));
    }

    #[test]
    fn only_a_visit_counts_not_the_address_in_another() -> Result<()> {
        let data = std::env::temp_dir().join(format!("yhfolio-history-{}", now_ms()));
        fs::create_dir_all(data.join("Default"))?;
        let page = "https://finance.yahoo.com/portfolios?pf=7";
        let history = data.join("Default/History");
        assert!(!visited(&data, page));
        fs::write(
            &history,
            format!("x?.done={} y?done={page} z", encoded(page)),
        )?;
        assert!(!visited(&data, page));
        fs::write(&history, format!("\0\x17{page}\0"))?;
        assert!(visited(&data, page));
        fs::remove_dir_all(data)?;
        Ok(())
    }

    #[test]
    fn a_window_that_was_there_and_is_gone_twice_is_closed() {
        let mut last = LastWindow::default();
        let helper = (9, false);
        for windows in [
            Some(vec![]),
            Some(vec![helper]),
            Some(vec![helper]),
            None,
            Some(vec![(1, true), helper]),
            Some(vec![helper]),
            // Minimized, then a second window.
            Some(vec![(1, false), helper]),
            Some(vec![(2, true), helper]),
            Some(vec![helper]),
            None,
        ] {
            assert!(!last.closed(windows.clone()), "{windows:?}");
        }
        assert!(last.closed(Some(vec![helper])));
    }

    /// Shows a real window in the background for a few seconds, so it is not run by default:
    /// `cargo test --lib -- --ignored`.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "opens a browser window"]
    fn a_closed_window_is_noticed_on_macos() -> Result<()> {
        if find_browser().as_deref()
            != Some(Path::new(
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            ))
        {
            return Ok(());
        }
        let data = std::env::temp_dir().join(format!("yhfolio-windows-{}", now_ms()));
        fs::create_dir_all(&data)?;
        let folder = format!("--user-data-dir={}", data.display());
        // `open -g` leaves the person's own window in front.
        Command::new("open")
            .args(["-g", "-n", "-a", "Google Chrome", "--args", &folder])
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--use-mock-keychain",
            ])
            .args(["--window-size=420,320"])
            .arg("data:text/html,<script>setTimeout(() => window.close(), 4000)</script>")
            .status()?;
        sleep(Duration::from_secs(1));
        let list = Command::new("ps")
            .args(["-axww", "-o", "pid=,command="])
            .output()?;
        let pid: u32 = String::from_utf8_lossy(&list.stdout)
            .lines()
            .find(|l| l.contains(&folder) && !l.contains("--type=") && !l.contains("open -g"))
            .and_then(|l| l.split_whitespace().next()?.parse().ok())
            .ok_or("the browser did not start")?;
        let mut last = LastWindow::default();
        let noticed = (0..30).any(|_| {
            sleep(Duration::from_millis(500));
            last.closed(windows_of(pid))
        });
        let running = Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()?;
        let _ = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()?;
        sleep(Duration::from_secs(2));
        let _ = fs::remove_dir_all(data);
        assert!(!last.seen.is_empty(), "no window was ever on screen");
        assert!(noticed, "the closed window went unnoticed");
        assert!(running.success(), "the process ended with its window");
        Ok(())
    }
}
