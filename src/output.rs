//! Text for people, or with --json one document on stdout that holds everything.
use serde::Serialize;
use serde_json::{Map, Value, json};
use yhfolio::Error;

pub struct Out {
    pub json: bool,
    warnings: Vec<String>,
    data: Map<String, Value>,
}

/// What the envelope says about one finished command.
pub struct Ran<'a> {
    pub command: &'a str,
    pub profile: Option<&'a str>,
    /// For commands that change Yahoo: whether --apply was given.
    pub apply: Option<bool>,
    pub changes_sent: u32,
}

/// A line of text output; nothing with --json.
macro_rules! say {
    ($out:expr, $($text:tt)*) => {
        if !$out.json {
            println!($($text)*);
        }
    };
}
pub(crate) use say;

impl Out {
    pub fn new(json: bool) -> Self {
        Self {
            json,
            warnings: Vec::new(),
            data: Map::new(),
        }
    }

    pub fn warn(&mut self, warning: &str) {
        if self.json {
            self.warnings.push(warning.to_owned());
        } else {
            eprintln!("warning: {warning}");
        }
    }

    pub fn progress(
        &mut self,
        rows: yhfolio::WriteProgressSnapshot,
        lang: crate::entry::Lang,
        command: &str,
    ) {
        let (attempted, confirmed) = (rows.attempted, rows.confirmed);
        if attempted == 0 {
            return;
        }
        self.data(
            "progress",
            json!({ "attempted":attempted, "confirmed":confirmed }),
        );
        let mut text = match lang {
            crate::entry::Lang::En => format!(
                "Entries sent: {attempted}. Confirmed in Yahoo: {confirmed}. Check the portfolio before retrying."
            ),
            crate::entry::Lang::Ko => format!(
                "전송한 내역 {attempted}건 중 야후에서 확인한 내역은 {confirmed}건입니다. 다시 시도하기 전에 포트폴리오를 확인하세요."
            ),
        };
        if matches!(command, "buy" | "sell" | "deposit" | "withdraw") {
            text.push_str(
                " The same command without --again skips existing entries. Never retry with --again.",
            );
        } else if matches!(command, "add" | "check" | "home") {
            text.push_str(lang.text(
                " Repeating the same import skips existing entries.",
                " 같은 파일을 다시 불러오면 이미 저장된 건은 건너뜁니다.",
            ));
        }
        if self.json {
            self.warnings.push(text);
        } else {
            eprintln!("{text}");
        }
    }

    pub fn warn_all(&mut self, warnings: &[String]) {
        for w in warnings {
            self.warn(w);
        }
    }

    pub fn data(&mut self, name: &str, value: impl Serialize) {
        if self.json {
            let value = serde_json::to_value(value).unwrap_or(Value::Null);
            self.data.insert(name.to_owned(), value);
        }
    }

    /// Prints the error, or with --json the whole document.
    pub fn finish(self, ran: &Ran, error: Option<&Error>) {
        if !self.json {
            if let Some(error) = error {
                eprintln!("yhfolio: {error}");
            }
            return;
        }
        let entered = matches!(error, Some(Error::SharesDiffer(_)));
        let sent = ran.changes_sent > 0;
        let changed = match (sent, error) {
            (false, _) => json!(false),
            (true, None) => json!(true),
            (true, Some(_)) if entered => json!(true),
            (true, Some(_)) => json!("unknown"),
        };
        let note = ran.apply.map(|apply| match (apply, sent, error) {
            (false, _, None) => "preview: nothing was written",
            (_, false, Some(_)) => "nothing was written",
            (false, true, Some(_)) | (true, true, Some(_)) if !entered => {
                "a change was sent and is not confirmed: read the portfolio before any new try"
            }
            (true, false, None) => "there was nothing to write; nothing was written",
            (true, true, None) => "written to Yahoo and read back",
            _ => "written to Yahoo and read back; see the error",
        });
        let document = json!({
            "ok": error.is_none(),
            "command": ran.command,
            "profile": ran.profile,
            "mode": match ran.apply { None => "read", Some(false) => "preview", Some(true) => "apply" },
            "yahoo_changed": changed,
            "note": note,
            "data": self.data,
            "warnings": self.warnings,
            "error": error.map(|e| json!({"code": e.code(), "message": e.to_string()})),
        });
        println!("{document}");
    }
}

/// The document for a command line that could not be read.
pub fn usage_error(message: &str) {
    println!(
        "{}",
        json!({"ok": false, "command": null, "profile": null, "mode": null, "yahoo_changed": false,
            "note": "nothing was written", "data": {}, "warnings": [],
            "error": {"code": "usage", "message": message}})
    );
}
