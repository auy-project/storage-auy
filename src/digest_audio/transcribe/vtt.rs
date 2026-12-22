//! Parser e renderização de transcrição: `WebVTT` validado, `SRT`, texto e `Markdown`.
//!
//! Todo texto do provider é dado não confiável: controles são removidos, `&`/`<`/`>` são
//! escapados, timestamps são validados e ordenados, e o total de caracteres é limitado.

use zeroize::Zeroize;

use crate::digest_error::DigestError;
use crate::digest_presentation::CaptionFormat;

/// Limite máximo de cues aceitos do provider para manter a saída limitada.
const MAX_CUES: usize = 1_024;

pub(super) struct Cue {
    start_ms: u64,
    end_ms: u64,
    text: String,
}

struct ParseState {
    previous_end: u64,
    remaining: u32,
}

/// Interpreta a saída do provider (`WebVTT` ou texto puro) e devolve cues sanitizados.
pub(super) fn parse_cues(
    raw: &str,
    duration_ms: u64,
    max_chars: u32,
) -> Result<Vec<Cue>, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.transcribe.parse", {
        parse_cues_inner(raw, duration_ms, max_chars)
    })
}

fn parse_cues_inner(raw: &str, duration_ms: u64, max_chars: u32) -> Result<Vec<Cue>, DigestError> {
    let mut normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let result = {
        let stripped = normalized.strip_prefix('\u{feff}').unwrap_or(&normalized);
        let trimmed = stripped.trim();
        if trimmed.is_empty() {
            Err(DigestError::TranscriptionFailed)
        } else if trimmed.starts_with("WEBVTT") {
            parse_vtt(trimmed, max_chars)
        } else {
            parse_plain(trimmed, duration_ms, max_chars)
        }
    };
    normalized.zeroize();
    result
}

fn parse_vtt(text: &str, max_chars: u32) -> Result<Vec<Cue>, DigestError> {
    let mut lines = text.lines();
    let header = lines.next().ok_or(DigestError::TranscriptionFailed)?;
    if !(header == "WEBVTT" || header.starts_with("WEBVTT ") || header.starts_with("WEBVTT\t")) {
        return Err(DigestError::TranscriptionFailed);
    }
    let mut cues = Vec::new();
    let mut block: Vec<&str> = Vec::new();
    let mut state = ParseState {
        previous_end: 0,
        remaining: max_chars,
    };
    for line in lines {
        if !line.trim().is_empty() {
            block.push(line);
            continue;
        }
        flush_vtt_block(&mut block, &mut cues, &mut state)?;
        if state.remaining == 0 || cues.len() >= MAX_CUES {
            break;
        }
    }
    flush_vtt_block(&mut block, &mut cues, &mut state)?;
    if cues.is_empty() {
        return Err(DigestError::TranscriptionFailed);
    }
    Ok(cues)
}

fn flush_vtt_block(
    block: &mut Vec<&str>,
    cues: &mut Vec<Cue>,
    state: &mut ParseState,
) -> Result<(), DigestError> {
    if block.is_empty() {
        return Ok(());
    }
    let first = block
        .first()
        .copied()
        .ok_or(DigestError::TranscriptionFailed)?;
    if first.starts_with("NOTE") {
        block.clear();
        return Ok(());
    }
    if first.starts_with("STYLE") || first.starts_with("REGION") {
        return Err(DigestError::TranscriptionFailed);
    }
    let (start_ms, end_ms, text) = parse_vtt_block(block)?;
    block.clear();
    if start_ms > end_ms || start_ms < state.previous_end {
        return Err(DigestError::TranscriptionFailed);
    }
    if text.is_empty() || state.remaining == 0 || cues.len() >= MAX_CUES {
        state.previous_end = end_ms;
        return Ok(());
    }
    let limit = usize::try_from(state.remaining).unwrap_or(usize::MAX);
    let truncated = truncate_chars(&text, limit);
    let used = u32::try_from(truncated.chars().count()).unwrap_or(u32::MAX);
    state.remaining = state.remaining.saturating_sub(used);
    state.previous_end = end_ms;
    if truncated.is_empty() {
        return Ok(());
    }
    cues.push(Cue {
        start_ms,
        end_ms,
        text: truncated.to_string(),
    });
    Ok(())
}

