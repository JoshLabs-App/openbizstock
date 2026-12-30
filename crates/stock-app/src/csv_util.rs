//! Minimal CSV parse/format (RFC4180-ish, quoted fields supported).
use std::collections::HashMap;

pub fn parse_csv(text: &str) -> Vec<HashMap<String, String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let (mut row, mut field, mut quoted) = (Vec::new(), String::new(), false);
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if quoted {
            if c == '"' && chars.get(i + 1) == Some(&'"') {
                field.push('"');
                i += 1;
            } else if c == '"' {
                quoted = false;
            } else {
                field.push(c);
            }
        } else if c == '"' {
            quoted = true;
        } else if c == ',' {
            row.push(std::mem::take(&mut field));
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.get(i + 1) == Some(&'\n') {
                i += 1;
            }
            row.push(std::mem::take(&mut field));
            if row.iter().any(|f| !f.is_empty()) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
        } else {
            field.push(c);
        }
        i += 1;
    }
    row.push(field);
    if row.iter().any(|f| !f.is_empty()) {
        rows.push(row);
    }
    if rows.is_empty() {
        return vec![];
    }
    let head: Vec<String> = rows[0].iter().map(|h| h.trim().to_string()).collect();
    rows[1..]
        .iter()
        .map(|r| {
            head.iter()
                .enumerate()
                .map(|(i, h)| {
                    (
                        h.clone(),
                        r.get(i).map(|s| s.trim().to_string()).unwrap_or_default(),
                    )
                })
                .collect()
        })
        .collect()
}

pub fn to_csv(rows: &[serde_json::Value], columns: &[&str]) -> String {
    let esc = |v: &serde_json::Value| -> String {
        let s = match v {
            serde_json::Value::Null => String::new(),
            serde_json::Value::String(s) => s.clone(),
            other @ (serde_json::Value::Bool(_)
            | serde_json::Value::Number(_)
            | serde_json::Value::Array(_)
            | serde_json::Value::Object(_)) => other.to_string(),
        };
        if s.contains([',', '"', '\n']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s
        }
    };
    let mut out = columns.join(",");
    out.push('\n');
    for r in rows {
        out.push_str(
            &columns
                .iter()
                .map(|c| esc(&r[c]))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push('\n');
    }
    out
}
