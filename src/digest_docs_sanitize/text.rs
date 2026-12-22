//! Conversões determinísticas entre texto, Markdown e o fragmento HTML sanitizado.

#![allow(
    clippy::redundant_pub_crate,
    clippy::excessive_nesting,
    clippy::too_many_lines,
    clippy::useless_let_if_seq,
    reason = "parser/serializador linear de allowlist com mapeamento explícito por tag"
)]

use html_auy::escape;

use super::attrs::{clean_lang, clean_text, push_escaped_attr, push_escaped_html_text, safe_url};
use super::{LinkPolicy, SanitizedDocument};

pub(crate) fn text_to_html(input: &str) -> SanitizedDocument {
    let mut fragment = String::new();
    let mut paragraph = String::new();
    for line in input.lines() {
        if line.trim().is_empty() {
            flush_paragraph(&mut fragment, &mut paragraph);
            continue;
        }
        if !paragraph.is_empty() {
            paragraph.push_str("<br>");
        }
        for ch in line.chars() {
            if ch == '\r' {
                continue;
            }
            push_escaped_html_text(&mut paragraph, if ch == '\t' { ' ' } else { ch });
        }
    }
    flush_paragraph(&mut fragment, &mut paragraph);
    SanitizedDocument {
        fragment,
        text_chars: u64::try_from(input.chars().count()).unwrap_or(u64::MAX),
        saw_h1: 0,
        saw_main: 0,
    }
}

pub(crate) fn render_document(doc: &SanitizedDocument, title: &str, language: &str) -> String {
    let mut title_clean = clean_text(title, 256);
    if title_clean.is_empty() {
        title_clean = String::from("Document");
    }
    let lang_clean = clean_lang(language).unwrap_or_else(|| String::from("und"));
    let mut out = String::with_capacity(doc.fragment.len().saturating_add(256));
    out.push_str("<!DOCTYPE html>\n<html lang=\"");
    push_escaped_attr(&mut out, &lang_clean);
    out.push_str("\">\n<head>\n<meta charset=\"utf-8\">\n<title>");
    escape::text(&mut out, &title_clean);
    out.push_str("</title>\n</head>\n<body>\n");
    let heading = if doc.saw_h1() {
        String::new()
    } else {
        let mut heading = String::from("<h1>");
        escape::text(&mut heading, &title_clean);
        heading.push_str("</h1>\n");
        heading
    };
    if doc.saw_main() {
        out.push_str(&heading);
        out.push_str(&doc.fragment);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    } else {
        out.push_str("<main>\n");
        out.push_str(&heading);
        out.push_str(&doc.fragment);
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str("</main>\n");
    }
    out.push_str("</body>\n</html>\n");
    out
}

fn flush_paragraph(fragment: &mut String, paragraph: &mut String) {
    if paragraph.is_empty() {
        return;
    }
    fragment.push_str("<p>");
    fragment.push_str(paragraph);
    fragment.push_str("</p>\n");
    paragraph.clear();
}

fn heading_levels(trimmed: &str) -> Option<usize> {
    let hashes = trimmed.chars().take_while(|ch| *ch == '#').count();
    if (1..=6).contains(&hashes) && trimmed.chars().nth(hashes) == Some(' ') {
        Some(hashes)
    } else {
        None
    }
}

fn strip_heading(trimmed: &str, hashes: usize) -> String {
    trimmed
        .chars()
        .skip(hashes.saturating_add(1))
        .collect::<String>()
}

fn ordered_item(trimmed: &str) -> Option<&str> {
    let mut chars = trimmed.chars();
    let mut digits = 0_usize;
    while chars.next().is_some_and(|ch| ch.is_ascii_digit()) {
        digits = digits.saturating_add(1);
    }
    if digits == 0 {
        return None;
    }
    chars.as_str().strip_prefix(". ")
}

fn list_item(trimmed: &str) -> Option<&str> {
    trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
}

fn close_list(fragment: &mut String, list: &mut Option<&'static str>) {
    if let Some(kind) = list.take() {
        fragment.push_str("</");
        fragment.push_str(kind);
        fragment.push_str(">\n");
    }
}

