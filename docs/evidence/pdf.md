# Evidência PDF — `digest-pdf` (etapa 5.5)

- **Data:** 2026-12-22
- **Estado:** `pass` para testes de integração com Ghostscript/veraPDF falsos no sandbox real
  e para Ghostscript real em execução manual; `not_run` para veraPDF real (ausente).
- **Ambiente local:** GPL Ghostscript `10.07.1` (`2026-05-19`), `/usr/bin/gs`,
  SHA-256 `7659d0ea4b64a2884e0e05100aaf695d6c22b0e44552ef944363d7f451036fc7`, licença
  `AGPL-3.0-or-later`; bubblewrap `0.13.1`, `/usr/bin/bwrap`, SHA-256
  `b8167a9231854022ada406c4dcbb92ea2241d28bf08ceab3efcbce78e7beea95`; `verapdf` ausente
  (`command -v verapdf` vazio).
- **Comandos e resultados:**
  - `cargo test --locked --features "digest-pdf,memory" --test digest_pdf`:
    `9 passed; 0 failed; 1 ignored` (0,36 s). Cobre escolha explícita de perfil/plano,
    rejeição de `remove_active_content=false`/`max_pages=0`, remoção de JS/launch/embeds/forms,
    política de cifra `Reject`/`Allow`, validação `Validated`/`Unverified`/`ValidationFailed`,
    PDF/UA sem alt/idioma como `Unverified`, ausência de rasterização/OCR silenciosa,
    timeout com workspace limpo, quarentena e argv fixo/sandbox fail-closed.
  - `cargo test --locked --features "digest-pdf,memory" --test digest_pdf -- --ignored pdf_real_ghostscript_runs_sandboxed_and_stays_unverified`:
    `1 passed; 0 failed` (0,14 s). Ghostscript 10.07.1 real executou sob bubblewrap com argv
    fixo e produziu PDF em quarentena; sem veraPDF configurado o resultado ficou
    `ValidationStatus::Unverified`, `is_certified() == false`.
  - `cargo test --locked --features "digest-pdf,memory" --test digest_pdf_pages`:
    `4 passed; 0 failed` (0,04 s). Cobre `/Type/Page` com/sem whitespace, rejeição de
    `/Pages`/lookalikes, fallback de saída sem contagem fail-closed em `max_pages` e
    entrada não observável registrando limitação (ADR 0017).
  - `cargo clippy --all-targets --all-features --locked -- -D warnings`: verde em `0.2.0`,
    incluindo `digest_pdf` e `digest_pdf_pages` (a limitação de slice anterior foi resolvida).
  - `wc -l`: `src/digest_pdf.rs` 496, `src/digest_pdf_pages.rs` 45,
    `tests/digest_pdf.rs` 476, `tests/digest_pdf/support.rs` 298,
    `tests/digest_pdf_pages.rs` 116 (limite 500).
- **Ferramentas falsas:** scripts `gs`/`verapdf` em tempdir real, com `SHA-256` e versão
  verificados; `gs` registra argv em `%ARG:` no PDF de saída e o teste compara a lista exata
  com os argumentos fixos, sem nome original. Script `gs` que copia a entrada com marcadores
  ativos é recusado com `digest.validation_failed`; `verapdf` que sai 0 sem
  `isCompliant="true"` é recusado com `digest.validation_failed`.
- **Não executado / limitações:**
  - **veraPDF real:** `not_run` — binário ausente; nenhum PDF/A ou PDF/UA real foi validado.
    O teste de integração usa validador falso com o mesmo contrato de argv (`--format xml
    --flavour ... out.pdf`) e exige prova XML, não exit code.
  - **Conformidade normativa:** a conversão Ghostscript não garante PDF/A/PDF/UA sem validador
    e fixtures; a saída `-dPDFA` sem `PDFA_def.ps`/perfil ICC dedicado não foi auditada por
    veraPDF. `Unverified` é o teto quando o validador falta, a entrada é cifrada sob `Allow`
    ou faltam marcadores de acessibilidade PDF/UA.
  - **OCR:** não há binário de OCR pinado; `ocr=true` retorna `digest.unsupported` e nunca
    rasteriza silenciosamente. `ocr=false` não passa flags de rasterização.
  - **Heurísticas:** detecção de `/Encrypt`, marcadores ativos, `/StructTreeRoot`/`/Lang`/`/Alt`
    e contagem de páginas (`/Type/Page`, `/Type /Page`, whitespace via helper compartilhado,
    ignorando `/Pages`/lookalikes) atua sobre bytes literais; streams comprimidos não são
    interpretados. Saída sem contagem observável falha fechada em `max_pages` (ADR 0017). Título/idioma são extraídos só de strings ASCII simples.
  - **PII/metadados:** não há redação adicional de metadados/PII além do comportamento padrão
    do Ghostscript; não provado.
  - **Licenças:** Ghostscript é AGPL-3.0-or-later e veraPDF é GPLv3+/MPL2+; ambos são
    processos externos configurados pelo root, não linkados ao crate nem adicionados ao
    `Cargo.lock`.
