//! Serialização allowlist do tokenizador de documentos.

#![allow(
    clippy::redundant_pub_crate,
    clippy::excessive_nesting,
    clippy::too_many_lines,
    clippy::useless_let_if_seq,
    reason = "parser/serializador linear de allowlist com mapeamento explícito por tag"
)]

use super::attrs::{
    attr_value, clean_lang, clean_scope, clean_text, decode_entities, push_escaped_attr,
    push_escaped_html_text, push_escaped_markdown, push_span_attr, safe_url,
};
use super::{Frame, LinkPolicy, Mode, Sanitizer, VOID_TAGS};

impl Sanitizer {
    pub(super) fn open_html(&mut self, tag: &'static str, attrs: &[(String, Option<String>)]) {
        let href_out = if tag == "a" {
            if self.links == LinkPolicy::Strip {
                return;
            }
            let Some(raw) = attr_value(attrs, "href") else {
                return;
            };
            let Some(safe) = safe_url(raw) else {
                return;
            };
            Some(safe)
        } else {
            None
        };
        let mut out = String::from("<");
        out.push_str(tag);
        if let Some(raw) = attr_value(attrs, "title") {
            let decoded = decode_entities(raw);
            let cleaned = clean_text(&decoded, 256);
            if !cleaned.is_empty() {
                out.push_str(" title=\"");
                push_escaped_attr(&mut out, &cleaned);
                out.push('"');
            }
        }
        if let Some(raw) = attr_value(attrs, "lang") {
            let decoded = decode_entities(raw);
            if let Some(lang) = clean_lang(&decoded) {
                out.push_str(" lang=\"");
                push_escaped_attr(&mut out, &lang);
                out.push('"');
            }
        }
        if let Some(url) = &href_out {
            out.push_str(" href=\"");
            push_escaped_attr(&mut out, url);
            out.push_str("\" rel=\"noopener noreferrer\"");
        }
        if tag == "th"
            && let Some(scope) =
                attr_value(attrs, "scope").and_then(|raw| clean_scope(&decode_entities(raw)))
        {
            out.push_str(" scope=\"");
            out.push_str(scope);
            out.push('"');
        }
        if matches!(tag, "th" | "td") {
            push_span_attr(&mut out, attrs, "colspan");
            push_span_attr(&mut out, attrs, "rowspan");
        }
        out.push('>');
        self.out.push_str(&out);
        if tag == "h1" {
            self.set_h1();
        }
        if tag == "main" {
            self.saw_main = 1;
        }
        if !VOID_TAGS.contains(&tag) {
            self.stack.push(Frame {
                name: tag,
                href: href_out,
            });
        }
    }

    pub(super) fn open_markdown(&mut self, tag: &'static str, attrs: &[(String, Option<String>)]) {
        let href_out = if tag == "a" {
            if self.links == LinkPolicy::Strip {
                return;
            }
            let Some(raw) = attr_value(attrs, "href") else {
                return;
            };
            let Some(safe) = safe_url(raw) else {
                return;
            };
            self.out.push('[');
            Some(safe)
        } else {
            None
        };
        match tag {
            "h1" => {
                self.block_break();
                self.out.push_str("# ");
                self.set_h1();
            }
            "h2" => {
                self.block_break();
                self.out.push_str("## ");
            }
            "h3" => {
                self.block_break();
                self.out.push_str("### ");
            }
            "h4" => {
                self.block_break();
                self.out.push_str("#### ");
            }
            "h5" => {
                self.block_break();
                self.out.push_str("##### ");
            }
            "h6" => {
                self.block_break();
                self.out.push_str("###### ");
            }
            "p" => self.block_break(),
            "br" | "ul" | "ol" | "table" | "section" | "article" | "main" | "header" | "footer" => {
                self.out.push('\n');
            }
            "strong" => self.out.push_str("**"),
            "em" => self.out.push('*'),
            "code" => self.out.push('`'),
            "pre" => {
                self.block_break();
                self.out.push_str("~~~\n");
            }
            "li" => {
                self.out.push('\n');
                if self.in_ordered_list() {
                    self.out.push_str("1. ");
                } else {
                    self.out.push_str("- ");
                }
            }
            "blockquote" => {
                self.block_break();
                self.out.push_str("> ");
            }
            "tr" => {
                self.out.push('\n');
                self.out.push('|');
            }
            "th" | "td" => self.out.push(' '),
            _ => {}
        }
        if !VOID_TAGS.contains(&tag) {
            self.stack.push(Frame {
                name: tag,
                href: href_out,
            });
        }
    }

    fn in_ordered_list(&self) -> bool {
        self.stack
            .iter()
            .rev()
            .find(|frame| matches!(frame.name, "ul" | "ol"))
            .is_some_and(|frame| frame.name == "ol")
    }

    fn block_break(&mut self) {
        if self.out.is_empty() || self.out.ends_with("\n\n") {
            return;
        }
        if self.out.ends_with('\n') {
            self.out.push('\n');
        } else {
            self.out.push_str("\n\n");
        }
    }

    pub(super) fn close_tag(&mut self, tag: &'static str) {
        while let Some(frame) = self.stack.pop() {
            self.emit_close(&frame);
            if frame.name == tag {
                break;
            }
        }
    }

    pub(super) fn close_all(&mut self) {
        while let Some(frame) = self.stack.pop() {
            self.emit_close(&frame);
        }
    }

    fn emit_close(&mut self, frame: &Frame) {
        match self.mode {
            Mode::Html => {
                if !VOID_TAGS.contains(&frame.name) {
                    self.out.push_str("</");
                    self.out.push_str(frame.name);
                    self.out.push('>');
                }
            }
            Mode::Markdown => match frame.name {
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "table" | "ul" | "ol"
                | "li" | "section" | "article" | "main" | "header" | "footer" => {
                    self.out.push('\n');
                }
                "p" => self.out.push_str("\n\n"),
                "strong" => self.out.push_str("**"),
                "em" => self.out.push('*'),
                "code" => self.out.push('`'),
                "pre" => self.out.push_str("\n~~~\n"),
                "th" | "td" => self.out.push_str(" |"),
                "thead" => self.out.push_str("\n| --- |"),
                "a" => {
                    if let Some(href) = &frame.href {
                        self.out.push_str("](");
                        self.out.push_str(href);
                        self.out.push(')');
                    }
                }
                _ => {}
            },
        }
    }

    pub(super) fn push_text(&mut self, ch: char) {
        if ch == '\0' {
            return;
        }
        if ch.is_control() && !matches!(ch, '\n' | '\r' | '\t') {
            return;
        }
        self.text_chars = self.text_chars.saturating_add(1);
        match self.mode {
            Mode::Html => push_escaped_html_text(&mut self.out, ch),
            Mode::Markdown => push_escaped_markdown(&mut self.out, ch),
        }
    }

    pub(super) fn into_markdown(self) -> String {
        let mut text = self.out.trim_end().to_string();
        if !text.is_empty() {
            text.push('\n');
        }
        text
    }
}
