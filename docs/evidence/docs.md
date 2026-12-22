# Evidência — `digest-docs` (slice 5.7)

- **Data:** 2026-12-22
- **Ambiente:** Linux x86_64, Rust 1.100.1, `storage-auy` com `--locked --features
  "digest-docs,memory"`; sandbox real `/usr/bin/bwrap` (hash calculado no teste).
- **Artefatos:** `src/digest_docs.rs`, helpers privados `src/digest_docs_sanitize.rs`,
  `src/digest_docs_sanitize/{attrs,serialize,text}.rs`, `src/digest_docs/{exec,tools}.rs`;
  testes `tests/digest_docs.rs` + casos/helpers `tests/digest_docs/{cases_a,cases_b,support}.rs`;
  teste real ignorado `tests/digest_docs_real.rs`; ADR
  [`0012-docs-sanitizer.md`](../adr/0012-docs-sanitizer.md).

## Comandos executados

| Comando | Resultado |
|---|---|
| `cargo test --locked --features "digest-docs,memory" --test digest_docs` | `pass`: 10 passed, 0 failed, 0 ignored |
| `cargo clippy --locked --features "digest-docs,memory" --lib --test digest_docs --test digest_docs_real -- -D warnings` | `pass`: sem warnings/erros |
| `cargo test --locked --features "digest-docs,memory" --test digest_docs_real -- --ignored --list` | `pass` (listagem): 1 teste real ignorado, não executado |

## Cobertura dos testes

| Teste | Prova |
|---|---|
| `docs_formats_allowlist_and_macro_policy` | enum de entrada/saída, plano com 5 variantes, rejeição de lista vazia/duplicada, macro DOCX/ODT, cifra EPUB, objeto RTF e falha explícita sem `libreoffice` |
| `docs_html_sanitized_no_active_content` | remove `script/style/iframe/object/embed/form/input/button/svg/math/meta/link/base/div/img` e `on*`/`style=`; mantém texto e escape de entidades |
| `docs_html_sanitizer_is_server_side_and_blocks_mxss` | `<scr<script>ipt>`, comentários `--!>`, `svg/math`, esquemas `&#115;`/`%73`/`&#106;`, `title` com aspas e atributos `on*` injetados, `data:`; link `https` mantém `rel` fixo |
| `docs_html_has_title_lang_headings_and_alt_policy` | `DOCTYPE`, `html lang`, `title` escapado, `h1` de fallback/único, `main`, tabela semântica, `img` e `alt` omitidos, `strip_metadata` |
| `docs_links_not_fetched_and_no_network` | listener TCP local sem conexão; links seguros/rel, `javascript:` removido, `sanitize_links=false`; entrada HTML entregue sanitizada ao fake `libreoffice` para PDF |
| `docs_limits_size_pages_timeout` | `max_bytes` de entrada/saída, `max_pages`, timeout com `ToolTimeout`, limpeza do workspace e ferramenta ausente explícita |
| `docs_encrypted_input_explicit_policy` | OLE/DOCX cifrado, EPUB `rights.xml`, UTF-8 inválido, NUL e container válido sem ferramenta |
| `docs_markdown_escapes_untrusted` | HTML cru escapado, links perigosos removidos, headings/listas/código e `sanitize_links=false` |
| `docs_outputs_quarantined` | 5 saídas em quarentena, paths server-generated sem nome de origem, metadados `DocumentSet`, mídia `text/html`, validação `Unverified` sem `verapdf` |
| `docs_pdf_reuses_pdf_validation` | `verapdf` fake aprova `ua2` com versão e limitações; reprova `3b` → `digest.validation_failed` sem publicar; sem validador → `Unverified` não conforme |

## Ferramentas e `not_run`

- **Fakes determinísticos:** scripts `fake-lo`, `fake-lo-slow`, `fake-verapdf` em diretório
  temporário, modo 0755, hash SHA-256 e bind somente-leitura no bubblewrap; versão e argv fixos
  verificados. Nenhum segredo/stderr é exposto.
- **LibreOffice real:** presente no ambiente (`/usr/bin/libreoffice`, `/usr/bin/soffice`), mas
  `not_run` — o teste `docs_real_libreoffice_txt_to_pdf` ficou `#[ignore]` por variar por
  instalação e porque a conversão real não foi exercitada nesta rodada.
- **veraPDF real:** ausente (`verapdf` não encontrado no `PATH`); `not_run`. A validação PDF foi
  provada só com fake; conformidade PDF/A ou PDF/UA real não é afirmada.
- **Ghostscript:** presente (`/usr/bin/gs`), não usado por `digest-docs` (papel é de `digest-pdf`).
- **Pandoc:** não usado neste slice; `not_run` por decisão do ADR.

## Limitações registradas

- PDF validado por `verapdf` recebe limitação explícita (título/idioma/ordem de leitura/alt não
  provados); sem `verapdf` o relatório é `Unverified` e o root não pode anunciar conformidade.
- EPUB depende do importador do LibreOffice configurado; não houve fixture real.
- Metadados de DOCX/ODT/PDF externos: `strip_metadata` zera `DocumentSet` e gera aviso
  `digest.metadata_strip_best_effort`, mas o LibreOffice pode preservar metadados internos.
- Imagens e `alt` de entradas binárias não são extraídos nem inventados; `img` é omitida no HTML.
- `max_pages` em PDF usa o helper compartilhado com `digest-pdf` (`/Type/Page` com/sem
  whitespace, ignorando `/Pages`/lookalikes); saída sem contagem observável falha fechada
  (`LimitExceeded`) e não usa fallback estimado (ADR 0017).
- Checagem de macro/cifra em ZIP é por marcadores brutos (conservadora) sem descompactar.
- Sem fuzz/auditoria externa do sanitizador; ver `Não provado` no ADR 0012.
