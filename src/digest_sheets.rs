//! Receita de planilha: CSV por aba e tabela HTML semântica gerada via `html-auy`.
//!
//! `calamine` é usado somente como parser em processo, sem shell/rede e sem executar fórmulas
//! (devolve o valor em cache). O formato é decidido pelo conteúdo ZIP, nunca pela extensão:
//! XLSX/ODS sem macros/ActiveX/embutidos; formatos com macro são rejeitados. Todo texto de
//! célula é dado não confiável: CSV neutraliza injeção só sob política explícita e HTML sempre
//! escapa pelo `html-auy`. Nenhum nome/path original entra no workspace ou nos derivados.

#![allow(
    clippy::redundant_pub_crate,
    reason = "adaptador é privado no crate; a superfície pública fica em digest.rs"
)]

use crate::contract::{MediaType, Sha256};
use crate::digest_config::DigestLimits;
use crate::digest_error::DigestError;
use crate::digest_hash::Fingerprint;
use crate::digest_presentation::{
    BuiltOutput, DigestPlan, PlanVariant, PresentationMetadata, RecipeExecution, TableFormat,
    TableSet, TableSheet, TableSourceFormat, TableVariant, ValidationReport,
};
use crate::digest_recipe::RecipeDescriptor;
use crate::digest_worker::DigestWorker;
use crate::digest_workspace::Workspace;
use calamine::{Data, Ods, Reader, Xlsx};
use html_auy::Lang;
use std::io::Cursor;

mod render;
mod zip;

/// Política explícita de neutralização de CSV injection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CsvPolicy {
    /// Preserva o valor da célula (HTML continua escapando; o consumidor aceita a decisão).
    Preserve,
    /// Prefixa apóstrofo em células iniciadas por `=`, `+`, `-`, `@`, tab ou CR.
    EscapeFormula,
}

/// Receita fechada de planilha; todos os campos são explícitos, sem `Default`/ambiente.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpreadsheetRecipe {
    /// Abas selecionadas: `None` = todas em ordem do livro; `Some(lista)` = nomes explícitos.
    pub sheets: Option<Vec<Box<str>>>,
    /// Saídas desejadas, sem duplicatas: CSV por aba e/ou HTML semântico por aba.
    pub outputs: Vec<TableFormat>,
    /// Política de CSV injection aplicada ao CSV (nunca ao HTML, que sempre escapa).
    pub csv_policy: CsvPolicy,
    /// Legenda opcional da tabela HTML; sem ela usa o nome da aba.
    pub caption: Option<Box<str>>,
    /// Idioma BCP-47 simplificado usado em `<html lang="…">`.
    pub language: Box<str>,
    /// Máximo de abas selecionadas.
    pub max_sheets: u32,
    /// Máximo de linhas por aba, incluindo a linha de cabeçalho.
    pub max_rows: u32,
    /// Máximo de colunas por aba.
    pub max_columns: u32,
    /// Máximo de células por aba (`linhas × colunas`, incluindo cabeçalho).
    pub max_cells: u64,
    /// Máximo de bytes de cada derivado gerado (CSV ou HTML).
    pub max_bytes: u64,
}

struct RawSheet {
    name: String,
    rows: Vec<Vec<String>>,
    columns: u32,
}

pub(crate) fn descriptor(recipe: &SpreadsheetRecipe) -> RecipeDescriptor {
    commons_auy::auy_trace!(internal, "storage", "storage.digest.sheets.descriptor", {
        descriptor_inner(recipe)
    })
}

fn descriptor_inner(recipe: &SpreadsheetRecipe) -> RecipeDescriptor {
    let mut fp = Fingerprint::new("storage.digest.recipe.sheets.v1");
    match &recipe.sheets {
        None => fp.write_str("all"),
        Some(sheets) => {
            fp.write_str("selected");
            fp.write_u64(u64::try_from(sheets.len()).unwrap_or(u64::MAX));
            for name in sheets {
                fp.write_str(name);
            }
        }
    }
    fp.write_u64(u64::try_from(recipe.outputs.len()).unwrap_or(u64::MAX));
    for format in &recipe.outputs {
        fp.write_str(format_tag(*format));
    }
    fp.write_str(policy_tag(recipe.csv_policy));
    match &recipe.caption {
        None => fp.write_str("no-caption"),
        Some(caption) => {
            fp.write_str("caption");
            fp.write_str(caption);
        }
    }
    fp.write_str(&recipe.language);
    fp.write_u32(recipe.max_sheets);
    fp.write_u32(recipe.max_rows);
    fp.write_u32(recipe.max_columns);
    fp.write_u64(recipe.max_cells);
    fp.write_u64(recipe.max_bytes);
    RecipeDescriptor {
        id: "sheets",
        version: 1,
        spec: fp.finish(),
    }
}

pub(crate) fn plan_variants(
    recipe: &SpreadsheetRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.sheets.plan", {
        plan_variants_inner(recipe, limits)
    })
}

