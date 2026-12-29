//! Convert an entire CSV to the same Orders used by JSON, without opening a session.
use std::collections::{BTreeMap, BTreeSet};
use yhfolio::{Cash, Orders, Result, Trade};

const FIELDS: [&str; 9] = [
    "date", "type", "symbol", "quantity", "price", "fee", "note", "amount", "currency",
];
const TYPES: [&str; 6] = ["BUY", "SELL", "DEPOSIT", "WITHDRAWAL", "FEE", "INCOME"];

type Mapping<'a> = BTreeMap<&'a str, &'a str>;

fn mapping<'a>(flag: &str, text: Option<&'a str>, keys: &[&str]) -> Result<Mapping<'a>> {
    let mut map = BTreeMap::new();
    for pair in text.into_iter().flat_map(|s| s.split(',')) {
        let (key, value) = pair
            .split_once('=')
            .ok_or_else(|| format!("{flag}: use KEY=VALUE pairs"))?;
        let (key, value) = (key.trim(), value.trim());
        if !keys.contains(&key) || value.is_empty() || map.insert(key, value).is_some() {
            return Err(format!("{flag}: empty value, unknown or repeated key: {key:?}").into());
        }
    }
    Ok(map)
}

/// A quoted field may contain commas and doubled quotes, but not a line break.
/// A broken quote therefore cannot absorb good rows or hide later errors.
fn record(line: &str) -> std::result::Result<Vec<String>, &'static str> {
    let mut chars = line.chars().peekable();
    let mut fields = Vec::new();
    loop {
        let mut field = String::new();
        if chars.next_if_eq(&'"').is_some() {
            loop {
                match chars.next() {
                    Some('"') if chars.next_if_eq(&'"').is_none() => break,
                    Some(ch) => field.push(ch),
                    None => return Err("unclosed quote (one record per line)"),
                }
            }
        } else {
            while let Some(ch) = chars.next_if(|ch| *ch != ',') {
                if ch == '"' {
                    return Err("quote inside an unquoted field");
                }
                field.push(ch);
            }
        }
        fields.push(field);
        match chars.next() {
            Some(',') => {}
            None => return Ok(fields),
            _ => return Err("expected a comma after the closing quote"),
        }
    }
}

pub fn date(value: &str) -> Option<String> {
    let digits = match value.as_bytes() {
        [_, _, _, _, a @ (b'/' | b'-'), _, _, b, _, _] if a == b => value.replace(['/', '-'], ""),
        bytes if bytes.len() == 8 => value.to_owned(),
        _ => return None,
    };
    yhfolio::day(&digits).then_some(digits)
}

pub fn ungroup(value: &str) -> Option<String> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|byte| byte.is_ascii_digit());
    let (whole, fraction) = value
        .split_once('.')
        .map_or((value, None), |(a, b)| (a, Some(b)));
    let mut groups = whole.split(',');
    let first = groups.next()?;
    if !digits(first)
        || whole.contains(',') && first.len() > 3
        || !groups.all(|g| g.len() == 3 && digits(g))
        || fraction.is_some_and(|f| !digits(f))
    {
        return None;
    }
    Some(value.replace(',', ""))
}

pub fn number(value: &str, zero_ok: bool) -> Option<f64> {
    let number: f64 = ungroup(value)?.parse().ok()?;
    (number.is_finite() && (number > 0.0 || zero_ok)).then_some(number)
}

pub fn valid_symbol(symbol: &str) -> bool {
    !symbol.is_empty() && !symbol.chars().any(|c| c.is_whitespace() || c.is_control())
}

pub fn valid_currency(code: &str) -> bool {
    code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase())
}

