//! Sanitizador HTML server-side de passagem única e conversões textuais determinísticas.
//!
//! O tokenizador lê a entrada uma única vez e só emite tags/atributos da allowlist; texto é
//! sempre escapado, comentários e tags ativas são descartados, e URLs remotas nunca são buscadas.
//! O builder `html-auy` não participa da sanitização.

#![allow(
    clippy::excessive_nesting,
    clippy::redundant_pub_crate,
    clippy::too_many_lines,
    clippy::useless_let_if_seq,
    reason = "tokenizador linear de allowlist com ramos explícitos por contexto"
)]

#[path = "digest_docs_sanitize/attrs.rs"]
mod attrs;
#[path = "digest_docs_sanitize/serialize.rs"]
mod serialize;
#[path = "digest_docs_sanitize/text.rs"]
mod text;

use self::attrs::{canonical_tag, decode_one_entity};

pub(crate) use self::text::{markdown_to_html, render_document, text_to_html};

const ALLOWED_TAGS: &[&str] = &[
    "p",
    "br",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "strong",
    "em",
    "code",
    "pre",
    "blockquote",
    "table",
    "thead",
    "tbody",
    "tr",
    "th",
    "td",
    "a",
    "section",
    "article",
    "main",
    "header",
    "footer",
];
const VOID_TAGS: &[&str] = &["br"];
const DROP_CONTENT_TAGS: &[&str] = &[
    "script",
    "style",
    "title",
    "textarea",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "noscript",
    "template",
    "svg",
    "math",
    "object",
    "plaintext",
];
const MAX_ATTRS: usize = 64;
const MAX_ATTR_NAME: usize = 64;
const MAX_ATTR_VALUE: usize = 2048;
const CHARS_PER_PAGE: u64 = 1800;

/// Política explícita de links; nunca busca destinos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkPolicy {
    /// Mantém links com esquema seguro (http/https/mailto/relativo) e `rel` fixo.
    Keep,
    /// Remove tags `<a>` preservando o texto.
    Strip,
}

/// Fragmento sanitizado pronto para compor o documento final.
pub(crate) struct SanitizedDocument {
    pub(crate) fragment: String,
    pub(crate) text_chars: u64,
    saw_h1: u8,
    saw_main: u8,
}

impl SanitizedDocument {
    pub(crate) const fn saw_h1(&self) -> bool {
        self.saw_h1 != 0
    }

    pub(crate) const fn saw_main(&self) -> bool {
        self.saw_main != 0
    }

    pub(crate) fn estimated_pages(&self) -> u64 {
        self.text_chars.div_ceil(CHARS_PER_PAGE).max(1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Html,
    Markdown,
}

struct Frame {
    name: &'static str,
    href: Option<String>,
}

struct Sanitizer {
    chars: Vec<char>,
    pos: usize,
    out: String,
    stack: Vec<Frame>,
    mode: Mode,
    links: LinkPolicy,
    text_chars: u64,
    saw_h1: u8,
    saw_main: u8,
}

impl Sanitizer {
    fn new(input: &str, mode: Mode, links: LinkPolicy) -> Self {
        let capacity = input.len().saturating_add(64);
        Self {
            chars: input.chars().collect(),
            pos: 0,
            out: String::with_capacity(capacity),
            stack: Vec::new(),
            mode,
            links,
            text_chars: 0,
            saw_h1: 0,
            saw_main: 0,
        }
    }

    fn run(&mut self) {
        while let Some(ch) = self.peek() {
            if ch == '<' {
                if !self.consume_markup() {
                    self.push_text('<');
                    self.advance();
                }
            } else if ch == '&' && self.consume_entity() {
                // Entidade decodificada uma vez e reescapada por contexto.
            } else {
                self.push_text(ch);
                self.advance();
            }
        }
        self.close_all();
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos.saturating_add(offset)).copied()
    }

    fn advance(&mut self) {
        self.pos = self.pos.saturating_add(1);
    }

    fn matches_lit(&self, lit: &str) -> bool {
        lit.chars()
            .enumerate()
            .all(|(offset, ch)| self.peek_at(offset) == Some(ch))
    }

    fn skip_until_lit(&mut self, lit: &str) {
        let len = lit.chars().count();
        while self.pos < self.chars.len() {
            if self.matches_lit(lit) {
                self.pos = self.pos.saturating_add(len);
                return;
            }
            self.advance();
        }
        self.pos = self.chars.len();
    }

    fn skip_to_gt(&mut self) {
        while let Some(ch) = self.peek() {
            self.advance();
            if ch == '>' {
                break;
            }
        }
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.advance();
        }
    }

    fn consume_markup(&mut self) -> bool {
        match self.peek_at(1) {
            Some('!') => {
                self.skip_bang();
                true
            }
            Some('?') => {
                self.skip_to_gt();
                true
            }
            Some('/') => {
                self.parse_close();
                true
            }
            Some(ch) if ch.is_ascii_alphabetic() => {
                self.parse_open();
                true
            }
            _ => false,
        }
    }

    fn skip_bang(&mut self) {
        if self.matches_lit("<!--") {
            self.pos = self.pos.saturating_add(4);
            self.skip_comment();
        } else if self.matches_lit("<![CDATA[") {
            self.pos = self.pos.saturating_add(9);
            self.skip_until_lit("]]>");
        } else {
            self.skip_to_gt();
        }
    }

    fn skip_comment(&mut self) {
        while self.pos < self.chars.len() {
            if self.matches_lit("-->") {
                self.pos = self.pos.saturating_add(3);
                return;
            }
            if self.matches_lit("--!>") {
                self.pos = self.pos.saturating_add(4);
                return;
            }
            self.advance();
        }
        self.pos = self.chars.len();
    }

