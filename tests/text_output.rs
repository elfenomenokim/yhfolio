//! CLI text and request snapshots against the local stand-in. Inspect the diffs in
//! the temp directory before updating with YHFOLIO_RECORD=1 cargo test --test text_output.
mod support;

use std::{fs, path::PathBuf};
use support::{
    Home, Stub,
    cases::{Case, cases, files},
};

fn today() -> String {
    chrono::Utc::now().format("%Y%m%d").to_string()
}

/// The chart window depends on the moment of the run.
fn steady(request: &str) -> String {
    match request.split_once("?period1=") {
        Some((head, tail)) => {
            let rest = tail.split_once("&interval").map_or("", |(_, r)| r);
            format!("{head}?period1=_&period2=_&interval{rest}")
        }
        None => request.to_owned(),
    }
}

fn transcript(bin: &str, case: &Case) -> String {
    let home = Home::with_sample();
    files(&home);
    let stub = Stub::start((case.faults)());
    let mut text = String::new();
    let mut seen = 0;
    for run in case.runs {
        let args: Vec<&str> = run.split(' ').collect();
        let out = home.run(bin, &stub.url, &args);
        text += &format!(
            "$ yhfolio {run}\nexit {}\n",
            out.status.code().unwrap_or(-1)
        );
        text += &format!("--- stdout\n{}", String::from_utf8_lossy(&out.stdout));
        text += &format!("--- stderr\n{}", String::from_utf8_lossy(&out.stderr));
        text += "--- requests\n";
        let log = stub.log();
        let mut requests: Vec<_> = log[seen..].iter().map(|request| steady(request)).collect();
        let public_chart = |request: &str| {
            request.starts_with("GET /v8/finance/chart/")
                && request.ends_with("&includeAdjustedClose=true")
        };
        // Public reads in the same batch race. Keep all signed-in requests in their exact order.
        for group in requests.chunk_by_mut(|a, b| public_chart(a) == public_chart(b)) {
            if public_chart(&group[0]) {
                group.sort_unstable();
            }
        }
        for request in requests {
            text += &request;
            text.push('\n');
        }
        seen = log.len();
    }
    if let Ok(saved) = fs::read_to_string(home.path().join("all.json")) {
        text += "--- all.json\n";
        text += &saved;
        text.push('\n');
    }
    assert!(
        !text
            .split("--- requests")
            .next()
            .unwrap_or("")
            .contains(support::SECRET)
    );
    // Keep the two spaces before an empty note observable even in editors that trim lines.
    sorted_expectations(&text)
        .replace(&today(), "<today>")
        .replace("  \n", "␠␠\n")
}

/// The earlier build printed the `expect` lines of `add` in a random order; compare them sorted.
fn sorted_expectations(text: &str) -> String {
    let mut lines: Vec<&str> = text.split('\n').collect();
    let expectation =
        |l: &str| l.contains(": Yahoo ") && l.contains(", broker ") && !l.starts_with("  ");
    let mut start = 0;
    while start < lines.len() {
        let mut end = start;
        while end < lines.len() && expectation(lines[end]) {
            end += 1;
        }
        lines[start..end].sort_unstable();
        start = end + 1;
    }
    lines.join("\n")
}

#[test]
fn the_text_is_what_it_was() {
    let bin =
        std::env::var("YHFOLIO_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_yhfolio").to_owned());
    let record = std::env::var_os("YHFOLIO_RECORD").is_some();
    let golden = PathBuf::from(support::manifest_dir()).join("tests/golden");
    let mut wrong = Vec::new();
    for case in cases() {
        let got = transcript(&bin, &case);
        let file = golden.join(format!("{}.txt", case.name));
        if record {
            fs::create_dir_all(&golden).unwrap();
            fs::write(&file, &got).unwrap();
        } else if fs::read_to_string(&file)
            .unwrap_or_default()
            .replace("\r\n", "\n")
            != got
        {
            let new = std::env::temp_dir().join(format!("yhfolio-golden-{}.txt", case.name));
            fs::write(&new, &got).unwrap();
            wrong.push(format!("{} differs from {}", new.display(), file.display()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