fn parse_vtt_block(block: &[&str]) -> Result<(u64, u64, String), DigestError> {
    let mut lines = block.iter().copied();
    let first = lines.next().ok_or(DigestError::TranscriptionFailed)?;
    let timing = if first.contains("-->") {
        first
    } else {
        lines.next().ok_or(DigestError::TranscriptionFailed)?
    };
    let Some((start_raw, end_raw)) = timing.split_once("-->") else {
        return Err(DigestError::TranscriptionFailed);
    };
    let start_ms = parse_timestamp_ms(start_raw.trim())?;
    let end_token = end_raw
        .split_whitespace()
        .next()
        .ok_or(DigestError::TranscriptionFailed)?;
    let end_ms = parse_timestamp_ms(end_token)?;
    let mut text = String::new();
    for line in lines {
        let clean = sanitize_text(line.trim());
        if clean.is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&clean);
    }
    Ok((start_ms, end_ms, text))
}

fn parse_timestamp_ms(raw: &str) -> Result<u64, DigestError> {
    let mut segments = raw.split(':');
    let first = segments.next().ok_or(DigestError::TranscriptionFailed)?;
    let second = segments.next().ok_or(DigestError::TranscriptionFailed)?;
    let third = segments.next();
    if segments.next().is_some() {
        return Err(DigestError::TranscriptionFailed);
    }
    let (hours_text, minutes_text, seconds_text) =
        third.map_or(("0", first, second), |third| (first, second, third));
    let Some((seconds_raw, millis_raw)) = seconds_text.split_once('.') else {
        return Err(DigestError::TranscriptionFailed);
    };
    if millis_raw.len() != 3 || !all_digits(millis_raw) {
        return Err(DigestError::TranscriptionFailed);
    }
    let hours = parse_bounded(hours_text)?;
    let minutes = parse_bounded(minutes_text)?;
    let seconds = parse_bounded(seconds_raw)?;
    let millis = parse_bounded(millis_raw)?;
    if minutes >= 60 || seconds >= 60 {
        return Err(DigestError::TranscriptionFailed);
    }
    let minutes_ms = minutes
        .checked_mul(60_000)
        .ok_or(DigestError::TranscriptionFailed)?;
    let seconds_ms = seconds
        .checked_mul(1_000)
        .ok_or(DigestError::TranscriptionFailed)?;
    hours
        .checked_mul(3_600_000)
        .and_then(|value| value.checked_add(minutes_ms))
        .and_then(|value| value.checked_add(seconds_ms))
        .and_then(|value| value.checked_add(millis))
        .ok_or(DigestError::TranscriptionFailed)
}

fn parse_bounded(raw: &str) -> Result<u64, DigestError> {
    if raw.is_empty() || !all_digits(raw) {
        return Err(DigestError::TranscriptionFailed);
    }
    raw.parse::<u64>()
        .map_err(|_| DigestError::TranscriptionFailed)
}

fn all_digits(raw: &str) -> bool {
    !raw.is_empty() && raw.bytes().all(|byte| byte.is_ascii_digit())
}

fn parse_plain(text: &str, duration_ms: u64, max_chars: u32) -> Result<Vec<Cue>, DigestError> {
    let clean = sanitize_text(text);
    if clean.is_empty() {
        return Err(DigestError::TranscriptionFailed);
    }
    let limit = usize::try_from(max_chars).unwrap_or(usize::MAX);
    let truncated = truncate_chars(&clean, limit);
    if truncated.is_empty() {
        return Err(DigestError::TranscriptionFailed);
    }
    Ok(vec![Cue {
        start_ms: 0,
        end_ms: duration_ms.max(1),
        text: truncated.to_string(),
    }])
}

