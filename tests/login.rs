//! The three sources of a sign-in against local fixtures, with their failures. Nothing here
//! reaches Yahoo: the window test's browser resolves every name to a server in this process.
mod support;

use rustls::{
    ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use serde_json::{Value, json};
#[cfg(unix)]
use std::process::Stdio;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::Command as Process,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use support::{Faults, Home, SECRET, Stub};
use yhfolio::{CookieSource, Error, LoginFailure, Paths, Window, find_browser, login};
#[cfg(unix)]
use yhfolio::{Method, saved_method};

const BIN: &str = env!("CARGO_BIN_EXE_yhfolio");

/// Answers one request with what `page` makes of its path.
fn answer(mut stream: impl Read + Write, page: fn(&str) -> (&'static str, String)) {
    let mut reader = BufReader::new(&mut stream);
    let (mut first, mut length) = (String::new(), 0);
    if reader.read_line(&mut first).unwrap_or(0) == 0 {
        return;
    }
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
            break;
        }
        let header = header.to_ascii_lowercase();
        if let Some(value) = header.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let _ = reader.read_exact(&mut vec![0; length]);
    let (headers, body) = page(first.split_whitespace().nth(1).unwrap_or("/"));
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
}

/// A web server on this computer, with TLS when `tls` is given.
fn serve(page: fn(&str) -> (&'static str, String), tls: Option<Arc<ServerConfig>>) -> u16 {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in server.incoming().flatten() {
            let tls = tls.clone();
            std::thread::spawn(move || match tls {
                Some(config) => {
                    let connection = ServerConnection::new(config).unwrap();
                    answer(StreamOwned::new(connection, stream), page);
                }
                None => answer(stream, page),
            });
        }
    });
    port
}

/// A certificate made for this run and thrown away with it; `None` without `openssl`.
fn throwaway_tls(home: &Home) -> Option<Arc<ServerConfig>> {
    let (key, cert) = (home.path().join("key.pem"), home.path().join("cert.pem"));
    let made = std::process::Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "1",
            "-subj",
            "/CN=fixture",
        ])
        .arg("-keyout")
        .arg(&key)
        .arg("-out")
        .arg(&cert)
        .output()
        .is_ok_and(|o| o.status.success());
    if !made {
        return None;
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .ok()?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from_pem_file(cert).ok()?],
            PrivateKeyDer::from_pem_file(key).ok()?,
        )
        .ok()?;
    Some(Arc::new(config))
}

