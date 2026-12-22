//! Parser e sanitizador determinístico de `WebVTT` para sidecar seguro.
//!
//! A entrada é texto não confiável da receita: `NOTE`/`STYLE`/`REGION` são descartados,
//! timestamps precisam ser válidos e monotônicos sem sobreposição, tags HTML/script são
//! removidas (incluindo o conteúdo de `script`/`style`) e `&`, `<`, `>` restantes são
//! escapados. A saída é `WebVTT` canônico, sem settings de região/posição.

use std::iter;

use crate::digest_error::DigestError;

const MAX_VTT_BYTES: usize = 262_144;
const MAX_LABEL_BYTES: usize = 128;
const MAX_LANGUAGE_BYTES: usize = 35;
const MILLIS_PER_SECOND: u64 = 1_000;
const MILLIS_PER_MINUTE: u64 = 60_000;
const MILLIS_PER_HOUR: u64 = 3_600_000;

/// Valida um idioma no subconjunto simplificado de `BCP-47` usado pelo contrato.
pub(super) fn validate_language(language: &str) -> Result<(), DigestError> {
    if language.is_empty() || language.len() > MAX_LANGUAGE_BYTES {
        return Err(DigestError::ConfigInvalid);
    }
    let mut parts = language.split('-');
    let Some(first) = parts.next() else {
        return Err(DigestError::ConfigInvalid);
    };
    if !(2..=8).contains(&first.len()) || !first.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return Err(DigestError::ConfigInvalid);
    }
    for part in parts {
        if !(1..=8).contains(&part.len()) || !part.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return Err(DigestError::ConfigInvalid);
        }
    }
    Ok(())
}

/// Valida o rótulo visível da faixa: texto curto, sem controle e não vazio.
pub(super) fn validate_label(label: &str) -> Result<(), DigestError> {
    if label.trim().is_empty()
        || label.len() > MAX_LABEL_BYTES
        || label.chars().any(char::is_control)
    {
        return Err(DigestError::ConfigInvalid);
    }
    Ok(())
}

/// Normaliza um `WebVTT` não confiável em saída canônica e livre de conteúdo ativo.
pub(super) fn sanitize_vtt(raw: &str) -> Result<String, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.video.subtitles", {
        sanitize_vtt_inner(raw)
    })
}

fn sanitize_vtt_inner(raw: &str) -> Result<String, DigestError> {
    if raw.is_empty() || raw.len() > MAX_VTT_BYTES {
        return Err(DigestError::ConfigInvalid);
    }
    if raw
        .chars()
        .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
    {
        return Err(DigestError::ConfigInvalid);
    }
    let without_bom = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let unified = without_bom.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = unified.lines();
    let Some(header) = lines.next() else {
        return Err(DigestError::ConfigInvalid);
    };
    if !valid_header(header) {
        return Err(DigestError::ConfigInvalid);
    }
    let mut cues = Vec::new();
    let mut block: Vec<&str> = Vec::new();
    let mut previous_end = 0_u64;
    for line in lines.chain(iter::once("")) {
        if line.trim().is_empty() {
            flush_block(&block, &mut previous_end, &mut cues)?;
            block.clear();
        } else {
            block.push(line);
        }
    }
    flush_block(&block, &mut previous_end, &mut cues)?;
    if cues.is_empty() {
        return Err(DigestError::ConfigInvalid);
    }
    let mut out = String::from("WEBVTT");
    for cue in cues {
        out.push_str("\n\n");
        out.push_str(&cue);
    }
    out.push('\n');
    Ok(out)
}

fn flush_block(
    block: &[&str],
    previous_end: &mut u64,
    cues: &mut Vec<String>,
) -> Result<(), DigestError> {
    if block.is_empty() {
        return Ok(());
    }
    if let Some(cue) = parse_block(block, previous_end)? {
        cues.push(cue);
    }
    Ok(())
}

fn valid_header(header: &str) -> bool {
    header == "WEBVTT"
        || header
            .strip_prefix("WEBVTT")
            .is_some_and(|rest| rest.starts_with(' ') || rest.starts_with('\t'))
}

fn parse_block(block: &[&str], previous_end: &mut u64) -> Result<Option<String>, DigestError> {
    let Some(first) = block.first() else {
        return Ok(None);
    };
    let first = first.trim();
    if is_keyword(first, "NOTE") || is_keyword(first, "STYLE") || is_keyword(first, "REGION") {
        return Ok(None);
    }
    let timing_index = block
        .iter()
        .position(|line| line.contains("-->"))
        .ok_or(DigestError::ConfigInvalid)?;
    if timing_index > 1 {
        return Err(DigestError::ConfigInvalid);
    }
    let timing_line = block
        .get(timing_index)
        .ok_or(DigestError::ConfigInvalid)?
        .trim();
    let (start_raw, rest) = timing_line
        .split_once("-->")
        .ok_or(DigestError::ConfigInvalid)?;
    let end_raw = rest
        .split_whitespace()
        .next()
        .ok_or(DigestError::ConfigInvalid)?;
    let start = parse_timestamp(start_raw.trim())?;
    let end = parse_timestamp(end_raw)?;
    if end <= start || start < *previous_end {
        return Err(DigestError::ConfigInvalid);
    }
    *previous_end = end;
    let mut payload = Vec::new();
    for line in block.iter().skip(timing_index.saturating_add(1)) {
        let sanitized = sanitize_cue_line(line);
        if !sanitized.is_empty() {
            payload.push(sanitized);
        }
    }
    if payload.is_empty() {
        return Err(DigestError::ConfigInvalid);
    }
    Ok(Some(format!(
        "{} --> {}\n{}",
        format_timestamp(start),
        format_timestamp(end),
        payload.join("\n")
    )))
}

