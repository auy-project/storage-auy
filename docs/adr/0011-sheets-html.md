# 0011 — Planilhas com `calamine` em processo e HTML semântico via `html-auy`

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho
A subetapa 5.6 (`digest-sheets`) precisa converter planilhas não confiáveis em CSV por aba e
tabela HTML acessível, sem executar fórmulas/macros, sem nome original em path/argumento e sem
adicionar ferramenta externa ao núcleo. A feature já declara `calamine = "=0.40.0"` e
`html-auy = "0.3.0"` em `[dependencies]`/`[features]`; falta decidir formato aceito, limites,
política de CSV e fronteira de CSS/acessibilidade.

## Pedido
"Use `calamine` 0.40 para ler XLSX/ODS; rejeitar formatos com macro; não executar fórmulas;
limites explícitos de abas/linhas/colunas/células/bytes; `CsvPolicy::{Preserve, EscapeFormula}`;
HTML semântico via `html-auy` com `role="region"`, `aria-labelledby` e `tabindex="0"`; módulo
≤ 500 linhas; testes `sheets_*` e ADR/evidência."

## População afetada
Root/consumidores que enfileiram `DigestRecipe::Spreadsheet` e leem `TableSet`/derivados em
quarentena; operadores que configuram `DigestConfig` e limites; mantenedores do crate.
Quem precisa de `rowspan`/`colspan`, formatação numérica, macros ou `XLS/XLSB` fica fora desta
política e depende de uma decisão futura (ou de conversor externo).

## Oráculo
`derived`: `docs/design/12-digestao-e-otimizacao.md` §5.6, `docs/design/05-digestao-e-otimizacao-de-assets.md`
§3.4, corpus `tests/digest_sheets.rs`, contrato `TableSet`/`TableVariant` em
`digest_presentation.rs` e regras de escape/semântica do `html-auy`. Teclado/leitor de tela
reais não são provados por este oráculo.

## Contraexemplo
- `macro.xlsm` com `xl/vbaProject.bin` e `macro.ods` com `Basic/` devem falhar
  `digest.unsupported`; remover a allowlist ou o scan de entradas faz o teste falhar.
- Célula `<script>alert(1)</script>` deve aparecer como `&lt;script&gt;…` no HTML e nunca como
  `<script`; célula de fórmula com cache `42` deve sair `42`, nunca `CONCAT(` ou resultado
  recalculado.
- `max_rows`, `max_columns`, `max_cells`, `max_sheets`, `max_bytes` acima do limite devem falhar
  `digest.limit_exceeded`; tabela grande é rejeitada explicitamente (sem publicação parcial).
- `CsvPolicy::Preserve` preserva `=1+1`/`+cmd`/`-2`/`@SUM(A1)`/tab/CR; `EscapeFormula` prefixa
  apóstrofo; HTML sempre escapa independentemente da política.

## Alternativa real
1. **Conversor externo em sandbox** (LibreOffice headless/`ssconvert`) preservaria spans estilos
   e formatos, mas exige binário/versão/hash, sandbox e manutenção de supply chain; fica como
   decisão futura se a fidelidade de layout for requisito.
2. **Depender do crate `zip` para inspecionar macros**: evita o leitor de diretório central
   mínimo, porém adiciona dependência à feature `digest-sheets` (hoje `zip` só entra em
   `digest-zip`/`digest-password-export`).
3. **Chunking de tabelas grandes** em várias variantes: dá suporte a folhas enormes, mas
   multiplica variantes/metadados e precisa de contrato de paginação; rejeitar por limites é
   explícito e previsível nesta subetapa.
4. **CSS inline livre (`<style>`/`style=` em todas as células)**: o `html-auy` não oferece
   `<style>` no vocabulário fechado e o `Table` não expõe atributos por célula; CSS sticky/
   container fica como contrato estático do root/template sobre classes, sem `style` livre de
   dado não confiável.

## Escolha
- **Parser:** `calamine 0.40` (`default-features = false`) em processo, apenas em
  `src/digest_sheets.rs` atrás de `digest-sheets`; sem shell, rede ou ferramenta externa.
- **Allowlist de entrada:** assinatura ZIP + diretório central mínimo próprio
  (`src/digest_sheets/zip.rs`, sem `zip`). XLSX exige `[Content_Types].xml` e `xl/workbook.xml`;
  ODS exige `mimetype` armazenado com `application/vnd.oasis.opendocument.spreadsheet` e
  `content.xml`. Rejeita `vbaProject.bin`, `xl/macrosheets/`, `xl/activex/`,
  `xl/embeddings/`, `Basic/`, `Scripts/` e ZIP64; `XLS/XLSB`/OLE2 e ZIP desconhecido devolvem
  `UnsupportedInput`. `Xlsx::vba_project()` é conferido novamente como defesa em profundidade.
- **Fórmulas e links:** lê apenas `worksheet_range` (valores em cache); nunca chama
  `worksheet_formula`, hyperlinks ou recursos externos. Células viram texto via `Display` do
  `calamine`; `Data::Error` vira o código de erro, `Data::Empty` vira vazio.
