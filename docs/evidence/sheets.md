# Evidência `digest-sheets` — etapa 5.6

- **Estado geral:** `pass` para testes locais da feature; `not_run` para teclado/leitor de tela
  em navegador real e para aplicativos Excel/LibreOffice.
- **Comandos (árvore local):**
  - `cargo test --locked --features "digest-sheets,memory" --test digest_sheets`
    → `11 passed; 0 failed` (11 testes, 0 ignorados, execução local em 2026-12-22).
  - `cargo clippy --locked --features "digest-sheets,memory" --lib --test digest_sheets -- -D warnings`
    → `Finished`, sem warnings.
  - `rustfmt --edition 2024 --check src/digest_sheets.rs src/digest_sheets/render.rs src/digest_sheets/zip.rs tests/digest_sheets.rs`
    → `FORMAT_OK`.
- **Fixtures:** `tests/fixtures/sheets/basic.xlsx` (abas `Dados`, `Injecao`, `Resumo`, com UTF-8,
  aspas/newline, XSS, fórmula com cache e prefixos de injeção), `macro.xlsm` (inclui
  `xl/vbaProject.bin`), `basic.ods` (ODS mínimo com `mimetype`/manifest) e `macro.ods` (inclui
  `Basic/Standard/Module1.xml`). Geradas localmente com `python3`/`zipfile`; os testes usam
  `include_bytes!` e não dependem de Python em runtime.
- **Coberto pelos testes:**
  - CSV por aba UTF-8 RFC 4180 com CRLF, quoting, cabeçalho e nomes `csv-<i>`/`sheet-<i>.csv`.
  - HTML `html-auy` com `<table>`, `<caption>`, `<thead>`, `<tbody>`, `scope="col"`/`"row"`,
    `lang`, wrapper `role="region"`, `aria-labelledby`, `tabindex="0"`, heading com `id`,
    classes/estilo estático de overflow/container e escape de `<script>`/`<img>`/`<b>`/`&`.
  - Rejeição explícita por limites de abas, linhas, colunas, células e bytes; sem chunking.
  - Rejeição de macros (`vbaProject.bin`, ODS `Basic/`) e de OLE2/XLS por allowlist.
  - Fórmulas não executadas: apenas valor em cache (`42`, `cache`); texto de fórmula ausente.
  - Política explícita `CsvPolicy::Preserve` vs `EscapeFormula` para `=`, `+`, `-`, `@`, tab, CR;
    HTML sempre escapa e não aplica prefixo de CSV.
  - Derivados publicados em `ObjectState::Quarantined`, path `digest/<fingerprint>/sheets/...`,
    media types `text/csv`/`text/html` e `PresentationMetadata::Table(TableSet)` com `TableVariant`
    (formato, bytes, digest, linhas, colunas, truncado).
  - ODS mínimo aceito e lido (CSV/HTML); HTML sem tags ativas (`script`/`iframe`/`object`/`embed`/
    `style`/`link`) ou atributos `on*`, com bytes determinísticos entre execuções.
- **Limitações/not_run:**
  - Sem navegador/leitor de tela no ambiente: verificação manual de teclado/AT e do CSS sticky/
    `@container` (contrato do root) permanece `not_run`; `ValidationReport` fica `unverified`.
  - Sem Excel/LibreOffice reais: spans/mesclagem, formatos de número/data/locale e estilos não
    são preservados pelo parser de valores; `calamine` só entrega `Data` bruto/em cache.
  - Sem ferramenta externa: o parser roda em processo; o runner/sandbox de ferramentas do worker
    não é exercitado por esta receita.
  - Limites de células/linhas/colunas são conferidos após o `calamine` materializar o `Range`;
    o teto de bytes de entrada do worker limita o ZIP, não cada XML descompactado.
  - `XLS`, `XLSB`, formatos com macro/ActiveX/embutidos, ODS com `Basic/`/`Scripts/` e tabelas
    acima dos limites são rejeitados por política (`UnsupportedInput`/`LimitExceeded`).
