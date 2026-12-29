//! One signed-in Yahoo session. Every request goes through `send`: one at a time across all runs,
//! with a gap between them. A refusal stops the run and starts a rest period; nothing is retried.
use crate::{Error, Method, Paths, Result, WriteProgress, save_private};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const HOST: &str = "https://query1.finance.yahoo.com";
const AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/151.0.0.0 Safari/537.36";
const READ_GAP_MS: u64 = 1_500;
const WRITE_GAP_MS: u64 = 4_000;
/// Rest after the first, second and every later refusal in a row; an accepted answer starts over.
const REST_S: [u64; 3] = [120, 600, 1_800];
/// How long a dividend answer is used again.
const CHART_KEPT_MS: u64 = 6 * 3_600_000;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_millis() as u64)
}

/// A stand-in for Yahoo may only be on this computer: the session's cookies go to it.
fn is_local_stub(url: &str) -> bool {
    url.strip_prefix("http://127.0.0.1:")
        .is_some_and(|port| port.parse::<u16>().is_ok())
}

pub struct Client {
    host: String,
    read_gap: u64,
    write_gap: u64,
    /// Changes handed to the network, whether or not they were answered.
    pub changes_sent: AtomicU32,
    pub write_started: Option<Arc<AtomicBool>>,
    pub progress: WriteProgress,
    signed_out: String,
    agent: ureq::Agent,
    cookie: String,
    crumb: Option<String>,
    user: Option<String>,
    dir: PathBuf,
    lock: File,
}

impl Client {
    /// `base_url` replaces Yahoo with a stub on 127.0.0.1, for tests; it is not paced.
    pub fn open(paths: &Paths, profile: &str, base_url: Option<&str>) -> Result<Self> {
        let host = match base_url {
            None => HOST.to_owned(),
            Some(url) if is_local_stub(url) => url.to_owned(),
            Some(_) => return Err("only a stub on 127.0.0.1 can stand in for Yahoo".into()),
        };
        let file = paths.session_file(profile)?;
        let dir = paths.state()?.to_owned();
        let text = fs::read_to_string(file).map_err(|_| Error::NoSession(profile.to_owned()))?;
        let saved: Value = serde_json::from_str(&text)
            .map_err(|_| format!("the saved session of {profile} is damaged: run login again"))?;
        let cookie = saved["cookies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| Some(format!("{}={}", c["name"].as_str()?, c["value"].as_str()?)))
            .collect::<Vec<_>>()
            .join("; ");
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("lock"))?;
        lock.lock()?;
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .into();
        // What to do about an ended session depends on how it was taken.
        let signed_out = match saved["method"].as_str().and_then(|m| m.parse().ok()) {
            Some(Method::Window) => format!("run yhfolio --profile {profile} login --fresh"),
            Some(Method::File) => "export the cookies again, then run login".to_owned(),
            Some(Method::Opencli) | None => "sign in with Chrome, then run login".to_owned(),
        };
        let paced = base_url.is_none();
        Ok(Self {
            host,
            read_gap: if paced { READ_GAP_MS } else { 0 },
            write_gap: if paced { WRITE_GAP_MS } else { 0 },
            changes_sent: AtomicU32::new(0),
            write_started: None,
            progress: WriteProgress::default(),
            signed_out,
            agent,
            cookie,
            crumb: None,
            user: None,
            dir,
            lock,
        })
    }

    fn read_number(&self, name: &str) -> u64 {
        fs::read_to_string(self.dir.join(name))
            .ok()
            .and_then(|t| t.trim().parse::<u64>().ok())
            .unwrap_or(0)
    }

    fn pace_check(&self) -> Result<()> {
        let now = now_ms();
        let rest = self.read_number("rest_until");
        if rest > now {
            return Err(Error::Resting(format!(
                "Yahoo refused earlier; resting {} more minutes",
                (rest - now) / 60_000 + 1
            )));
        }
        Ok(())
    }