- **Receita:** `SpreadsheetRecipe` público e fechado, sem `Default`/ambiente:
  `sheets: Option<Vec<Box<str>>>` (`None` = todas em ordem do livro; `Some` = nomes explícitos,
  sem vazios/duplicatas), `outputs: Vec<TableFormat>` (`Csv`/`Html`, sem duplicatas),
  `csv_policy: CsvPolicy`, `caption: Option<Box<str>>`, `language: Box<str>`, e limites
  explícitos `max_sheets`, `max_rows` (inclui cabeçalho), `max_columns`, `max_cells`
  (linhas × colunas, inclui cabeçalho), `max_bytes` por derivado. Nomes de aba ausentes →
  `InputInvalid`; limites → `LimitExceeded`; receita inválida → `ConfigInvalid`.
- **Derivados:** por aba selecionada, `csv-<i>`/`sheet-<i>.csv` (`text/csv`, RFC 4180 UTF-8,
  CRLF, cabeçalho = primeira linha, quoting mínimo com aspas dobradas) e/ou
  `html-<i>`/`sheet-<i>.html` (`text/html`). Paths/fingerprint são server-generated;
  `PresentationMetadata::Table(TableSet)` registra nome da aba, linhas de dados, colunas,
  `truncated = false` e cada `TableVariant` com formato/bytes/digest. Executar de novo com a
  mesma origem/receita é determinístico.
- **CSV injection:** `CsvPolicy::Preserve` não muta o valor; `CsvPolicy::EscapeFormula` prefixa
  `'` quando o texto começa por `=`, `+`, `-`, `@`, tab ou CR. A escolha é da receita; o HTML
  nunca depende dela e sempre escapa.
- **HTML:** `html-auy` `Page`/`ShellData` para `<!DOCTYPE html>`, `<html lang="…">` (BCP-47
  canônico), `<title>`/`<h1>` com o nome da aba; `Table`/`TableHead`/`TableBody`/`Caption`/
  `HeaderCell`/`DataCell` para `<caption>`, `<thead>`, `<tbody>`, `th scope="col"` e primeira
  coluna como `th scope="row"`; célula vazia/aba só com cabeçalho usa `Row::empty_state`.
  Wrapper `div role="region" aria-labelledby="sheet-table-heading" tabindex="0"` com
  `h2 id="sheet-table-heading"` e `class="auy-sheet-region"`;
  `style="overflow-x:auto; container-type:inline-size"` é o único estilo inline (constante,
  sem dado do usuário). Sem `<script>`, `<link>`, `<iframe>`, `<object>`, `<embed>`, assets ou
  handlers `on*`. Cabeçalho sticky e empilhamento responsivo ficam definidos no CSS estático do
  root/template: `.auy-sheet-region th { position: sticky; top: 0; }` e `@container` sobre
  `.auy-sheet-region`.
- **Validação:** `ValidationReport::unverified` porque a semântica é garantida pelo `html-auy`,
  mas teclado/leitor de tela não são executados no worker; a validação manual é registrada em
  evidência como `not_run`.

## Consequência
- Fica mais fácil: conversão determinística sem rede/sandbox de ferramenta, sem nova porta ou
  dependência; feature isolada; CSP simples (`script-src 'none'`, sem style block); metadados
  puros para o root montar página/tabela.
- Fica mais difícil: spans fundidos, formatos de número/data/locale, estilos e imagens não são
  preservados (limitação do parser de valores); tabelas grandes são rejeitadas, não paginadas;
  `XLS/XLSB` e ODS com qualquer parte `Basic/`/`Scripts/` são recusados; limites de
  linhas/colunas/células são verificados depois que o `calamine` materializa o `Range`, então o
  teto operacional de entrada (`max_input_bytes` do worker) continua sendo a primeira barreira
  contra ZIP/XML expandido. Gate: `cargo test --locked --features digest-sheets,memory --test digest_sheets`
  e `cargo clippy --locked --features digest-sheets,memory --lib --test digest_sheets -- -D warnings`.

## Não provado
- Teclado real, NVDA/VoiceOver/TalkBack e renderização de `position: sticky`/`@container` em
  navegador (`not_run`; sem browser/AT no ambiente).
- Fidelidade a arquivos produzidos por Excel/LibreOffice reais com spans, datas formatadas,
  fórmulas compartilhadas ou macros; fixtures são ZIPs XML sintéticos.
- Comportamento de um ZIP/XML malicioso que declare tamanho pequeno e expanda grande no
  parser antes do check de células; mitigação atual é o limite de bytes de entrada do worker.
- ODS avançado (subdocumentos, estilos, células mescladas) e planilhas com mais de um cabeçalho.

## Gatilho de reavaliação
Necessidade real de preservar `rowspan`/`colspan`, unidades, datas/formatos ou tabelas grandes
paginadas; adoção de `XLS`/`XLSB`; conversor externo aprovado por ADR; mudança de versão/API do
`calamine`/`html-auy`; ou requisito de CSP que não aceite `style` inline no wrapper (mover
overflow/container para stylesheet do root com hash).