pub(crate) fn markdown_to_html(input: &str, links: LinkPolicy) -> SanitizedDocument {
    let mut fragment = String::new();
    let mut paragraph = String::new();
    let mut code = String::new();
    let mut in_code = false;
    let mut list: Option<&'static str> = None;
    let mut saw_h1 = 0_u8;
    for line in input.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            if in_code {
                fragment.push_str("<pre><code>");
                fragment.push_str(&code);
                fragment.push_str("</code></pre>\n");
                code.clear();
                in_code = false;
            } else {
                flush_paragraph(&mut fragment, &mut paragraph);
                close_list(&mut fragment, &mut list);
                in_code = true;
            }
            continue;
        }
        if in_code {
            for ch in line.chars() {
                push_escaped_html_text(&mut code, if ch == '\t' { ' ' } else { ch });
            }
            code.push('\n');
            continue;
        }
        if trimmed.is_empty() {
            flush_paragraph(&mut fragment, &mut paragraph);
            close_list(&mut fragment, &mut list);
            continue;
        }
        if let Some(level) = heading_levels(trimmed) {
            flush_paragraph(&mut fragment, &mut paragraph);
            close_list(&mut fragment, &mut list);
            let (open, close) = match level {
                1 => ("<h1>", "</h1>"),
                2 => ("<h2>", "</h2>"),
                3 => ("<h3>", "</h3>"),
                4 => ("<h4>", "</h4>"),
                5 => ("<h5>", "</h5>"),
                _ => ("<h6>", "</h6>"),
            };
            if level == 1 {
                saw_h1 = 1;
            }
            let body = strip_heading(trimmed, level);
            fragment.push_str(open);
            fragment.push_str(&inline_markdown_to_html(&body, links));
            fragment.push_str(close);
            fragment.push('\n');
            continue;
        }
        if let Some(item) = list_item(trimmed) {
            flush_paragraph(&mut fragment, &mut paragraph);
            if list != Some("ul") {
                close_list(&mut fragment, &mut list);
                fragment.push_str("<ul>\n");
                list = Some("ul");
            }
            fragment.push_str("<li>");
            fragment.push_str(&inline_markdown_to_html(item, links));
            fragment.push_str("</li>\n");
            continue;
        }
        if let Some(item) = ordered_item(trimmed) {
            flush_paragraph(&mut fragment, &mut paragraph);
            if list != Some("ol") {
                close_list(&mut fragment, &mut list);
                fragment.push_str("<ol>\n");
                list = Some("ol");
            }
            fragment.push_str("<li>");
            fragment.push_str(&inline_markdown_to_html(item, links));
            fragment.push_str("</li>\n");
            continue;
        }
        if let Some(quote) = trimmed.strip_prefix("> ") {
            flush_paragraph(&mut fragment, &mut paragraph);
            close_list(&mut fragment, &mut list);
            fragment.push_str("<blockquote><p>");
            fragment.push_str(&inline_markdown_to_html(quote, links));
            fragment.push_str("</p></blockquote>\n");
            continue;
        }
        let rendered = inline_markdown_to_html(trimmed, links);
        if !paragraph.is_empty() {
            paragraph.push(' ');
        }
        paragraph.push_str(&rendered);
    }
    if in_code {
        fragment.push_str("<pre><code>");
        fragment.push_str(&code);
        fragment.push_str("</code></pre>\n");
    }
    flush_paragraph(&mut fragment, &mut paragraph);
    close_list(&mut fragment, &mut list);
    SanitizedDocument {
        fragment,
        text_chars: u64::try_from(input.chars().count()).unwrap_or(u64::MAX),
        saw_h1,
        saw_main: 0,
    }
}

fn parse_md_link(chars: &[char], start: usize) -> Option<(String, String, usize)> {
    let label_start = start.saturating_add(1);
    let mut probe = label_start;
    while probe < chars.len() && probe < start.saturating_add(257) {
        match chars.get(probe).copied() {
            Some(']') => break,
            Some('[') | None => return None,
            Some(_) => probe = probe.saturating_add(1),
        }
    }
    if chars.get(probe).copied() != Some(']') {
        return None;
    }
    let label: String = chars
        .get(label_start..probe)?
        .iter()
        .collect::<String>()
        .trim()
        .to_string();
    let open = probe.saturating_add(1);
    if chars.get(open).copied() != Some('(') {
        return None;
    }
    let url_start = open.saturating_add(1);
    let mut close = url_start;
    while close < chars.len() && close < url_start.saturating_add(513) {
        match chars.get(close).copied() {
            Some(')') => break,
            Some('<') | None => return None,
            Some(_) => close = close.saturating_add(1),
        }
    }
    if chars.get(close).copied() != Some(')') {
        return None;
    }
    let url: String = chars
        .get(url_start..close)?
        .iter()
        .collect::<String>()
        .trim()
        .to_string();
    Some((label, url, close.saturating_add(1)))
}

fn inline_markdown_to_html(input: &str, links: LinkPolicy) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len().saturating_add(16));
    let mut idx = 0_usize;
    while let Some(ch) = chars.get(idx).copied() {
        match ch {
            '\\' => {
                if let Some(next) = chars.get(idx.saturating_add(1)).copied()
                    && matches!(next, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#')
                {
                    push_escaped_html_text(&mut out, next);
                    idx = idx.saturating_add(2);
                    continue;
                }
                push_escaped_html_text(&mut out, ch);
                idx = idx.saturating_add(1);
            }
            '`' => {
                let start = idx.saturating_add(1);
                let mut close = start;
                let limit = start.saturating_add(512);
                while close < chars.len() && close < limit {
                    if chars.get(close).copied() == Some('`') {
                        break;
                    }
                    close = close.saturating_add(1);
                }
                if chars.get(close).copied() == Some('`')
                    && let Some(content) = chars.get(start..close)
                {
                    out.push_str("<code>");
                    for value in content {
                        push_escaped_html_text(&mut out, *value);
                    }
                    out.push_str("</code>");
                    idx = close.saturating_add(1);
                } else {
                    push_escaped_html_text(&mut out, ch);
                    idx = idx.saturating_add(1);
                }
            }
            '[' => {
                if let Some((label, url, next)) = parse_md_link(&chars, idx) {
                    if links == LinkPolicy::Keep
                        && let Some(safe) = safe_url(&url)
                    {
                        out.push_str("<a href=\"");
                        push_escaped_attr(&mut out, &safe);
                        out.push_str("\" rel=\"noopener noreferrer\">");
                        for label_ch in label.chars() {
                            push_escaped_html_text(&mut out, label_ch);
                        }
                        out.push_str("</a>");
                    } else {
                        for label_ch in label.chars() {
                            push_escaped_html_text(&mut out, label_ch);
                        }
                    }
                    idx = next;
                } else {
                    push_escaped_html_text(&mut out, ch);
                    idx = idx.saturating_add(1);
                }
            }
            _ => {
                push_escaped_html_text(&mut out, ch);
                idx = idx.saturating_add(1);
            }
        }
    }
    out
}