    fn pace(&self, gap: u64) -> Result<()> {
        self.pace_check()?;
        let now = now_ms();
        let due = self.read_number("last_request") + gap;
        if due > now {
            std::thread::sleep(Duration::from_millis((due - now).min(gap)));
        }
        fs::write(self.dir.join("last_request"), now_ms().to_string())?;
        Ok(())
    }

    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<String> {
        self.pace(if method == "GET" {
            self.read_gap
        } else {
            self.write_gap
        })?;
        let mut request = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.host))
            .header("User-Agent", AGENT)
            .header("Accept", "*/*")
            .header("Origin", "https://finance.yahoo.com")
            .header("Referer", "https://finance.yahoo.com/portfolios")
            .header("Cookie", &self.cookie);
        if body.is_some() {
            request = request.header("Content-Type", "application/json");
        }
        let request = request.body(body.map(Value::to_string).unwrap_or_default())?;
        let unanswered = |e: ureq::Error| {
            if method == "GET" {
                Error::Other(format!("Yahoo gave no answer: {e}"))
            } else {
                Error::UnknownResult(format!(
                    "no answer to a change, its result is unknown: read the portfolio before any new try ({e})"
                ))
            }
        };
        if method != "GET" {
            self.changes_sent.fetch_add(1, Ordering::SeqCst);
            if let Some(flag) = &self.write_started {
                flag.store(true, Ordering::SeqCst);
            }
            if path.split('?').next() == Some("/ws/portfolio-api/v1/portfolio/transaction") {
                self.progress.attempt();
            }
        }
        let mut response = self.agent.run(request).map_err(unanswered)?;
        let status = response.status().as_u16();
        let after = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| {
                let v = v.trim();
                v.parse::<u64>().ok().or_else(|| {
                    let date = chrono::DateTime::parse_from_rfc2822(v).ok()?;
                    let deadline = u64::try_from(date.timestamp_millis()).ok()?;
                    Some(deadline.saturating_sub(now_ms()).div_ceil(1000))
                })
            });
        if matches!(status, 403 | 429 | 503 | 999) {
            let counter = self.dir.join("refusals");
            let earlier = fs::read_to_string(&counter)
                .ok()
                .and_then(|t| t.trim().parse::<usize>().ok())
                .unwrap_or(0);
            fs::write(&counter, (earlier + 1).to_string())?;
            let rest = after
                .unwrap_or(0)
                .max(REST_S[earlier.min(REST_S.len() - 1)]);
            fs::write(
                self.dir.join("rest_until"),
                now_ms()
                    .saturating_add(rest.saturating_mul(1000))
                    .to_string(),
            )?;
            // Seen with the cookies of a profile that Yahoo had signed out.
            let hint = if status == 403 {
                "; if this happens right after a login, sign in to Yahoo again there and repeat the login"
            } else {
                ""
            };
            return Err(Error::Refused(format!(
                "Yahoo refused with HTTP {status}; stopped and resting {} minutes{hint}",
                rest / 60
            )));
        }
        if status == 401 {
            return Err(Error::SignedOut(format!(
                "Yahoo no longer accepts this session: {}",
                self.signed_out
            )));
        }
        let text = response
            .body_mut()
            .with_config()
            .limit(64 << 20)
            .read_to_string()
            .map_err(unanswered)?;
        let _ = fs::remove_file(self.dir.join("refusals"));
        if !(200..300).contains(&status) {
            let short: String = text.chars().take(300).collect();
            return Err(format!("{method} answered HTTP {status}: {short}").into());
        }
        Ok(text)
    }

    pub fn get(&self, path: &str) -> Result<Value> {
        Ok(serde_json::from_str(&self.send("GET", path, None)?)?)
    }

    pub fn chart(&self, symbol: &str, period1: i64, period2: i64) -> Result<Value> {
        self.chart_with_age(symbol, period1, period2, CHART_KEPT_MS)
    }

    pub fn quote_chart(&self, symbol: &str, now: i64) -> Result<Value> {
        // A six-hour dividend cache could still say CLOSED well into today's session.
        self.chart_with_age(symbol, now - 7 * 86_400, now + 86_400, 60_000)
    }

    fn chart_with_age(
        &self,
        symbol: &str,
        period1: i64,
        period2: i64,
        max_age: u64,
    ) -> Result<Value> {
        let path = format!(
            "/v8/finance/chart/{}?period1={period1}&period2={period2}&interval=1d&events=div,splits",
            encoded(symbol)
        );
        // A preview is followed by the same reads with --apply, so answers are kept for a while.
        let file = self.dir.join("chart-cache.json");
        let mut kept = self.chart_cache();
        let old = &kept[symbol];
        if old["from"].as_i64().is_some_and(|f| f <= period1)
            && old["at"]
                .as_u64()
                .is_some_and(|at| now_ms().checked_sub(at).is_some_and(|age| age < max_age))
        {
            return Ok(old["doc"].clone());
        }
        let doc = self.get(&path)?;
        let result = &doc["chart"]["result"][0];
        if result.is_object() {
            let doc = json!({"chart": {"error": null, "result": [{"meta": result["meta"], "events": result["events"]}]}});
            kept[symbol] = json!({"at": now_ms(), "from": period1, "doc": doc});
            save_private(&file, &kept.to_string())?;
        }
        Ok(doc)
    }

    pub(crate) fn chart_cache(&self) -> Value {
        fs::read_to_string(self.dir.join("chart-cache.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| json!({}))
    }

    pub fn recent_chart(&self, symbol: &str) -> Option<Value> {
        let kept = self.chart_cache();
        let old = &kept[symbol];
        old["at"]
            .as_u64()
            .filter(|at| now_ms().saturating_sub(*at) < CHART_KEPT_MS)
            .map(|_| old["doc"].clone())
    }

    /// Get the crumb before the final preflight reads. Other mutations prepare lazily.
    pub fn prepare_change(&mut self) -> Result<()> {
        if self.crumb.is_none() {
            let crumb = self.send("GET", "/v1/test/getcrumb", None)?;
            if crumb.is_empty() || crumb.len() > 40 || crumb.contains(['<', '{']) {
                return Err("Yahoo gave no crumb".into());
            }
            self.crumb = Some(crumb);
        }
        Ok(())
    }

    /// True only for a known acknowledgement. A different 2xx reply requires immediate
    /// read-back, never a retry. Even a known reply does not prove the change.
    pub fn change(&mut self, method: &str, path: &str, body: Option<&Value>) -> Result<bool> {
        self.prepare_change()?;
        let join = if path.contains('?') { '&' } else { '?' };
        let crumb = encoded(self.crumb.as_deref().unwrap_or_default());
        let path = format!("{path}{join}crumb={crumb}");
        let text = self.send(method, &path, body)?;
        Ok(serde_json::from_str::<Value>(&text)
            .is_ok_and(|v| recognized(method, path.split('?').next().unwrap_or(""), &v)))
    }

    /// All portfolios, with the account id that some changes need.
    pub fn portfolios(&mut self) -> Result<Vec<Value>> {
        let value =
            self.get("/v7/finance/desktop/portfolio?formatted=false&lang=en-US&region=US")?;
        let result = &value["finance"]["result"][0];
        self.user = result["userId"].as_str().map(str::to_owned);
        result["portfolios"]
            .as_array()
            .cloned()
            .ok_or_else(|| "Yahoo changed its portfolio answer".into())
    }

    pub fn user(&self) -> Result<&str> {
        self.user
            .as_deref()
            .ok_or_else(|| "the account id is unknown".into())
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.lock.unlock();
    }
}

fn recognized(method: &str, route: &str, v: &Value) -> bool {
    if !v["error"].is_null() || !v["finance"]["error"].is_null() {
        return false;
    }
    match route {
        "/ws/portfolio-api/v1/portfolio/transaction" => {
            let meta = &v["newTransactionMeta"];
            let valid_meta = match method {
                "POST" | "PUT" => meta["id"].is_string() && meta["newPagingOffset"].is_number(),
                "DELETE" => v.get("newTransactionMeta").is_none(),
                _ => false,
            };
            valid_meta
                && [
                    "offset",
                    "totalCount",
                    "missingDateCount",
                    "invalidQuantityCount",
                    "surplusQuantityCount",
                ]
                .iter()
                .all(|key| v[*key].is_number())
                && v["transactions"].as_array().is_some_and(|rows| {
                    (method == "DELETE" || !rows.is_empty())
                        && rows.iter().all(|row| {
                            row["type"].is_string()
                                && !row["date"].is_null()
                                && row["quantity"].is_number()
                        })
                })
        }
        "/ws/portfolio-api/v1/portfolio/position/move" => {
            method == "POST"
                && v["fromPfId"].is_string()
                && v["toPfId"].is_string()
                && v["allSucceeded"] == true
                && v["results"].as_array().is_some_and(|rows| {
                    !rows.is_empty()
                        && rows.iter().all(|row| {
                            row["symbol"].is_string()
                                && row["toPositionId"].is_string()
                                && row["merged"].is_boolean()
                                && row["removedFromSource"] == true
                                && row.get("error") == Some(&Value::Null)
                        })
                })
        }
        "/v6/finance/portfolio/update"
        | "/v6/finance/portfolio/view"
        | "/v6/finance/portfolio/reorder"
        | "/v6/finance/portfolio" => {
            v["finance"].get("error") == Some(&Value::Null)
                && v["finance"]["result"].as_array().is_some_and(|rows| {
                    rows.iter().all(Value::is_object)
                        && (route != "/v6/finance/portfolio/update"
                            || rows.first().is_some_and(|p| p["pfId"].is_string()))
                })
        }
        _ => false,
    }
}

pub fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    #[test]
    fn a_transaction_reply_is_not_a_generic_success_flag() {
        let route = "/ws/portfolio-api/v1/portfolio/transaction";
        for bad in [
            json!({}),
            json!({"success":true}),
            json!({"transaction":{}}),
            json!({"finance":{"result":[],"error":null}}),
        ] {
            assert!(!recognized("POST", route, &bad));
        }
        let mut reply = json!({"transactions":[],"offset":0,"totalCount":0,
            "missingDateCount":0,"invalidQuantityCount":0,"surplusQuantityCount":0});
        assert!(recognized("DELETE", route, &reply));
        assert!(!recognized("PUT", route, &reply));
        reply["newTransactionMeta"] = json!({"id":"entry","newPagingOffset":0});
        reply["transactions"] = json!([{"id":"entry","type":"DEPOSIT","date":"20261210","quantity":1,"currency":"USD"}]);
        reply["totalCount"] = json!(1);
        assert!(recognized("POST", route, &reply));
        assert!(recognized("PUT", route, &reply));
        assert!(!recognized("DELETE", route, &reply));
    }

    #[test]
    fn a_refusal_stops_every_later_request() -> Result<()> {
        let server = TcpListener::bind("127.0.0.1:0")?;
        let host = format!("http://{}", server.local_addr()?);
        let seen = Arc::new(AtomicUsize::new(0));
        let count = seen.clone();
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let Ok(mut stream) = stream else { return };
                count.fetch_add(1, Ordering::SeqCst);
                let _ = stream.read(&mut [0; 4096]);
                let _ = stream.write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 7200\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        let dir = std::env::temp_dir().join(format!("yhfolio-test-{}", now_ms()));
        fs::create_dir_all(&dir)?;
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .into();
        let lock = File::create(dir.join("lock"))?;
        let client = Client {
            host,
            read_gap: READ_GAP_MS,
            write_gap: WRITE_GAP_MS,
            changes_sent: AtomicU32::new(0),
            write_started: None,
            progress: WriteProgress::default(),
            signed_out: String::new(),
            agent,
            cookie: String::new(),
            crumb: None,
            user: None,
            dir: dir.clone(),
            lock,
        };
        let first = client.get("/a").unwrap_err().to_string();
        assert!(
            first.contains("HTTP 429") && first.contains("120 minutes"),
            "{first}"
        );
        assert!(
            client
                .get("/b")
                .unwrap_err()
                .to_string()
                .contains("resting")
        );
        assert_eq!(seen.load(Ordering::SeqCst), 1);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn only_this_computer_can_stand_in_for_yahoo() {
        assert!(is_local_stub("http://127.0.0.1:8080"));
        for other in [
            "http://127.0.0.1:80@example.com",
            "http://127.0.0.1.example.com:80",
            "https://example.com",
            "http://127.0.0.1:80/x",
        ] {
            assert!(!is_local_stub(other), "{other}");
        }
    }
}