fn is_keyword(line: &str, keyword: &str) -> bool {
    line == keyword
        || line
            .strip_prefix(keyword)
            .is_some_and(|rest| rest.starts_with(' ') || rest.starts_with('\t'))
}

fn parse_timestamp(raw: &str) -> Result<u64, DigestError> {
    let (clock, millis_raw) = raw.split_once('.').ok_or(DigestError::ConfigInvalid)?;
    if millis_raw.len() != 3 || !millis_raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(DigestError::ConfigInvalid);
    }
    let millis = millis_raw
        .parse::<u64>()
        .map_err(|_| DigestError::ConfigInvalid)?;
    let mut parts = clock.split(':');
    let first = parts.next().ok_or(DigestError::ConfigInvalid)?;
    let second = parts.next();
    let third = parts.next();
    if parts.next().is_some() {
        return Err(DigestError::ConfigInvalid);
    }
    let (hours, minutes, seconds) = match (second, third) {
        (Some(seconds), None) => (0_u64, parse_component(first)?, parse_component(seconds)?),
        (Some(minutes), Some(seconds)) => (
            parse_component(first)?,
            parse_component(minutes)?,
            parse_component(seconds)?,
        ),
        _ => return Err(DigestError::ConfigInvalid),
    };
    if minutes >= 60 || seconds >= 60 {
        return Err(DigestError::ConfigInvalid);
    }
    hours
        .checked_mul(MILLIS_PER_HOUR)
        .and_then(|value| {
            minutes
                .checked_mul(MILLIS_PER_MINUTE)
                .and_then(|part| value.checked_add(part))
        })
        .and_then(|value| {
            seconds
                .checked_mul(MILLIS_PER_SECOND)
                .and_then(|part| value.checked_add(part))
        })
        .and_then(|value| value.checked_add(millis))
        .ok_or(DigestError::ConfigInvalid)
}

fn parse_component(raw: &str) -> Result<u64, DigestError> {
    if raw.is_empty() || raw.len() > 6 || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(DigestError::ConfigInvalid);
    }
    raw.parse::<u64>().map_err(|_| DigestError::ConfigInvalid)
}

fn format_timestamp(total_ms: u64) -> String {
    let hours = total_ms.checked_div(MILLIS_PER_HOUR).unwrap_or(0);
    let after_hours = total_ms.checked_rem(MILLIS_PER_HOUR).unwrap_or(0);
    let minutes = after_hours.checked_div(MILLIS_PER_MINUTE).unwrap_or(0);
    let after_minutes = after_hours.checked_rem(MILLIS_PER_MINUTE).unwrap_or(0);
    let seconds = after_minutes.checked_div(MILLIS_PER_SECOND).unwrap_or(0);
    let millis = after_minutes.checked_rem(MILLIS_PER_SECOND).unwrap_or(0);
    format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}")
}

fn sanitize_cue_line(line: &str) -> String {
    let stripped = strip_tags(line);
    let escaped = escape_text(&stripped);
    escaped.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut index = 0_usize;
    while index < input.len() {
        let Some(rest) = input.get(index..) else {
            break;
        };
        let Some(open_rel) = rest.find('<') else {
            out.push_str(rest);
            break;
        };
        let open = index.saturating_add(open_rel);
        if let Some(before) = input.get(index..open) {
            out.push_str(before);
        }
        let Some(after_open) = input.get(open.saturating_add(1)..) else {
            break;
        };
        let Some(close_rel) = after_open.find('>') else {
            push_remaining(&mut out, input, open);
            break;
        };
        let close = open.saturating_add(1).saturating_add(close_rel);
        let tag_body = after_open.get(..close_rel).unwrap_or("");
        let trimmed = tag_body.trim_start();
        let is_closing = trimmed.starts_with('/');
        let name = trimmed
            .trim_start_matches('/')
            .split([' ', '\t', '\n', '\r', '/'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if !is_closing && (name == "script" || name == "style") {
            index = skip_raw_element(input, close.saturating_add(1), &name);
        } else {
            index = close.saturating_add(1);
        }
    }
    out
}

fn push_remaining(out: &mut String, input: &str, open: usize) {
    if let Some(tail) = input.get(open..) {
        out.push_str(tail);
    }
}

fn skip_raw_element(input: &str, start: usize, name: &str) -> usize {
    let needle = format!("</{name}");
    let Some(tail) = input.get(start..) else {
        return input.len();
    };
    let Some(rel) = find_ascii_ci(tail, &needle) else {
        return input.len();
    };
    let close_open = start.saturating_add(rel);
    let Some(close_tail) = input.get(close_open..) else {
        return input.len();
    };
    let Some(gt_rel) = close_tail.find('>') else {
        return input.len();
    };
    close_open.saturating_add(gt_rel).saturating_add(1)
}

fn find_ascii_ci(haystack: &str, needle: &str) -> Option<usize> {
    let needle_bytes = needle.as_bytes();
    if needle_bytes.is_empty() || haystack.len() < needle_bytes.len() {
        return None;
    }
    haystack
        .as_bytes()
        .windows(needle_bytes.len())
        .position(|window| window.eq_ignore_ascii_case(needle_bytes))
}

fn escape_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for character in input.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}