fn plan_variants_inner(
    recipe: &SpreadsheetRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    validate_recipe(recipe)?;
    if let Some(sheets) = &recipe.sheets {
        let total = sheets
            .len()
            .checked_mul(recipe.outputs.len())
            .ok_or(DigestError::LimitExceeded)?;
        let total = u32::try_from(total).map_err(|_| DigestError::LimitExceeded)?;
        if total > limits.max_outputs() {
            return Err(DigestError::LimitExceeded);
        }
    }
    let mut planned = Vec::with_capacity(recipe.outputs.len());
    for format in &recipe.outputs {
        let (variant, extension, media) = match format {
            TableFormat::Csv => ("csv", "csv", "text/csv"),
            TableFormat::Html => ("html", "html", "text/html"),
        };
        planned.push(PlanVariant {
            variant: variant.into(),
            extension: extension.into(),
            media_type: media_type(media)?,
        });
    }
    let count = u32::try_from(planned.len()).map_err(|_| DigestError::LimitExceeded)?;
    if count > limits.max_outputs() {
        return Err(DigestError::LimitExceeded);
    }
    Ok(planned)
}

pub(crate) fn execute(
    worker: &DigestWorker,
    recipe: &SpreadsheetRecipe,
    _plan: &DigestPlan,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.sheets.execute", {
        execute_inner(worker, recipe, workspace)
    })
}

fn execute_inner(
    worker: &DigestWorker,
    recipe: &SpreadsheetRecipe,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    validate_recipe(recipe)?;
    let max_input = worker.config().limits().max_input_bytes();
    let bytes = workspace.read_input_limited(max_input)?;
    let kind = zip::classify(&bytes)?;
    let source_format = match kind {
        zip::Kind::Xlsx => TableSourceFormat::Xlsx,
        zip::Kind::Ods => TableSourceFormat::Ods,
    };
    let sheets = match kind {
        zip::Kind::Xlsx => {
            let reader =
                Xlsx::new(Cursor::new(bytes.as_slice())).map_err(|_| DigestError::InputInvalid)?;
            collect_selected(reader, recipe)?
        }
        zip::Kind::Ods => {
            let reader =
                Ods::new(Cursor::new(bytes.as_slice())).map_err(|_| DigestError::InputInvalid)?;
            collect_selected(reader, recipe)?
        }
    };
    let mut outputs = Vec::new();
    let mut sheet_meta = Vec::with_capacity(sheets.len());
    for (index, sheet) in sheets.iter().enumerate() {
        let rows = u32::try_from(sheet.rows.len().saturating_sub(1))
            .map_err(|_| DigestError::LimitExceeded)?;
        let mut variants = Vec::new();
        let context = SheetContext {
            workspace,
            recipe,
            sheet,
            index,
            rows,
            columns: sheet.columns,
        };
        for format in &recipe.outputs {
            context.emit(*format, &mut outputs, &mut variants)?;
        }
        sheet_meta.push(TableSheet {
            name: sheet.name.clone().into(),
            rows,
            columns: sheet.columns,
            truncated: false,
            variants,
        });
    }
    let presentation = PresentationMetadata::Table(TableSet {
        source_format,
        language: recipe.language.clone(),
        sheets: sheet_meta,
    });
    let validation = ValidationReport::unverified(
        "semântica gerada por html-auy; teclado e leitor de tela não verificados automaticamente",
    );
    Ok(RecipeExecution {
        outputs,
        presentation,
        validation,
        warnings: Vec::new(),
    })
}

struct SheetContext<'a> {
    workspace: &'a Workspace,
    recipe: &'a SpreadsheetRecipe,
    sheet: &'a RawSheet,
    index: usize,
    rows: u32,
    columns: u32,
}

impl SheetContext<'_> {
    fn emit(
        &self,
        format: TableFormat,
        outputs: &mut Vec<BuiltOutput>,
        variants: &mut Vec<TableVariant>,
    ) -> Result<(), DigestError> {
        let (variant, extension, file_name, media, data) = match format {
            TableFormat::Csv => (
                format!("csv-{}", self.index),
                "csv",
                format!("sheet-{}.csv", self.index),
                "text/csv",
                render::csv_bytes(self.sheet, self.recipe.csv_policy, self.recipe.max_bytes)?,
            ),
            TableFormat::Html => (
                format!("html-{}", self.index),
                "html",
                format!("sheet-{}.html", self.index),
                "text/html",
                render::html_bytes(self.sheet, self.recipe)?,
            ),
        };
        self.workspace.write_output(&file_name, &data)?;
        let bytes = u64::try_from(data.len()).map_err(|_| DigestError::LimitExceeded)?;
        let digest = sha256_bytes(&data);
        outputs.push(BuiltOutput {
            variant: variant.clone().into(),
            extension: extension.into(),
            file_name: file_name.into(),
            media_type: media_type(media)?,
        });
        variants.push(TableVariant {
            variant: variant.into(),
            format,
            bytes,
            digest,
            rows: self.rows,
            columns: self.columns,
            truncated: false,
        });
        Ok(())
    }
}

