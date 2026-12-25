use crate::Passage;

pub(super) fn sections(text: &str, emit: &mut impl FnMut(Passage<'_>)) {
    let normalized = text.replace("\r\n", "\n");
    let (front, body) = split_frontmatter(&normalized).unwrap_or(("", &normalized));
    let mut title = "";
    let mut keys = Vec::new();
    let mut tags = Vec::new();
    let mut in_tags = false;

    for line in front.lines() {
        if let Some((key, value)) = line.split_once(':') {
            keys.push(key.trim());
            in_tags = key.trim().eq_ignore_ascii_case("tags");

            if key.trim().eq_ignore_ascii_case("title") {
                title = value.trim().trim_matches(['\'', '"']);
            }
            if in_tags {
                tags.push(value.trim());
            }
        } else if in_tags && let Some(tag) = line.trim_start().strip_prefix("- ") {
            tags.push(tag);
        }
    }

    emit(Passage {
        title,
        heading: "__frontmatter__",
        keys: &keys.join(" "),
        tags: &tags.join(" "),
        metadata: front,
        body: front,
    });
    split_headings(body, title, emit);
}

fn split_frontmatter(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix("---\n")?;
    let mut start = 0;

    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return Some((&rest[..start], &rest[start + line.len()..]));
        }
        start += line.len();
    }

    None
}

fn split_headings<'a>(body: &'a str, mut title: &'a str, emit: &mut impl FnMut(Passage<'_>)) {
    let mut headings = Vec::new();
    let mut start = 0;
    let mut offset = 0;

    for line in body.split_inclusive('\n') {
        let depth = line.bytes().take_while(|&byte| byte == b'#').count();
        let end = offset;
        offset += line.len();

        if !(1..=6).contains(&depth) || !line[depth..].starts_with([' ', '\t']) {
            continue;
        }

        emit_section(title, &headings, &body[start..end], emit);
        start = offset;
        let heading = line[depth..].trim();

        if depth == 1 && title.is_empty() {
            title = heading;
        }

        headings.resize(depth, "");
        headings[depth - 1] = heading;
    }

    emit_section(title, &headings, &body[start..], emit);
}

fn emit_section(title: &str, headings: &[&str], body: &str, emit: &mut impl FnMut(Passage<'_>)) {
    if body.trim().is_empty() {
        return;
    }

    let mut heading = String::new();
    for part in headings {
        if part.is_empty() {
            continue;
        }
        if !heading.is_empty() {
            heading.push_str(" > ");
        }
        heading.push_str(part);
    }

    emit(Passage {
        title,
        heading: &heading,
        body,
        ..Passage::default()
    });
}