fn add_row(
    orders: &mut Orders,
    indexes: &BTreeMap<&str, usize>,
    row: &[String],
    labels: &Mapping<'_>,
    today: &str,
) -> std::result::Result<(), String> {
    let get = |key| indexes.get(key).map_or("", |&i| &row[i]);
    let value = |key| get(key).trim();
    let read_number = |key, zero_ok| {
        number(value(key), zero_ok).ok_or_else(|| format!("invalid or missing {key}"))
    };
    let date = date(value("date")).ok_or("invalid date; use YYYYMMDD, YYYY-MM-DD or YYYY/MM/DD")?;
    if date.as_str() > today {
        return Err("the date cannot be after today".into());
    }
    let raw_type = value("type");
    let kind = labels
        .iter()
        .find_map(|(&key, &label)| raw_type.eq_ignore_ascii_case(label).then_some(key))
        .or_else(|| {
            TYPES
                .into_iter()
                .find(|key| raw_type.eq_ignore_ascii_case(key))
        })
        .ok_or("unknown or missing type")?;
    let note = get("note").to_owned();
    if matches!(kind, "BUY" | "SELL") {
        let symbol = value("symbol");
        if !valid_symbol(symbol) {
            return Err("invalid or missing symbol".into());
        }
        orders.trades.push(Trade {
            kind: kind.to_owned(),
            date,
            symbol: symbol.to_ascii_uppercase(),
            quantity: read_number("quantity", false)?,
            price: read_number("price", false)?,
            commission: (!value("fee").is_empty())
                .then(|| read_number("fee", true))
                .transpose()?,
            note,
        });
    } else {
        let currency = value("currency").to_ascii_uppercase();
        if !currency.is_empty() && !valid_currency(&currency) {
            return Err("currency must be a three-letter code or blank".into());
        }
        orders.cash.push(Cash {
            kind: kind.to_owned(),
            date,
            amount: read_number("amount", false)?,
            currency,
            note,
        });
    }
    Ok(())
}

pub fn records(
    bytes: &[u8],
) -> impl Iterator<Item = (usize, std::result::Result<Vec<String>, &'static str>)> {
    let (bytes, utf8) = match bytes.strip_prefix(b"\xef\xbb\xbf") {
        Some(text) => (text, true),
        None => (bytes, std::str::from_utf8(bytes).is_ok()),
    };
    let decode = move |line| {
        if utf8 {
            std::str::from_utf8(line)
                .ok()
                .map(std::borrow::Cow::Borrowed)
        } else {
            encoding_rs::EUC_KR.decode_without_bom_handling_and_without_replacement(line)
        }
    };
    bytes
        .split(|&b| b == b'\n')
        .enumerate()
        .filter_map(|(i, line)| {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            (!line.iter().all(u8::is_ascii_whitespace)).then_some((i + 1, line))
        })
        .map(move |(line, raw)| {
            (
                line,
                decode(raw)
                    .ok_or("invalid UTF-8 or CP949 text")
                    .and_then(|text| record(&text)),
            )
        })
}

pub fn orders(
    bytes: &[u8],
    portfolio: &str,
    columns: Option<&str>,
    types: Option<&str>,
) -> Result<Orders> {
    let columns = mapping("--columns", columns, &FIELDS)?;
    let labels = mapping("--types", types, &TYPES[..2])?;
    for (&key, &label) in &labels {
        if TYPES
            .iter()
            .any(|kind| *kind != key && kind.eq_ignore_ascii_case(label))
            || labels
                .iter()
                .any(|(&other, &word)| key != other && word.eq_ignore_ascii_case(label))
        {
            return Err("--types: buy and sell labels must be distinct and cannot replace another standard type".into());
        }
    }
    let mut lines = records(bytes);
    let (line, header) = lines.next().ok_or("CSV has no header")?;
    let header = header.map_err(|error| format!("CSV line {line}: {error}"))?;
    let mut seen = BTreeSet::new();
    for name in &header {
        let name = name.trim();
        if name.is_empty() || !seen.insert(name) {
            return Err(format!("CSV line {line}: empty or duplicate column name").into());
        }
    }
    let mut indexes = BTreeMap::new();
    let mut used = BTreeSet::new();
    for key in FIELDS {
        let name = columns.get(key).copied().unwrap_or(key);
        if let Some(index) = header.iter().position(|h| h.trim() == name) {
            if !used.insert(index) {
                return Err(
                    format!("CSV line {line}: one header mapped to more than one field").into(),
                );
            }
            indexes.insert(key, index);
        } else if matches!(key, "date" | "type") || columns.contains_key(key) {
            return Err(format!("CSV line {line}: missing column {name:?} for {key}").into());
        }
    }
    let mut found = Orders {
        portfolio: portfolio.to_owned(),
        trades: vec![],
        cash: vec![],
        expect: BTreeMap::new(),
    };
    let mut errors = Vec::new();
    let today = crate::entry::today();
    for (line, row) in lines {
        let read = || {
            let row = row?;
            if row.len() != header.len() {
                return Err(format!(
                    "expected {} columns, found {}",
                    header.len(),
                    row.len()
                ));
            }
            add_row(&mut found, &indexes, &row, &labels, &today)
        };
        if let Err(error) = read() {
            errors.push(format!("line {line}: {error}"));
        }
    }
    if !errors.is_empty() {
        return Err(format!("CSV was not imported:\n{}", errors.join("\n")).into());
    }
    if found.trades.is_empty() && found.cash.is_empty() {
        return Err("CSV has no entries".into());
    }
    Ok(found)
}