fn sanitize_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_newline = false;
    for ch in raw.chars() {
        match ch {
            '&' => {
                out.push_str("&amp;");
                last_newline = false;
            }
            '<' => {
                out.push_str("&lt;");
                last_newline = false;
            }
            '>' => {
                out.push_str("&gt;");
                last_newline = false;
            }
            '\n' if !last_newline && !out.is_empty() => {
                out.push('\n');
                last_newline = true;
            }
            '\n' => {}
            '\t' => {
                out.push(' ');
                last_newline = false;
            }
            ch if ch.is_control() => {}
            ch => {
                out.push(ch);
                last_newline = false;
            }
        }
    }
    out.trim().to_string()
}

fn truncate_chars(raw: &str, limit: usize) -> &str {
    let mut end = 0_usize;
    let mut count = 0_usize;
    for (index, ch) in raw.char_indices() {
        if count >= limit {
            break;
        }
        end = index.saturating_add(ch.len_utf8());
        count = count.saturating_add(1);
    }
    raw.get(..end).unwrap_or("")
}

/// Renderiza os cues no formato pedido, sempre a partir do texto já sanitizado.
pub(super) fn render(format: CaptionFormat, cues: &[Cue]) -> String {
    commons_auy::auy_trace!(internal, "storage", "storage.digest.transcribe.render", {
        render_inner(format, cues)
    })
}

fn render_inner(format: CaptionFormat, cues: &[Cue]) -> String {
    match format {
        CaptionFormat::Vtt => render_vtt(cues),
        CaptionFormat::Srt => render_srt(cues),
        CaptionFormat::Text => render_text(cues),
        CaptionFormat::Markdown => render_markdown(cues),
    }
}

fn render_vtt(cues: &[Cue]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for cue in cues {
        out.push_str(&format_timestamp(cue.start_ms, '.'));
        out.push_str(" --> ");
        out.push_str(&format_timestamp(cue.end_ms, '.'));
        out.push('\n');
        out.push_str(&cue.text);
        out.push_str("\n\n");
    }
    out
}

fn render_srt(cues: &[Cue]) -> String {
    let mut out = String::new();
    for (index, cue) in cues.iter().enumerate() {
        let number = index.saturating_add(1);
        out.push_str(&number.to_string());
        out.push('\n');
        out.push_str(&format_timestamp(cue.start_ms, ','));
        out.push_str(" --> ");
        out.push_str(&format_timestamp(cue.end_ms, ','));
        out.push('\n');
        out.push_str(&cue.text);
        out.push_str("\n\n");
    }
    out
}

fn render_text(cues: &[Cue]) -> String {
    let mut out = String::new();
    for (index, cue) in cues.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&cue.text);
    }
    out
}

fn render_markdown(cues: &[Cue]) -> String {
    let mut out = String::new();
    for (index, cue) in cues.iter().enumerate() {
        if index > 0 {
            out.push_str("\n\n");
        }
        out.push_str(&escape_markdown(&cue.text));
    }
    out
}

fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(
            ch,
            '\\' | '`' | '*' | '_' | '[' | ']' | '(' | ')' | '#' | '!' | '|' | '~'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn format_timestamp(ms: u64, separator: char) -> String {
    let total_seconds = ms.checked_div(1_000).unwrap_or(0);
    let millis = ms.checked_rem(1_000).unwrap_or(0);
    let hours = total_seconds.checked_div(3_600).unwrap_or(0);
    let minutes = total_seconds
        .checked_rem(3_600)
        .unwrap_or(0)
        .checked_div(60)
        .unwrap_or(0);
    let seconds = total_seconds.checked_rem(60).unwrap_or(0);
    format!("{hours:02}:{minutes:02}:{seconds:02}{separator}{millis:03}")
}