fn collect_selected<'a, R>(
    mut workbook: R,
    recipe: &SpreadsheetRecipe,
) -> Result<Vec<RawSheet>, DigestError>
where
    R: Reader<Cursor<&'a [u8]>>,
{
    if workbook
        .vba_project()
        .map_err(|_| DigestError::InputInvalid)?
        .is_some()
    {
        return Err(DigestError::UnsupportedInput);
    }
    let names = workbook.sheet_names();
    if names.is_empty() {
        return Err(DigestError::InputInvalid);
    }
    let selected = select_names(names, recipe)?;
    let mut sheets = Vec::with_capacity(selected.len());
    for name in selected {
        let range = workbook
            .worksheet_range(&name)
            .map_err(|_| DigestError::InputInvalid)?;
        let (height, width) = range.get_size();
        let max_rows = usize::try_from(recipe.max_rows).unwrap_or(usize::MAX);
        let max_columns = usize::try_from(recipe.max_columns).unwrap_or(usize::MAX);
        if height > max_rows || width > max_columns {
            return Err(DigestError::LimitExceeded);
        }
        let height_u64 = u64::try_from(height).map_err(|_| DigestError::LimitExceeded)?;
        let width_u64 = u64::try_from(width).map_err(|_| DigestError::LimitExceeded)?;
        let cells = height_u64
            .checked_mul(width_u64)
            .ok_or(DigestError::LimitExceeded)?;
        if cells > recipe.max_cells {
            return Err(DigestError::LimitExceeded);
        }
        let columns = u32::try_from(width).map_err(|_| DigestError::LimitExceeded)?;
        let rows = range
            .rows()
            .map(|row| row.iter().map(cell_text).collect())
            .collect();
        sheets.push(RawSheet {
            name,
            rows,
            columns,
        });
    }
    Ok(sheets)
}

fn select_names(
    names: Vec<String>,
    recipe: &SpreadsheetRecipe,
) -> Result<Vec<String>, DigestError> {
    let selected = match &recipe.sheets {
        None => names,
        Some(requested) => requested
            .iter()
            .map(|name| {
                if names.iter().any(|existing| existing == name.as_ref()) {
                    Ok(name.to_string())
                } else {
                    Err(DigestError::InputInvalid)
                }
            })
            .collect::<Result<Vec<_>, _>>()?,
    };
    let max_sheets = usize::try_from(recipe.max_sheets).unwrap_or(usize::MAX);
    if selected.is_empty() || selected.len() > max_sheets {
        return Err(DigestError::LimitExceeded);
    }
    Ok(selected)
}

fn cell_text(cell: &Data) -> String {
    cell.to_string()
}

fn validate_recipe(recipe: &SpreadsheetRecipe) -> Result<(), DigestError> {
    if recipe.outputs.is_empty()
        || recipe.max_sheets == 0
        || recipe.max_rows == 0
        || recipe.max_columns == 0
        || recipe.max_cells == 0
        || recipe.max_bytes == 0
    {
        return Err(DigestError::ConfigInvalid);
    }
    for (index, format) in recipe.outputs.iter().enumerate() {
        if recipe
            .outputs
            .iter()
            .take(index)
            .any(|other| other == format)
        {
            return Err(DigestError::ConfigInvalid);
        }
    }
    if recipe.caption.as_deref().is_some_and(str::is_empty) {
        return Err(DigestError::ConfigInvalid);
    }
    if Lang::parse(&recipe.language).is_none() {
        return Err(DigestError::ConfigInvalid);
    }
    validate_selection(recipe)?;
    Ok(())
}

fn validate_selection(recipe: &SpreadsheetRecipe) -> Result<(), DigestError> {
    let Some(sheets) = &recipe.sheets else {
        return Ok(());
    };
    if sheets.is_empty() {
        return Err(DigestError::ConfigInvalid);
    }
    for (index, name) in sheets.iter().enumerate() {
        if name.is_empty() || sheets.iter().take(index).any(|other| other == name) {
            return Err(DigestError::ConfigInvalid);
        }
    }
    let max_sheets = usize::try_from(recipe.max_sheets).unwrap_or(usize::MAX);
    if sheets.len() > max_sheets {
        return Err(DigestError::LimitExceeded);
    }
    Ok(())
}

fn format_tag(format: TableFormat) -> &'static str {
    match format {
        TableFormat::Csv => "csv",
        TableFormat::Html => "html",
    }
}

fn policy_tag(policy: CsvPolicy) -> &'static str {
    match policy {
        CsvPolicy::Preserve => "preserve",
        CsvPolicy::EscapeFormula => "escape-formula",
    }
}

fn media_type(raw: &str) -> Result<MediaType, DigestError> {
    MediaType::try_new(raw).map_err(|_| DigestError::ConfigInvalid)
}

fn sha256_bytes(data: &[u8]) -> Sha256 {
    use sha2::{Digest, Sha256 as Sha256Hasher};
    let bytes: [u8; 32] = Sha256Hasher::digest(data).into();
    Sha256::from_bytes(bytes)
}
