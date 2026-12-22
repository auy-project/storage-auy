//! Renderização determinística: CSV RFC 4180 explícito e tabela HTML semântica via `html-auy`.

use html_auy::{
    Caption, Cell, DataCell, HeaderCell, Lang, Markup, Page, Phrasing, Render, Row, ShellData,
    Table, TableBody, TableHead, Text, View, html,
};

use super::{CsvPolicy, RawSheet, SpreadsheetRecipe};
use crate::digest_error::DigestError;

/// Gera CSV UTF-8 RFC 4180 com CRLF, quoting mínimo e política de injeção explícita.
pub(super) fn csv_bytes(
    sheet: &RawSheet,
    policy: CsvPolicy,
    max_bytes: u64,
) -> Result<Vec<u8>, DigestError> {
    let mut out = String::new();
    for (row_index, row) in sheet.rows.iter().enumerate() {
        if row_index > 0 {
            out.push_str("\r\n");
        }
        write_csv_row(&mut out, row, policy);
        ensure_max_len(out.len(), max_bytes)?;
    }
    Ok(out.into_bytes())
}

fn write_csv_row(out: &mut String, row: &[String], policy: CsvPolicy) {
    for (column_index, cell) in row.iter().enumerate() {
        if column_index > 0 {
            out.push(',');
        }
        write_csv_field(out, cell, policy);
    }
}

fn write_csv_field(out: &mut String, value: &str, policy: CsvPolicy) {
    let quoted = value
        .chars()
        .any(|ch| matches!(ch, ',' | '"' | '\r' | '\n'));
    if quoted {
        out.push('"');
    }
    if matches!(policy, CsvPolicy::EscapeFormula) && starts_formula(value) {
        out.push('\'');
    }
    for ch in value.chars() {
        if ch == '"' {
            out.push_str("\"\"");
        } else {
            out.push(ch);
        }
    }
    if quoted {
        out.push('"');
    }
}

fn starts_formula(value: &str) -> bool {
    value
        .chars()
        .next()
        .is_some_and(|ch| matches!(ch, '=' | '+' | '-' | '@' | '\t' | '\r'))
}

/// Gera um documento HTML completo com uma tabela semântica por aba.
pub(super) fn html_bytes(
    sheet: &RawSheet,
    recipe: &SpreadsheetRecipe,
) -> Result<Vec<u8>, DigestError> {
    let lang = Lang::parse(&recipe.language).ok_or(DigestError::ConfigInvalid)?;
    let caption = caption_text(sheet, recipe);
    let title = title_text(sheet);
    let table = render_table(sheet, caption)?;
    let main = html! {
        h2 id="sheet-table-heading" class="auy-sheet-caption" { (Text::new(caption)) }
        div
            role="region"
            aria_labelledby="sheet-table-heading"
            tabindex="0"
            class="auy-sheet-region"
            style="overflow-x:auto; container-type:inline-size"
        {
            (table)
        }
    };
    let shell = ShellData::new(Text::new(title), Text::new(title), lang);
    let page = Page::new(&shell, View::new(main));
    let bytes = page.markup().as_str().as_bytes().to_vec();
    ensure_max_len(bytes.len(), recipe.max_bytes)?;
    Ok(bytes)
}

fn caption_text<'a>(sheet: &'a RawSheet, recipe: &'a SpreadsheetRecipe) -> &'a str {
    if let Some(caption) = recipe.caption.as_deref()
        && !caption.is_empty()
    {
        return caption;
    }
    title_text(sheet)
}

fn title_text(sheet: &RawSheet) -> &str {
    if sheet.name.is_empty() {
        "Planilha"
    } else {
        sheet.name.as_str()
    }
}

fn render_table(sheet: &RawSheet, caption: &str) -> Result<Markup, DigestError> {
    let head = header_row(sheet);
    let body = body_rows(sheet);
    let caption =
        Caption::new(Phrasing::text(Text::new(caption))).ok_or(DigestError::ValidationFailed)?;
    Table::new(caption, TableHead::new(head), body)
        .render()
        .map_err(|_| DigestError::ValidationFailed)
}

fn header_row(sheet: &RawSheet) -> Row<'_> {
    let first = sheet.rows.first().filter(|row| !row.is_empty());
    let Some(row) = first else {
        return Row::new(Cell::Header(HeaderCell::column(Phrasing::text(Text::new(
            "Coluna",
        )))));
    };
    let cells: Vec<Cell<'_>> = row
        .iter()
        .map(|cell| Cell::Header(HeaderCell::column(Phrasing::text(Text::new(cell.as_str())))))
        .collect();
    Row::from_cells(cells).unwrap_or_else(|| {
        Row::new(Cell::Header(HeaderCell::column(Phrasing::text(Text::new(
            "Coluna",
        )))))
    })
}

fn body_rows(sheet: &RawSheet) -> TableBody<'_> {
    if sheet.columns == 0 || sheet.rows.len() <= 1 {
        let columns = sheet.columns.max(1);
        let Some(row) = Row::empty_state(columns, Text::new("Sem dados").render()) else {
            return TableBody::new();
        };
        return TableBody::new().row(row);
    }
    let mut body = TableBody::new();
    for row in sheet.rows.iter().skip(1) {
        if let Some(row) = body_row(row) {
            body = body.row(row);
        }
    }
    body
}

fn body_row(row: &[String]) -> Option<Row<'static>> {
    let mut cells: Vec<Cell<'static>> = Vec::with_capacity(row.len());
    for (column_index, cell) in row.iter().enumerate() {
        if column_index == 0 {
            cells.push(Cell::Header(HeaderCell::row(Phrasing::text(Text::new(
                cell.as_str(),
            )))));
        } else {
            cells.push(Cell::Data(DataCell::new(Text::new(cell.as_str()).render())));
        }
    }
    Row::from_cells(cells)
}

fn ensure_max_len(len: usize, max_bytes: u64) -> Result<(), DigestError> {
    if u64::try_from(len).map_or(true, |value| value > max_bytes) {
        Err(DigestError::LimitExceeded)
    } else {
        Ok(())
    }
}