fn session(home: &Home, profile: &str) -> Value {
    let path = home
        .path()
        .join(format!(".local/state/yhfolio/{profile}.json"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn names(session: &Value) -> Vec<String> {
    let mut names: Vec<String> = session["cookies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap().to_owned())
        .collect();
    names.sort();
    names
}

/// Runs the command and returns its exit code and all it printed, which never holds a cookie.
fn cli(home: &Home, stub: &str, args: &[&str]) -> (i32, String) {
    let out = home.run(BIN, stub, args);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!text.contains(SECRET), "a cookie was printed: {text}");
    (out.status.code().unwrap_or(-1), text)
}

fn netscape(rows: &[(&str, &str)]) -> String {
    rows.iter()
        .map(|(domain, name)| {
            format!("#HttpOnly_{domain}\tTRUE\t/\tTRUE\t4000000000\t{name}\t{SECRET}\n")
        })
        .collect()
}

#[test]
fn a_cookie_file_is_a_sign_in() {
    let home = Home::empty();
    let stub = "http://127.0.0.1:9";
    let signed = netscape(&[
        (".yahoo.com", "T"),
        (".yahoo.com", "Y"),
        (".google.com", "SID"),
        ("login.yahoo.com", "AS"),
    ]);
    home.put("cookies.txt", &signed);
    let (code, text) = cli(
        &home,
        stub,
        &["login", "--with", "file", "--file", "cookies.txt"],
    );
    assert_eq!(
        (code, text.as_str()),
        (0, "signed in to Yahoo; saved for the profile default\n")
    );
    let saved = session(&home, "default");
    assert_eq!(names(&saved), ["T", "Y"]);
    assert_eq!(saved["method"], "file");

    // The method and the path are remembered: a plain login reads the export again.
    home.put(
        "cookies.txt",
        &format!("{signed}{}", netscape(&[(".finance.yahoo.com", "PRF")])),
    );
    let (code, text) = cli(&home, stub, &["login"]);
    assert_eq!(
        (code, text.as_str()),
        (0, "signed in to Yahoo; saved for the profile default\n")
    );

    let export = json!([
        {"name": "T", "value": SECRET, "domain": ".yahoo.com", "path": "/", "expirationDate": 4000000000u64},
        {"name": "Y", "value": SECRET, "domain": ".yahoo.com", "path": "/"}]);
    home.put("export.json", &export.to_string());
    let (code, text) = cli(
        &home,
        stub,
        &["--profile", "two", "login", "--file", "export.json"],
    );
    assert_eq!(
        (code, text.as_str()),
        (0, "signed in to Yahoo; saved for the profile two\n")
    );

    let before = session(&home, "default");
    home.put("old.txt", &signed.replace("4000000000", "1000"));
    home.put("garbage.txt", &format!("T={SECRET}; Y={SECRET}"));
    for (file, wanted) in [
        ("old.txt", "holds no current Yahoo sign-in"),
        (
            "garbage.txt",
            "neither a cookies.txt nor a JSON cookie export",
        ),
        ("absent.txt", "cannot read the cookie file absent.txt"),
    ] {
        let (code, text) = cli(&home, stub, &["login", "--file", file]);
        assert!(code == 1 && text.contains(wanted), "{file}: {text}");
    }
    assert_eq!(session(&home, "default"), before);

    let (code, text) = cli(&home, stub, &["login", "--file", "old.txt", "--json"]);
    let doc: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        (code, doc["error"]["code"].as_str()),
        (1, Some("not_signed_in"))
    );
    let (_, text) = cli(&home, stub, &["login", "--json"]);
    let doc: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        doc["data"]["login"],
        json!({"profile": "default", "method": "file", "cookies": 3})
    );

    let (_, text) = cli(
        &home,
        stub,
        &["--profile", "three", "login", "--with", "file"],
    );
    assert!(text.contains("needs --file PATH"), "{text}");
    let (_, text) = cli(
        &home,
        stub,
        &["login", "--with", "window", "--file", "cookies.txt"],
    );
    assert!(text.contains("--file only goes with --with file"), "{text}");

    // A configured method and path work without flags.
    home.put(
        ".config/yhfolio/config.json",
        r#"{"profiles": {"set": {"login": "file", "file": "export.json"}}}"#,
    );
    let (code, text) = cli(&home, stub, &["--profile", "set", "login"]);
    assert_eq!(
        (code, text.as_str()),
        (0, "signed in to Yahoo; saved for the profile set\n")
    );

    // What to do when Yahoo ends the session depends on how it was taken.
    let ended = Stub::start(Faults {
        status: Some(401),
        ..Faults::default()
    });
    let (_, text) = cli(&home, &ended.url, &["list"]);
    assert!(
        text.contains("export the cookies again, then run login"),
        "{text}"
    );
}

#[test]
fn nothing_set_means_the_window_and_a_missing_browser_is_said() {
    let home = Home::empty();
    home.put(
        ".config/yhfolio/config.json",
        r#"{"browser": "/no/such/browser"}"#,
    );
    let stub = "http://127.0.0.1:9";
    let (code, text) = cli(&home, stub, &["login"]);
    assert_eq!(
        (code, text.as_str()),
        (
            1,
            "yhfolio: no browser found at /no/such/browser\nInstall or open Chrome, Edge or Chromium, then try yhfolio login again.\n"
        )
    );
    let (_, text) = cli(&home, stub, &["login", "--json"]);
    let doc: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(doc["error"]["code"], "no_browser");
}

/// A stand-in for the `opencli` command, which is what this source runs.
#[cfg(unix)]
#[test]
fn opencli_takes_the_cookies_of_a_connected_profile() {
    use std::os::unix::fs::PermissionsExt;
    use yhfolio::OpenCli;

    fn signed_in(_: &str) -> (&'static str, String) {
        let cookie = |name: &str, domain: &str| json!({"name": name, "value": SECRET, "domain": domain, "path": "/"});
        let jar = json!({"data": [cookie("T", ".yahoo.com"), cookie("Y", ".yahoo.com"), cookie("AS", "login.yahoo.com")]});
        ("", jar.to_string())
    }
    fn signed_out(_: &str) -> (&'static str, String) {
        ("", r#"{"data": []}"#.to_owned())
    }

    let home = Home::empty();
    let paths = Paths::under_home(home.path());
    let script = home.path().join("opencli");
    home.put(
        "opencli",
        &format!(
            "#!/bin/sh\necho \"$@\" >> '{}/calls'\ncase \"$*\" in\n\
             'profile list') echo '{{\"data\":{{\"profiles\":[{{\"alias\":\"sample\",\"connected\":true,\"contextId\":\"c1\"}}]}}}}' ;;\n\
             *'tab new'*) echo '{{\"data\":{{\"page\":\"PAGE1\"}}}}' ;;\n\
             *) echo '{{}}' ;;\nesac\n",
            home.path().display()
        ),
    );
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let source = |port: u16| {
        CookieSource::OpenCli(OpenCli {
            command: script.clone(),
            daemon: format!("http://127.0.0.1:{port}/command"),
        })
    };

    let report = login(
        &paths,
        "sample",
        &source(serve(signed_in, None)),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!((report.cookies, report.method), (2, Method::Opencli));
    assert_eq!(names(&session(&home, "sample")), ["T", "Y"]);
    let calls = std::fs::read_to_string(home.path().join("calls")).unwrap();
    assert!(calls.trim_end().ends_with("tab close PAGE1"), "{calls}");

    let refused = login(
        &paths,
        "sample",
        &source(serve(signed_out, None)),
        &mut |_| {},
    )
    .unwrap_err();
    assert!(matches!(
        refused,
        Error::Login(LoginFailure::NotSignedIn, _)
    ));
    assert_eq!(
        refused.to_string(),
        "that Chrome profile is not signed in to Yahoo"
    );
    let other = login(&paths, "nobody", &source(9), &mut |_| {}).unwrap_err();
    assert_eq!(other.to_string(), "that Chrome profile is not connected");
}

fn decoded(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some((before, after)) = rest.split_once('%') {
        out += before;
        out.push(u8::from_str_radix(&after[..2], 16).unwrap() as char);
        rest = &after[2..];
    }
    out + rest
}

/// The paths asked of the sign-in pages, to tell what a step loaded.
static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A made-up Yahoo: what a real sign-in sets, and one cookie that must stay behind.
fn sign_in_pages(path: &str) -> (&'static str, String) {
    ASKED.lock().unwrap().push(path.to_owned());
    const SIGNED: &str = "Set-Cookie: T=s3cr3t-cookie-value; Domain=.yahoo.com; Path=/; Max-Age=3600\r\n\
        Set-Cookie: Y=s3cr3t-cookie-value; Domain=.yahoo.com; Path=/; Max-Age=3600\r\n\
        Set-Cookie: AS=s3cr3t-cookie-value; Path=/; Max-Age=3600\r\n";
    // "/signs-in" and the real sign-in address send the person on to `.done`.
    let done = path
        .split_once(".done=")
        .filter(|(page, _)| *page == "/signs-in?" || *page == "/?")
        .map(|(_, done)| decoded(done));
    match done {
        Some(done) => {
            let body = format!("<script>location.replace({})</script>", json!(done));
            (SIGNED, body)
        }
        None if path.starts_with("/signs-in-and-stays") => (SIGNED, "signed in".to_owned()),
        None => ("", "waiting for a person".to_owned()),
    }
}

#[cfg(unix)]
fn asked_since(mark: usize, start: &str) -> usize {
    ASKED.lock().unwrap()[mark..]
        .iter()
        .filter(|p| p.starts_with(start))
        .count()
}

/// Browser arguments that send every name to the server in this process, and nowhere else.
fn local_only(port: u16) -> Vec<String> {
    vec![
        format!("--host-resolver-rules=MAP * 127.0.0.1:{port}, EXCLUDE 127.0.0.1"),
        "--no-proxy-server".to_owned(),
        "--ignore-certificate-errors".to_owned(),
        "--use-mock-keychain".to_owned(),
        "--password-store=basic".to_owned(),
    ]
}

/// A stand-in for the browser that writes down how it was started, one line per start, and then
/// becomes the real one. `before` goes in front of the tool's own arguments.
#[cfg(unix)]
fn recording_browser(home: &Home, name: &str, before: &[String]) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let quoted = |text: &str| format!("'{text}'");
    let extra: Vec<String> = before.iter().map(|a| quoted(a)).collect();
    let log = home.path().join(format!("{name}.log"));
    home.put(
        name,
        &format!(
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\t' \"$a\"; done >> {log}\necho >> {log}\nexec {real} {extra} \"$@\"\n",
            log = quoted(&log.display().to_string()),
            real = quoted(&find_browser().unwrap().display().to_string()),
            extra = extra.join(" "),
        ),
    );
    let script = home.path().join(name);
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    script
}

#[cfg(unix)]
fn starts(home: &Home, name: &str) -> Vec<Vec<String>> {
    std::fs::read_to_string(home.path().join(format!("{name}.log")))
        .unwrap_or_default()
        .lines()
        .map(|l| l.split_terminator('\t').map(str::to_owned).collect())
        .collect()
}

/// The main process of a browser that runs on this data folder; its helpers have a `--type`.
#[cfg(unix)]
fn browser_on(data: &Path) -> Option<String> {
    let folder = format!("--user-data-dir={}", data.display());
    let list = Process::new("ps")
        .args(["-axww", "-o", "pid=,command="])
        .output()
        .unwrap();
    String::from_utf8_lossy(&list.stdout)
        .lines()
        .find(|l| l.contains(&folder) && !l.contains("--type="))
        .and_then(|l| l.split_whitespace().next())
        .map(str::to_owned)
}

#[cfg(unix)]
fn gone(data: &Path) -> bool {
    (0..100).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        browser_on(data).is_none()
    })
}

