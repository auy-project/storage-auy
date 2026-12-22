//! Escape, decodificação de entidades e allowlist de URLs/atributos.

#![allow(
    clippy::redundant_pub_crate,
    clippy::excessive_nesting,
    clippy::too_many_lines,
    clippy::useless_let_if_seq,
    reason = "parser/serializador linear de allowlist com mapeamento explícito por tag"
)]

use html_auy::escape;

use super::ALLOWED_TAGS;

pub(super) fn push_escaped_html_text(out: &mut String, ch: char) {
    match ch {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        _ => out.push(ch),
    }
}

pub(super) fn push_escaped_attr(out: &mut String, value: &str) {
    escape::attr(out, value);
}

pub(super) fn push_escaped_markdown(out: &mut String, ch: char) {
    match ch {
        '\\' => out.push_str("\\\\"),
        '*' => out.push_str("\\*"),
        '_' => out.push_str("\\_"),
        '`' => out.push_str("\\`"),
        '[' => out.push_str("\\["),
        ']' => out.push_str("\\]"),
        '#' => out.push_str("\\#"),
        '|' => out.push_str("\\|"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '&' => out.push_str("&amp;"),
        '\r' => {}
        _ => out.push(ch),
    }
}

pub(super) fn clean_text(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if out.chars().count() >= max_chars {
            break;
        }
        if ch.is_control() && !ch.is_whitespace() {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out.trim().to_string()
}

pub(super) fn clean_lang(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > 35
        || !trimmed
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
    {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

pub(super) fn clean_scope(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "row" => Some("row"),
        "col" => Some("col"),
        "rowgroup" => Some("rowgroup"),
        "colgroup" => Some("colgroup"),
        _ => None,
    }
}

pub(super) fn push_span_attr(out: &mut String, attrs: &[(String, Option<String>)], name: &str) {
    let Some(raw) = attr_value(attrs, name) else {
        return;
    };
    let decoded = decode_entities(raw);
    let Some(value) = parse_span(decoded.trim()) else {
        return;
    };
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    out.push_str(&value.to_string());
    out.push('"');
}

fn parse_span(raw: &str) -> Option<u32> {
    if raw.is_empty() || raw.len() > 4 {
        return None;
    }
    let mut value = 0_u32;
    for ch in raw.chars() {
        let digit = ch.to_digit(10)?;
        value = value.checked_mul(10)?.checked_add(digit)?;
    }
    if (1..=1000).contains(&value) {
        Some(value)
    } else {
        None
    }
}

pub(super) fn decode_entities(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(raw.len());
    let mut idx = 0_usize;
    while let Some(ch) = chars.get(idx).copied() {
        if ch != '&' {
            out.push(ch);
            idx = idx.saturating_add(1);
            continue;
        }
        let limit = idx.saturating_add(16);
        let mut probe = idx.saturating_add(1);
        let mut semi = None;
        while probe < chars.len() && probe < limit {
            match chars.get(probe).copied() {
                Some(';') => {
                    semi = Some(probe);
                    break;
                }
                Some('<') => break,
                _ => probe = probe.saturating_add(1),
            }
        }
        if let Some(end) = semi
            && let Some(entity) = chars
                .get(idx.saturating_add(1)..end)
                .and_then(|slice| decode_one_entity(&slice.iter().collect::<String>()))
        {
            out.push(entity);
            idx = end.saturating_add(1);
            continue;
        }
        out.push('&');
        idx = idx.saturating_add(1);
    }
    out
}

pub(super) fn decode_one_entity(entity: &str) -> Option<char> {
    let lower = entity.to_ascii_lowercase();
    match lower.as_str() {
        "amp" => return Some('&'),
        "lt" => return Some('<'),
        "gt" => return Some('>'),
        "quot" => return Some('"'),
        "apos" => return Some('\''),
        "nbsp" => return Some('\u{00a0}'),
        "colon" => return Some(':'),
        "tab" => return Some('\t'),
        "newline" => return Some('\n'),
        "sol" => return Some('/'),
        "period" => return Some('.'),
        "comma" => return Some(','),
        "semi" => return Some(';'),
        "excl" => return Some('!'),
        "percnt" => return Some('%'),
        _ => {}
    }
    let digits = lower.strip_prefix('#')?;
    let mut value = 0_u32;
    if let Some(hex) = digits.strip_prefix('x') {
        if hex.is_empty() {
            return None;
        }
        for ch in hex.chars() {
            let digit = ch.to_digit(16)?;
            value = value.checked_mul(16)?.checked_add(digit)?;
        }
    } else {
        if digits.is_empty() {
            return None;
        }
        for ch in digits.chars() {
            let digit = ch.to_digit(10)?;
            value = value.checked_mul(10)?.checked_add(digit)?;
        }
    }
    char::from_u32(value)
}

pub(crate) fn safe_url(raw: &str) -> Option<String> {
    let decoded = decode_entities(raw);
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().any(|ch| {
        ch.is_control()
            || ch.is_whitespace()
            || matches!(ch, '\\' | '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']')
    }) {
        return None;
    }
    if trimmed.starts_with("//") {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(colon) = trimmed.find(':') {
        let slash = trimmed.find(['/', '?', '#']);
        let scheme_position = slash.is_none_or(|slash_pos| colon < slash_pos);
        if scheme_position {
            let scheme = lower.get(..colon)?;
            if scheme.is_empty() || scheme.contains('%') {
                return None;
            }
            match scheme {
                "http" => {
                    if lower.strip_prefix("http://").is_none_or(str::is_empty) {
                        return None;
                    }
                }
                "https" => {
                    if lower.strip_prefix("https://").is_none_or(str::is_empty) {
                        return None;
                    }
                }
                "mailto" => {
                    if lower.strip_prefix("mailto:").is_none_or(str::is_empty) {
                        return None;
                    }
                }
                _ => return None,
            }
        }
    }
    Some(trimmed.to_string())
}
pub(super) fn canonical_tag(name: &str) -> Option<&'static str> {
    ALLOWED_TAGS.iter().copied().find(|tag| *tag == name)
}

pub(super) fn attr_value<'a>(attrs: &'a [(String, Option<String>)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(attr_name, _)| attr_name == name)
        .and_then(|(_, value)| value.as_deref())
}
