//! Fault injection in front of the existing loopback stand-in. Only fake requests reach it.
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy)]
pub struct Reply {
    pub status: u16,
    pub body: &'static str,
    pub forward_first: bool,
    pub cut: bool,
    pub drop: bool,
    pub retry_after: u64,
    pub server_fee: Option<f64>,
}

impl Reply {
    pub fn new(status: u16, body: &'static str) -> Self {
        Self {
            status,
            body,
            forward_first: false,
            cut: false,
            drop: false,
            retry_after: 0,
            server_fee: None,
        }
    }
}

fn market_fields(row: &mut Value, tick: usize) {
    for field in [
        "currentMarketValue",
        "currentValue",
        "dailyGain",
        "dailyPercentGain",
        "totalGain",
        "totalPercentGain",
        "valueWeight",
        "lastUpdated",
    ] {
        row[field] = json!(tick);
    }
}

fn changing_read(answer: &[u8], start: &str, tick: usize) -> Option<Vec<u8>> {
    let route = start
        .strip_prefix("GET ")?
        .split_whitespace()
        .next()?
        .split('?')
        .next()?;
    let (header, body) = std::str::from_utf8(answer).ok()?.split_once("\r\n\r\n")?;
    if !header.starts_with("HTTP/1.1 200 ") {
        return None;
    }
    let mut doc: Value = serde_json::from_str(body).ok()?;
    match route {
        "/v7/finance/desktop/portfolio" => {
            for pf in doc["finance"]["result"][0]["portfolios"].as_array_mut()? {
                market_fields(pf, tick);
                if let Some(cash) = pf["cashPosition"].as_f64().filter(|n| *n != 0.0) {
                    pf["cashPosition"] = json!(cash + tick as f64);
                }
                for p in pf["positions"].as_array_mut().into_iter().flatten() {
                    if p["lots"].is_null() {
                        p["lots"] = json!([{"id":"quoted-lot","quantity":1,"pricePerShare":2}]);
                    }
                    market_fields(p, tick);
                    for lot in p["lots"].as_array_mut().into_iter().flatten() {
                        market_fields(lot, tick);
                    }
                }
                if let Some(rows) = pf
                    .get_mut("cashTransactions")
                    .and_then(|c| c.get_mut("transactions"))
                    .and_then(Value::as_array_mut)
                {
                    for c in rows {
                        market_fields(c, tick);
                    }
                }
            }
        }
        "/ws/portfolio-api/v1/portfolio/transactions" => {
            for p in doc["transactionsByPositionIdsMap"]
                .as_object_mut()?
                .values_mut()
            {
                for t in p["transactions"].as_array_mut()? {
                    market_fields(t, tick);
                }
            }
        }
        "/v6/finance/portfolio/view" => {
            for view in doc["finance"]["result"].as_array_mut()? {
                market_fields(view, tick);
            }
        }
        _ => return None,
    }
    let body = doc.to_string();
    Some(
        format!(
            "HTTP/1.1 200 Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    )
}

pub struct FaultProxy {
    pub url: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl FaultProxy {
    /// Apply a one-shot response to the nth ledger-row write. Other requests are forwarded.
    pub fn start(stub: &str, n: usize, fault: Reply) -> Self {
        Self::start_for(stub, "/ws/portfolio-api/v1/portfolio/transaction", n, fault)
    }

    pub fn start_for(stub: &str, target: &'static str, n: usize, fault: Reply) -> Self {
        Self::spawn(stub, target, n, fault, false)
    }

    pub fn drifting_quotes(stub: &str) -> Self {
        Self::spawn(stub, "", 0, Reply::new(200, ""), true)
    }

    fn spawn(stub: &str, target: &'static str, n: usize, fault: Reply, market: bool) -> Self {
        let addr = stub
            .strip_prefix("http://127.0.0.1:")
            .unwrap()
            .parse::<u16>()
            .unwrap();
        let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        std::thread::spawn(move || {
            let mut writes = 0;
            let mut tick = 0;
            for mut downstream in server.incoming().flatten() {
                let mut request = Vec::new();
                let mut reader = BufReader::new(&mut downstream);
                let mut start = String::new();
                if reader.read_line(&mut start).unwrap_or(0) == 0 {
                    continue;
                }
                request.extend(start.as_bytes());
                let mut nbytes = 0;
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    request.extend(header.as_bytes());
                    if header.trim().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = header.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        nbytes = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; nbytes];
                reader.read_exact(&mut body).unwrap();
                request.extend(&body);
                seen.lock().unwrap().push(start.trim().to_owned());
                let selected = !start.starts_with("GET ")
                    && start
                        .split_whitespace()
                        .nth(1)
                        .is_some_and(|route| route.split('?').next() == Some(target));
                if selected {
                    writes += 1;
                }
                let inject = selected && writes == n;
                if !inject || fault.forward_first {
                    if let Some(fee) = fault.server_fee.filter(|_| inject) {
                        let mut accepted: serde_json::Value =
                            serde_json::from_slice(&body).unwrap();
                        accepted["transaction"]["commission"] = serde_json::json!(fee);
                        let body = accepted.to_string();
                        request = format!(
                            "{start}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .into_bytes();
                    }
                    let mut upstream = TcpStream::connect(("127.0.0.1", addr)).unwrap();
                    upstream.write_all(&request).unwrap();
                    let mut answer = Vec::new();
                    upstream.read_to_end(&mut answer).unwrap();
                    if !inject {
                        tick += 1;
                        let answer = if market {
                            changing_read(&answer, &start, tick).unwrap_or(answer)
                        } else {
                            answer
                        };
                        let _ = downstream.write_all(&answer);
                    }
                }
                if inject && !fault.drop {
                    let extra = if fault.cut { 40 } else { 0 };
                    let _ = write!(
                        downstream,
                        "HTTP/1.1 {} Test\r\nContent-Length: {}\r\nRetry-After: {}\r\nConnection: close\r\n\r\n{}",
                        fault.status,
                        fault.body.len() + extra,
                        fault.retry_after,
                        fault.body
                    );
                }
            }
        });
        Self { url, requests }
    }

    pub fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}