/// Stands in for a person closing the window a few seconds in: these windows are headless, so
/// the browser is quit instead, the way a user quit is (SIGINT).
#[cfg(unix)]
fn close_after(data: PathBuf, seconds: u64) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(seconds));
        let pid = browser_on(&data).expect("no window to close");
        let _ = Process::new("kill").args(["-INT", &pid]).status();
    })
}

#[cfg(unix)]
#[test]
fn the_window_signs_in_without_a_port_and_reads_afterwards() {
    if find_browser().is_none() {
        eprintln!("skipped: no Chrome, Edge or Chromium on this computer");
        return;
    }
    let home = Home::empty();
    let Some(tls) = throwaway_tls(&home) else {
        eprintln!("skipped: openssl is needed for the local sign-in page");
        return;
    };
    let port = serve(sign_in_pages, Some(tls));
    let paths = Paths::under_home(home.path());
    let data = paths.state_dir.join("browser/default");
    let browser = recording_browser(&home, "browser", &[]);
    let window = |page: &str, wait: u64, fresh: bool| {
        CookieSource::Window(Window {
            browser: Some(browser.clone()),
            url: format!("https://pf-test.yahoo.com{page}"),
            // A path of this test alone: the tests share the list of what was asked.
            done: "https://pf-test.yahoo.com/landing".to_owned(),
            wait: Duration::from_secs(wait),
            fresh,
            headless: true,
            extra_args: local_only(port),
        })
    };
    let shown = |notes: &[String]| notes.iter().any(|n| n.contains("sign in to Yahoo"));

    // The sign-in is seen in the history, long before the wait is over.
    let mut notes = Vec::new();
    let mut port_in_first_step = None;
    let started = Instant::now();
    let report = login(
        &paths,
        "default",
        &window("/signs-in", 90, false),
        &mut |note| {
            notes.push(note.to_owned());
            std::thread::sleep(Duration::from_secs(3));
            port_in_first_step = Some(data.join("DevToolsActivePort").exists());
        },
    )
    .unwrap();
    assert!(started.elapsed() < Duration::from_secs(60), "not noticed");
    assert_eq!((report.cookies, report.method), (2, Method::Window));
    assert_eq!(names(&session(&home, "default")), ["T", "Y"]);
    assert_eq!(
        saved_method(&paths, "default"),
        Some((Method::Window, None))
    );
    assert!(shown(&notes), "{notes:?}");
    assert_eq!(port_in_first_step, Some(false));
    assert!(gone(&data), "the browser was left open");

    let ran = starts(&home, "browser");
    assert_eq!(ran.len(), 2, "{ran:?}");
    let (first, second) = (&ran[0], &ran[1]);
    assert!(
        first
            .iter()
            .all(|a| !a.contains("remote-debugging") && !a.contains("enable-automation")),
        "{first:?}"
    );
    assert!(
        first
            .last()
            .unwrap()
            .contains("/signs-in?.done=https%3A%2F%2F")
    );
    assert!(second.contains(&"--headless=new".to_owned()));
    assert!(second.contains(&"--remote-debugging-port=0".to_owned()));
    assert!(second.contains(&"--remote-debugging-address=127.0.0.1".to_owned()));
    assert_eq!(second.last().unwrap(), "about:blank");
    // The reading step opened no page: each was asked for once, by the window.
    assert_eq!(
        (asked_since(0, "/signs-in?"), asked_since(0, "/landing")),
        (1, 1)
    );

    // A sign-in that is still valid needs no window.
    let mark = ASKED.lock().unwrap().len();
    let mut notes = Vec::new();
    let report = login(
        &paths,
        "default",
        &window("/nothing", 30, false),
        &mut |note| {
            notes.push(note.to_owned());
        },
    )
    .unwrap();
    assert_eq!(report.cookies, 2);
    assert!(!shown(&notes), "{notes:?}");
    assert_eq!(starts(&home, "browser").len(), 3);
    assert_eq!(asked_since(mark, "/nothing"), 0);

    // Unless Yahoo ended it: then the window opens after all.
    let config = yhfolio::Config::default();
    let checked = |status: Option<u16>, page: &str| {
        let yahoo = Stub::start(Faults {
            status,
            ..Faults::default()
        });
        let mut notes = Vec::new();
        let report = yhfolio::login_checked(
            &paths,
            &config,
            "default",
            &mut window(page, 90, false),
            Some(&yahoo.url),
            &mut |note| notes.push(note.to_owned()),
        );
        assert_eq!(report.unwrap().cookies, 2);
        shown(&notes)
    };
    assert!(!checked(None, "/nothing"));
    assert!(checked(Some(401), "/signs-in"));

    // --fresh forgets it; nobody signs in before the time is up.
    let late = login(&paths, "default", &window("/nothing", 5, true), &mut |_| {}).unwrap_err();
    assert!(
        matches!(late, Error::Login(LoginFailure::TimedOut, _)),
        "{late}"
    );
    assert!(late.to_string().contains("within 5 seconds"), "{late}");
    assert!(gone(&data), "the browser was left open");

    // A sign-in that the history never shows is still read after the time is up: the tool quits
    // the browser itself. The folder is one used before, where a hurried quit would lose it.
    let report = login(
        &paths,
        "default",
        &window("/signs-in-and-stays", 6, false),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(report.cookies, 2);

    // Nobody signs in and the person closes the window; the folder is kept.
    let before = session(&home, "default");
    let person = close_after(data.clone(), 4);
    let closed = login(
        &paths,
        "default",
        &window("/nothing", 30, true),
        &mut |_| {},
    )
    .unwrap_err();
    person.join().unwrap();
    assert!(
        matches!(closed, Error::Login(LoginFailure::WindowClosed, _)),
        "{closed}"
    );
    assert!(closed.to_string().contains("was closed"), "{closed}");
    assert!(data.join("Default").is_dir());
    assert_eq!(session(&home, "default"), before);

    // The same when the person closes the window, again on a folder used before.
    let person = close_after(data.clone(), 5);
    let report = login(
        &paths,
        "default",
        &window("/signs-in-and-stays", 30, false),
        &mut |_| {},
    )
    .unwrap();
    person.join().unwrap();
    assert_eq!(report.cookies, 2);
    assert!(gone(&data), "the browser was left open");
    assert!(
        starts(&home, "browser")
            .iter()
            .filter(|args| !args.contains(&"about:blank".to_owned()))
            .all(|args| args.iter().all(|a| !a.contains("remote-debugging"))),
        "a sign-in window had a debugging port"
    );
}

/// The command as a person runs it, with its own sign-in address: only the browser is stood in
/// for, so that every name leads here and no window is shown.
#[cfg(unix)]
#[test]
fn the_command_signs_in_and_ctrl_c_closes_the_window() {
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    if find_browser().is_none() {
        eprintln!("skipped: no Chrome, Edge or Chromium on this computer");
        return;
    }
    let home = Home::empty();
    let Some(tls) = throwaway_tls(&home) else {
        eprintln!("skipped: openssl is needed for the local sign-in page");
        return;
    };
    let headless = |port: u16| {
        let mut args = local_only(port);
        args.push("--headless=new".to_owned());
        args
    };
    let stub = "http://127.0.0.1:9";
    let use_browser = |path: &Path| {
        home.put(
            ".config/yhfolio/config.json",
            &json!({ "browser": path }).to_string(),
        );
    };

    let signs_in = serve(sign_in_pages, Some(tls.clone()));
    use_browser(&recording_browser(&home, "signs-in", &headless(signs_in)));
    let (code, text) = cli(&home, stub, &["login"]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("sign in to Yahoo in the browser window"),
        "{text}"
    );
    assert!(
        text.contains("signed in to Yahoo; saved for the profile default\n"),
        "{text}"
    );
    let first = &starts(&home, "signs-in")[0];
    assert!(
        first.last().unwrap().starts_with(
            "https://login.yahoo.com/?.done=https%3A%2F%2Ffinance.yahoo.com%2Fportfolios%3Fpf%3D"
        ),
        "{first:?}"
    );

    fn silent(_: &str) -> (&'static str, String) {
        ("", "waiting for a person".to_owned())
    }
    let never = serve(silent, Some(tls));
    use_browser(&recording_browser(&home, "never", &headless(never)));
    let mut tool = Process::new(BIN)
        .args(["--profile", "other", "login"])
        .env("HOME", home.path())
        .env("YHFOLIO_STUB", stub)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Its own group, as a command in a terminal has.
        .process_group(0)
        .spawn()
        .unwrap();
    let data = home.path().join(".local/state/yhfolio/browser/other");
    assert!(
        (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            browser_on(&data).is_some()
        }),
        "no window"
    );
    std::thread::sleep(Duration::from_secs(3));
    // Ctrl-C in a terminal reaches the whole group.
    let group = format!("-{}", tool.id());
    assert!(
        Process::new("kill")
            .args(["-INT", "--", &group])
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(tool.wait().unwrap().signal(), Some(2));
    assert!(gone(&data), "Ctrl-C left the browser open");
}

/// The main process of a browser that runs on this data folder.
#[cfg(windows)]
fn browser_on_windows(data: &Path) -> Option<String> {
    let script = "Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -and \
        $_.CommandLine.Contains($env:PF_DATA) -and $_.CommandLine -notmatch '--type=' -and \
        $_.Name -match 'chrome|msedge' } | ForEach-Object { $_.ProcessId }";
    let out = Process::new("powershell")
        .args(["-NoProfile", "-Command", script])
        .env("PF_DATA", data)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .map(str::to_owned)
}

/// Asks the window to close, as its close button does (WM_CLOSE).
#[cfg(windows)]
fn close_window_after(data: PathBuf, seconds: u64) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(seconds));
        let pid = browser_on_windows(&data).expect("no window to close");
        let _ = Process::new("taskkill").args(["/PID", &pid]).output();
    })
}

