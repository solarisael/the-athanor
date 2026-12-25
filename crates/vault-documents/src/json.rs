use crate::Passage;
use serde_json::Value;
use std::fmt::Write;

pub(super) fn file(text: &str, emit: &mut impl FnMut(Passage<'_>), warnings: &mut Vec<String>) {
    match serde_json::from_str(text) {
        Ok(Value::Object(object)) => {
            for (key, value) in object {
                record(&value, &format!("/{}", escape(&key)), emit, warnings);
            }
        }
        Ok(Value::Array(items)) => {
            for (index, value) in items.iter().enumerate() {
                record(value, &format!("/{index}"), emit, warnings);
            }
        }
        Ok(value) => record(&value, "$", emit, warnings),
        Err(_) => warnings.push("skipped malformed JSON".into()),
    }
}

pub(super) fn lines(text: &str, emit: &mut impl FnMut(Passage<'_>), warnings: &mut Vec<String>) {
    let mut malformed = 0;
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }

        match serde_json::from_str(line) {
            Ok(value) => record(&value, &format!("line:{}", index + 1), emit, warnings),
            Err(_) => malformed += 1,
        }
    }

    if malformed > 0 {
        warnings.push(format!("skipped {malformed} malformed JSONL record(s)"));
    }
}

fn escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn record(
    value: &Value,
    heading: &str,
    emit: &mut impl FnMut(Passage<'_>),
    warnings: &mut Vec<String>,
) {
    let mut keys = String::new();
    let mut body = String::new();

    if flatten(value, &mut heading.to_owned(), &mut keys, &mut body).is_err() {
        warnings.push("skipped excessive JSON pointer expansion".into());
        return;
    }

    emit(Passage {
        heading,
        keys: &keys,
        metadata: heading,
        body: &body,
        ..Passage::default()
    });
}

fn flatten(
    value: &Value,
    pointer: &mut String,
    keys: &mut String,
    body: &mut String,
) -> std::fmt::Result {
    let parent = pointer.len();
    match value {
        Value::Object(object) => {
            for (key, child) in object {
                writeln!(keys, "{key}")?;
                write!(pointer, "/{}", escape(key))?;
                flatten(child, pointer, keys, body)?;
                pointer.truncate(parent);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                write!(pointer, "/{index}")?;
                flatten(child, pointer, keys, body)?;
                pointer.truncate(parent);
            }
        }
        Value::String(text) => writeln!(body, "{pointer}: {text}")?,
        other => writeln!(body, "{pointer}: {other}")?,
    }

    // A single long parent key can repeat once per leaf in a tiny array.
    if body.len() > 4 * 1024 * 1024 {
        return Err(std::fmt::Error);
    }

    Ok(())
}
