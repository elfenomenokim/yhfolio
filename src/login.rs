//! Signing in: three sources of cookies, one saved session file. No cookie is ever printed or
//! put into an error.
use crate::{
    Config, Error, LoginFailure, Method, Paths, Result, Session, Window, client::now_ms,
    save_private,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

/// Where the cookies of a signed-in person are taken from.
pub enum CookieSource {
    /// A Chrome profile connected to the OpenCLI extension.
    OpenCli(OpenCli),
    /// A browser window of this tool's own, where the person signs in.
    Window(Window),
    /// A cookies.txt (Netscape) or JSON export.
    File(PathBuf),
}

impl CookieSource {
    pub fn method(&self) -> Method {
        match self {
            Self::OpenCli(_) => Method::Opencli,
            Self::Window(_) => Method::Window,
            Self::File(_) => Method::File,
        }
    }
}

/// The `opencli` command and its local daemon.
pub struct OpenCli {
    pub command: PathBuf,
    pub daemon: String,
}

impl Default for OpenCli {
    fn default() -> Self {
        Self {
            // npm installs a .cmd shim on Windows, which is not found by its bare name.
            command: if cfg!(windows) {
                "opencli.cmd".into()
            } else {
                "opencli".into()
            },
            daemon: "http://127.0.0.1:19825/command".to_owned(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct LoginReport {
    pub profile: String,
    pub method: Method,
    /// How many cookies were saved.
    pub cookies: usize,
}

/// The source to sign in from: the method asked for, else `file` when a file is given, else the one
/// of the profile's last sign-in, else the configured one. A `file` source without a path uses the
/// remembered or the configured one.
pub fn cookie_source(
    paths: &Paths,
    config: &Config,
    profile: &str,
    asked: Option<Method>,
    file: Option<&Path>,
) -> Result<CookieSource> {
    let saved = saved_method(paths, profile);
    let method = asked
        .or_else(|| file.is_some().then_some(Method::File))
        .or_else(|| saved.as_ref().map(|(method, _)| *method))
        .unwrap_or_else(|| config.method(profile));
    if file.is_some() && method != Method::File {
        return Err("--file only goes with --with file".into());
    }
    Ok(match method {
        Method::Opencli => CookieSource::OpenCli(OpenCli::default()),
        Method::Window => CookieSource::Window(Window {
            browser: config.browser.clone(),
            ..Window::default()
        }),
        Method::File => CookieSource::File(
            file.map(Path::to_owned)
                .or_else(|| saved.and_then(|(_, file)| file))
                .or_else(|| config.profiles.get(profile).and_then(|p| p.file.clone()))
                .ok_or("the file method needs --file PATH")?,
        ),
    })
}

/// Takes the cookies from `source` and saves them as the session of `profile`.
/// `progress` gets the short notes a waiting person should see.
pub fn login(
    paths: &Paths,
    profile: &str,
    source: &CookieSource,
    progress: &mut dyn FnMut(&str),
) -> Result<LoginReport> {
    let session = paths.session_file(profile)?;
    paths.state()?;
    let mut remembered = None;
    let kept = match source {
        CookieSource::OpenCli(opencli) => from_opencli(opencli, profile)?,
        CookieSource::Window(window) => window.sign_in(paths, profile, progress)?,
        CookieSource::File(path) => {
            let (cookies, path) = from_file(path)?;
            remembered = Some(path);
            cookies
        }
    };
    let count = kept.len();
    let mut file = json!({"profile": profile, "captured_ms": now_ms(),
        "method": source.method().name(), "cookies": kept});
    if let Some(path) = remembered {
        file["source"] = json!(path);
    }
    save_private(&session, &file.to_string())?;
    Ok(LoginReport {
        profile: profile.to_owned(),
        method: source.method(),
        cookies: count,
    })
}

/// Like [`login`], for a sign-in window that may not be needed: cookies kept from an earlier window
/// are only good while Yahoo accepts them. When it does not, the window opens after all.
pub fn login_checked(
    paths: &Paths,
    config: &Config,
    profile: &str,
    source: &mut CookieSource,
    stub: Option<&str>,
    progress: &mut dyn FnMut(&str),
) -> Result<LoginReport> {
    let mut shown = false;
    let report = login(paths, profile, source, &mut |note| {
        shown = true;
        progress(note);
    })?;
    let CookieSource::Window(window) = source else {
        return Ok(report);
    };
    if shown {
        return Ok(report);
    }
    let asked = Session::open_at(paths, config, profile, stub).and_then(|mut s| s.portfolios());
    if !matches!(asked, Err(Error::SignedOut(_))) {
        return Ok(report);
    }
    window.fresh = true;
    login(paths, profile, source, progress)
}

/// The method of the profile's last sign-in, with the export it read for `file`.
pub fn saved_method(paths: &Paths, profile: &str) -> Option<(Method, Option<PathBuf>)> {
    let text = std::fs::read_to_string(paths.session_file(profile).ok()?).ok()?;
    let saved: Value = serde_json::from_str(&text).ok()?;
    let method = saved["method"].as_str()?.parse().ok()?;
    Some((method, saved["source"].as_str().map(PathBuf::from)))
}

/// Only what a browser would send to the API host is kept.
pub(crate) fn sent_to_api(cookie: &Value) -> bool {
    let domain = cookie["domain"]
        .as_str()
        .unwrap_or("")
        .trim_start_matches('.');
    matches!(domain, "yahoo.com" | "finance.yahoo.com")
        && cookie["path"].as_str().unwrap_or("/") == "/"
}

/// A name or value that would break the request's Cookie header is left out.
fn fits_a_header(cookie: &Value) -> bool {
    ["name", "value"].iter().all(|field| {
        cookie[*field]
            .as_str()
            .is_some_and(|t| !t.contains(';') && !t.chars().any(char::is_control))
    })
}

/// The cookies to keep, or `None` without the two that make a sign-in.
pub(crate) fn signed_in(jar: Vec<Value>) -> Option<Vec<Value>> {
    let kept: Vec<Value> = jar
        .into_iter()
        .filter(|c| sent_to_api(c) && fits_a_header(c))
        .collect();
    ["T", "Y"]
        .iter()
        .all(|n| kept.iter().any(|c| c["name"] == *n))
        .then_some(kept)
}

/// Takes the yahoo.com cookies of a Chrome profile through the local OpenCLI daemon.
fn from_opencli(source: &OpenCli, profile: &str) -> Result<Vec<Value>> {
    let session = format!("yhfolio-{}", now_ms());
    let opencli = |args: &[&str]| -> Result<Value> {
        let out = Command::new(&source.command).args(args).output()?;
        let value: Value = serde_json::from_slice(&out.stdout)?;
        Ok(value.get("data").cloned().unwrap_or(value))
    };
    let profiles = opencli(&["profile", "list"])?;
    let context = profiles["profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["alias"] == profile && p["connected"] == true)
        .and_then(|p| p["contextId"].as_str())
        .ok_or("that Chrome profile is not connected")?
        .to_owned();
    let base = [
        "--profile",
        profile,
        "browser",
        "--session",
        &session,
        "tab",
    ];
    let opened = opencli(&[&base[..], &["new", "https://finance.yahoo.com/robots.txt"]].concat())?;
    let page = opened["page"]
        .as_str()
        .ok_or("Chrome opened no tab")?
        .to_owned();
    let answer = (|| -> Result<Value> {
        let body = json!({"id": session, "action": "cookies", "surface": "browser", "session": session,
            "contextId": context, "windowMode": "background", "timeout": 20, "page": page, "domain": "yahoo.com"});
        let mut response = ureq::post(&source.daemon)
            .header("Content-Type", "application/json")
            .header("X-OpenCLI", "1")
            .send(body.to_string())?;
        Ok(serde_json::from_str(
            &response.body_mut().read_to_string()?,
        )?)
    })();
    let _ = opencli(&[&base[..], &["close", &page]].concat());
    let jar: Vec<Value> = answer?["data"].as_array().cloned().unwrap_or_default();
    signed_in(jar).ok_or_else(|| {
        Error::Login(
            LoginFailure::NotSignedIn,
            "that Chrome profile is not signed in to Yahoo".to_owned(),
        )
    })
}

/// One line of a Netscape cookies.txt: domain, subdomains, path, secure, expiry, name, value.
fn netscape_line(line: &str) -> Option<Value> {
    let line = match line.strip_prefix("#HttpOnly_") {
        Some(rest) => rest,
        None if line.starts_with('#') => return None,
        None => line,
    };
    let part: Vec<&str> = line.trim_end_matches('\r').split('\t').collect();
    let [domain, _, path, _, expires, name, value] = part[..] else {
        return None;
    };
    Some(
        json!({"domain": domain, "path": path, "expires": expires.parse::<f64>().ok()?,
        "name": name, "value": value}),
    )
}

/// The cookies of an export, in either format; `None` when it is neither.
fn parse_export(text: &str) -> Option<Vec<Value>> {
    let text = text.trim_start_matches('\u{feff}');
    if text.trim_start().starts_with(['[', '{']) {
        let value: Value = serde_json::from_str(text).ok()?;
        let list = value.as_array().or_else(|| value["cookies"].as_array())?;
        return Some(list.clone());
    }
    let cookies: Vec<Value> = text.lines().filter_map(netscape_line).collect();
    (!cookies.is_empty()).then_some(cookies)
}

/// Browser exports call the expiry `expires` or `expirationDate`; 0 and -1 mean a session cookie.
fn expired(cookie: &Value, now_s: f64) -> bool {
    cookie["expirationDate"]
        .as_f64()
        .or_else(|| cookie["expires"].as_f64())
        .is_some_and(|at| at > 0.0 && at < now_s)
}

fn from_file(path: &Path) -> Result<(Vec<Value>, PathBuf)> {
    let shown = path.display();
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read the cookie file {shown}: {e}"))?;
    let now_s = std::time::Duration::from_millis(now_ms())
        .as_secs_f64()
        .floor();
    let mut jar = parse_export(&text)
        .ok_or_else(|| format!("{shown} is neither a cookies.txt nor a JSON cookie export"))?;
    jar.retain(|c| !expired(c, now_s));
    let kept = signed_in(jar).ok_or_else(|| {
        Error::Login(
            LoginFailure::NotSignedIn,
            format!(
                "{shown} holds no current Yahoo sign-in (cookies T and Y of yahoo.com): sign in, then export again"
            ),
        )
    })?;
    Ok((kept, std::path::absolute(path)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_of_other_hosts_stay_home() {
        assert!(sent_to_api(&json!({"domain": ".yahoo.com", "path": "/"})));
        assert!(!sent_to_api(
            &json!({"domain": "login.yahoo.com", "path": "/"})
        ));
        assert!(!sent_to_api(&json!({"domain": ".yahoo.com", "path": "/x"})));
        assert!(!sent_to_api(
            &json!({"domain": "notyahoo.com", "path": "/"})
        ));
    }

    #[test]
    fn both_export_formats_are_read() {
        let netscape = "# Netscape HTTP Cookie File\r\n\
            #HttpOnly_.yahoo.com\tTRUE\t/\tTRUE\t4000000000\tT\ta\r\n\
            .yahoo.com\tTRUE\t/\tFALSE\t0\tY\tb\r\n\
            .google.com\tTRUE\t/\tTRUE\t4000000000\tSID\tc\r\n\
            .yahoo.com\tTRUE\t/\tTRUE\t10\tOLD\td\r\n";
        let mut jar = parse_export(netscape).unwrap_or_default();
        assert_eq!(jar.len(), 4);
        jar.retain(|c| !expired(c, 100.0));
        let kept = signed_in(jar).unwrap_or_default();
        assert_eq!(kept.len(), 2);
        let json_export = r#"[{"name":"T","value":"a","domain":".yahoo.com","path":"/","expirationDate":4000000000.5},
            {"name":"Y","value":"b","domain":".yahoo.com","path":"/","expires":-1}]"#;
        assert_eq!(
            parse_export(json_export)
                .and_then(signed_in)
                .map(|c| c.len()),
            Some(2)
        );
        assert!(parse_export("just text").is_none());
        assert!(parse_export("{\"a\": 1}").is_none());
    }
}