/// Real windows on a Windows desktop, for every installed browser: `cargo test --test login --
/// --ignored`. A window is needed because only a window can be asked to close there.
#[cfg(windows)]
#[test]
#[ignore = "opens browser windows"]
fn the_window_keeps_a_sign_in_on_windows() {
    let edge = PathBuf::from(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe");
    let mut browsers = vec![find_browser().expect("no browser")];
    if edge.is_file() && browsers[0] != edge {
        browsers.push(edge);
    }
    let certificate = Home::empty();
    let port = serve(
        sign_in_pages,
        Some(throwaway_tls(&certificate).expect("openssl is needed")),
    );
    for browser in browsers {
        eprintln!("{}", browser.display());
        let home = Home::empty();
        let paths = Paths::under_home(home.path());
        let folder = |profile: &str| paths.state_dir.join("browser").join(profile);
        let run = |profile: &str, page: &str, wait: u64| {
            let source = CookieSource::Window(Window {
                browser: Some(browser.clone()),
                url: format!("https://pf-test.yahoo.com{page}"),
                done: "https://pf-test.yahoo.com/landing".to_owned(),
                wait: Duration::from_secs(wait),
                extra_args: local_only(port),
                ..Window::default()
            });
            let (mut shown, started) = (false, Instant::now());
            let ended = login(&paths, profile, &source, &mut |_| shown = true);
            let left = browser_on_windows(&folder(profile));
            eprintln!(
                "  {profile} {page}: {:?} shown={shown} {:.1}s left={left:?}",
                ended
                    .as_ref()
                    .map(|r| r.cookies)
                    .map_err(ToString::to_string),
                started.elapsed().as_secs_f32()
            );
            assert!(left.is_none(), "a browser was left running");
            (ended, shown, started.elapsed())
        };

        let (ended, shown, took) = run("one", "/signs-in", 90);
        assert!(ended.is_ok() && shown && took < Duration::from_secs(60));
        assert_eq!(names(&session(&home, "one")), ["T", "Y"]);
        // Kept: no window the second time.
        let (ended, shown, _) = run("one", "/signs-in", 90);
        assert!(ended.is_ok() && !shown);

        // A folder used before without a sign-in, then with one.
        let (ended, _, _) = run("two", "/waits", 8);
        assert!(matches!(
            ended,
            Err(Error::Login(LoginFailure::TimedOut, _))
        ));
        let (ended, _, _) = run("two", "/signs-in", 90);
        assert!(ended.is_ok());

        // The person closes the window: without a sign-in, and after one that was not seen.
        let closing = close_window_after(folder("three"), 8);
        let (ended, _, took) = run("three", "/waits", 90);
        closing.join().unwrap();
        assert!(matches!(
            ended,
            Err(Error::Login(LoginFailure::WindowClosed, _))
        ));
        assert!(took < Duration::from_secs(45));
        let closing = close_window_after(folder("four"), 8);
        let (ended, _, _) = run("four", "/signs-in-and-stays", 90);
        closing.join().unwrap();
        assert!(ended.is_ok());
    }
}