    fn parse_close(&mut self) {
        self.pos = self.pos.saturating_add(2);
        let name = self.read_name();
        self.skip_to_gt();
        if let Some(tag) = canonical_tag(&name) {
            self.close_tag(tag);
        }
    }

    fn parse_open(&mut self) {
        self.advance();
        let name = self.read_name();
        let attrs = self.read_attrs();
        if let Some(tag) = canonical_tag(&name) {
            match self.mode {
                Mode::Html => self.open_html(tag, &attrs),
                Mode::Markdown => self.open_markdown(tag, &attrs),
            }
        } else if DROP_CONTENT_TAGS.contains(&name.as_str()) {
            self.skip_until_close(&name);
        }
    }

    fn read_name(&mut self) -> String {
        let mut name = String::new();
        while let Some(ch) = self.peek() {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                if name.len() < MAX_ATTR_NAME {
                    name.push(ch.to_ascii_lowercase());
                }
                self.advance();
            } else {
                break;
            }
        }
        name
    }

    fn read_attrs(&mut self) -> Vec<(String, Option<String>)> {
        let mut attrs = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                None => break,
                Some('>') => {
                    self.advance();
                    break;
                }
                Some('/') => {
                    self.advance();
                    if self.peek() == Some('>') {
                        self.advance();
                        break;
                    }
                }
                Some(_) => {
                    let name = self.read_attr_name();
                    if name.is_empty() {
                        self.advance();
                        continue;
                    }
                    self.skip_ws();
                    let value = if self.peek() == Some('=') {
                        self.advance();
                        self.skip_ws();
                        Some(self.read_attr_value())
                    } else {
                        None
                    };
                    if attrs.len() < MAX_ATTRS {
                        attrs.push((name, value));
                    }
                }
            }
        }
        attrs
    }

    fn read_attr_name(&mut self) -> String {
        let mut name = String::new();
        while let Some(ch) = self.peek() {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.') {
                if name.len() < MAX_ATTR_NAME {
                    name.push(ch.to_ascii_lowercase());
                }
                self.advance();
            } else {
                break;
            }
        }
        name
    }

    fn read_attr_value(&mut self) -> String {
        let mut value = String::new();
        match self.peek() {
            Some(quote @ ('"' | '\'')) => {
                self.advance();
                while let Some(ch) = self.peek() {
                    if ch == quote {
                        self.advance();
                        break;
                    }
                    if value.chars().count() < MAX_ATTR_VALUE {
                        value.push(ch);
                    }
                    self.advance();
                }
            }
            _ => {
                while let Some(ch) = self.peek() {
                    if ch.is_whitespace() || matches!(ch, '>' | '<') {
                        break;
                    }
                    if value.chars().count() < MAX_ATTR_VALUE {
                        value.push(ch);
                    }
                    self.advance();
                }
            }
        }
        value
    }

    fn skip_until_close(&mut self, name: &str) {
        while self.pos < self.chars.len() {
            if self.peek() == Some('<') && self.peek_at(1) == Some('/') {
                let mut probe = self.pos.saturating_add(2);
                while self
                    .chars
                    .get(probe)
                    .copied()
                    .is_some_and(char::is_whitespace)
                {
                    probe = probe.saturating_add(1);
                }
                let mut found = String::new();
                while let Some(ch) = self.chars.get(probe).copied() {
                    if ch.is_ascii_alphanumeric() {
                        if found.len() < MAX_ATTR_NAME {
                            found.push(ch.to_ascii_lowercase());
                        }
                        probe = probe.saturating_add(1);
                    } else {
                        break;
                    }
                }
                if found == name {
                    self.pos = probe;
                    self.skip_to_gt();
                    return;
                }
            }
            self.advance();
        }
        self.pos = self.chars.len();
    }

    fn consume_entity(&mut self) -> bool {
        let start = self.pos.saturating_add(1);
        let limit = self.pos.saturating_add(17);
        let mut probe = start;
        let mut semi = None;
        while probe < self.chars.len() && probe < limit {
            match self.chars.get(probe).copied() {
                Some(';') => {
                    semi = Some(probe);
                    break;
                }
                Some('<') | None => break,
                Some(ch) if ch.is_whitespace() => break,
                Some(_) => probe = probe.saturating_add(1),
            }
        }
        let Some(end) = semi else {
            return false;
        };
        let Some(entity) = self.chars.get(start..end) else {
            return false;
        };
        let text: String = entity.iter().collect();
        let Some(decoded) = decode_one_entity(&text) else {
            return false;
        };
        self.push_text(decoded);
        self.pos = end.saturating_add(1);
        true
    }

    fn set_h1(&mut self) {
        self.saw_h1 = 1;
    }
}

pub(crate) fn sanitize_html(input: &str, links: LinkPolicy) -> SanitizedDocument {
    commons_auy::auy_trace!(internal, "storage", "storage.digest.docs.sanitize_html", {
        sanitize_html_inner(input, links)
    })
}

fn sanitize_html_inner(input: &str, links: LinkPolicy) -> SanitizedDocument {
    let mut sanitizer = Sanitizer::new(input, Mode::Html, links);
    sanitizer.run();
    SanitizedDocument {
        fragment: sanitizer.out,
        text_chars: sanitizer.text_chars,
        saw_h1: sanitizer.saw_h1,
        saw_main: sanitizer.saw_main,
    }
}

pub(crate) fn to_markdown(input: &str, links: LinkPolicy) -> String {
    commons_auy::auy_trace!(internal, "storage", "storage.digest.docs.to_markdown", {
        to_markdown_inner(input, links)
    })
}

fn to_markdown_inner(input: &str, links: LinkPolicy) -> String {
    let mut sanitizer = Sanitizer::new(input, Mode::Markdown, links);
    sanitizer.run();
    sanitizer.into_markdown()
}
