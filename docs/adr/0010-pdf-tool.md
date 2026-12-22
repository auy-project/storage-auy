# 0010 — Ghostscript e veraPDF externos com perfis PDF explícitos e validação independente

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C2 / L3 / E2

## Gatilho
A feature `digest-pdf` precisa produzir derivados PDF/A-2b, PDF/A-3b, PDF/UA-1 e PDF/UA-2
sem embutir bibliotecas C/Java, sem `unsafe` e sem alegar conformidade por exit code. O
Ghostscript 10.07.1 está instalado no ambiente local; o validador veraPDF não está.

## Pedido
Perfis PDF explícitos, sanitização de conteúdo ativo, política explícita para entrada cifrada,
OCR só quando pedido, validação independente obrigatória por perfil e saída em quarentena.

## População afetada
Consumidores que usam `PdfRecipe`/`PdfProfile`, o composition root que configura `gs` e
`verapdf` em `DigestConfig`, operadores que auditam o relatório de validação e mantenedores
das ferramentas externas. Quem não tem `verapdf` recebe `Unverified`, nunca conformidade
implícita.

## Oráculo
`derived`: design/12 §5.5, testes de integração `tests/digest_pdf.rs`, `docs/evidence/pdf.md`
e inspeção de argv/hashes no `digest_runner`. O teste não prova conformidade PDF/A ou PDF/UA
sem o validador real e fixtures normativas.

## Contraexemplo
`pdf_removes_active_content_and_embeds` falha se um `gs` que copia a entrada deixar
`/JavaScript`, `/JS`, `/Launch`, `/EmbeddedFile` ou `/AcroForm` na saída;
`pdf_validation_result_recorded_and_unverified_blocks_claim` falha se `isCompliant="true"`
sintético ou exit code 0 for aceito sem output probatório; `pdf_missing_alt_or_language_is_unverified_not_conformant`
falha se PDF/UA sem `/StructTreeRoot`, `/Lang` ou `/Alt` virar `Validated`;
`pdf_encrypted_input_policy_explicit` falha se `/Encrypt` passar sob `Reject` ou se `Allow`
tentar senha; `pdf_tool_timeout_cleans_temp` falha se sobrar workspace `digest-*`.

## Alternativa real
Uma biblioteca Rust de PDF evitaria processos externos, mas não entrega conversão PDF/A ou
PDF/UA confiável nem validação normativa sem reimplementar perfis inteiros; chamar o core
Java do veraPDF exigiria JVM/processo de qualquer forma; usar `-dPDFA` sem validador daria
falsa conformidade; OCRmyPDF/Tesseract não estão instalados e adicionariam mais um binário e
política de idioma/qualidade sem ADR própria.

## Escolha
- **Ferramentas externas fixadas pelo root:** `gs` (Ghostscript 10.07.1, `AGPL-3.0-or-later`,
  processo separado, não linkado ao crate) e `verapdf` opcional (GPLv3+/MPL2+, versão de
  referência 1.30.4). Cada uma vem de `ToolConfig` com caminho absoluto, versão esperada no
  stdout de `--version`, `SHA-256` do binário e timeout; `DigestWorker` valida wrapper,
  ferramenta, versão e hash antes de executar em bubblewrap fail-closed.
- **Perfis e argv fixo de `gs`:** `common = -dSAFER -dBATCH -dNOPAUSE -sDEVICE=pdfwrite
  -dDetectDuplicateImages=true -dPreserveMarkedContent=true -dPreserveEmbeddedFiles=false
  -dPreserveAnnots=false -dShowAcroForm=false -dShowAnnots=false`; depois:
  `PdfA2b = -dPDFA=2 -dPDFACompatibilityPolicy=1 -dCompatibilityLevel=1.7`,
  `PdfA3b = -dPDFA=3 -dPDFACompatibilityPolicy=1 -dCompatibilityLevel=1.7`,
  `PdfUa1 = -dCompatibilityLevel=1.7`, `PdfUa2 = -dCompatibilityLevel=2.0`; sempre
  `-sOutputFile=out.pdf input.bin` no workspace, sem shell nem nome original.
- **Perfis e argv fixo de `verapdf`:** `--format xml --flavour {2b,3b,ua1,ua2} out.pdf`.
  Prova de conformidade exige stdout não truncado com `validationReport` e
  `isCompliant="true"` sem `isCompliant="false"`; exit 0 isolado não basta. O relatório
  registra `validator = verapdf` e a versão esperada verificada de `ToolConfig`.
- **Sem validador:** papel ausente => `ValidationReport::unverified` com limitação textual,
  `is_certified() == false`. Validador configurado que falha ou não apresenta prova =>
  `DigestError::ValidationFailed` (`digest.validation_failed`), sem publicar derivado.
  Erros de pin/sandbox (`ToolVersionMismatch`, `SandboxUnavailable`, timeout) propagam.
- **Perfis explícitos:** `PdfProfile::{PdfA2b, PdfA3b, PdfUa1, PdfUa2}` sem `Default`;
  `PdfRecipe::new` exige perfil, `ocr`, política de cifra, `remove_active_content` e
  `max_pages > 0`, e rejeita `remove_active_content == false`. Variante de plano é
  `profile.as_str()` com extensão `pdf` e `application/pdf`; path final é
  `digest/<plan_fingerprint>/pdf/<profile>.pdf`.
- **Cifra e conteúdo ativo:** entrada precisa de cabeçalho `%PDF-`; marcador `/Encrypt` sob
  `EncryptedInputPolicy::Reject` => `InputInvalid`; sob `Allow` não há senha nem decriptação
  silenciosa: `gs` roda sem senha e, se concluir, o relatório fica `Unverified` com limitação.
  A sanitização sempre remove JS/launch/embutidos/formulários via flags acima e a saída é
  escaneada contra marcadores ativos; qualquer resíduo => `ValidationFailed`.
- **OCR:** `ocr = true` é pedido explícito, mas nesta fatia não há binário de OCR pinado;
  retorna `UnsupportedInput` em vez de rasterizar silenciosamente. `ocr = false` não passa
  flags de rasterização/OCR ao `gs`.
- **Acessibilidade:** `DocumentSet` leva `title`/`language` extraídos conservadoramente de
  strings literais PDF e `page_count` aproximado por `/Type /Page`, com
  `formats = [DocumentFormat::Pdf]`. Para PDF/UA, a ausência de `/StructTreeRoot`, `/Lang` ou
  `/Alt` na entrada/saída força `Unverified` mesmo com validador; OCR não inventa alt/ordem.
  Mesmo validado, o relatório registra que validação automática não prova alt, ordem de
  leitura ou revisão humana.
- **Isolamento e saída:** `DigestWorker` publica em quarentena com CAS e path server-generated;
  o workspace 0700 é removido em sucesso, falha e timeout; stdout de ferramenta é limitado.

## Consequência
`digest-pdf` compila só com `digest-pdf,memory`, sem dependência nova; qualquer alegação de
PDF/A ou PDF/UA passa a exigir `verapdf` configurado e prova XML, e o root deve tratar
`Unverified` como não certificado. Fica proibido aceitar `remove_active_content=false`, passar
senha/argv livre, usar shell ou rasterizar/OCR fora de solicitação explícita. Gates:
`cargo test --locked --features "digest-pdf,memory" --test digest_pdf`,
`cargo clippy --locked --features "digest-pdf,memory" --all-targets -- -D warnings` e
`size.file_length`.

## Não provado
O veraPDF real não foi executado neste ambiente (`not_run`; ausente), então conformidade
PDF/A/PDF/UA real de fixtures normativas não foi medida; a saída do Ghostscript com
`-dPDFA` sem `PDFA_def.ps`/ICC dedicado depende de validação real. OCR não está implementado.
A varredura de marcadores ativos/acessibilidade/páginas é heurística sobre bytes literais e
não inspeciona streams comprimidos; a extração de título/idioma é ASCII literal. Redução de
PII/metadados além do comportamento padrão do Ghostscript não está implementada nem provada.

## Gatilho de reavaliação
Instalação de veraPDF pinado e fixtures normativas PDF/A e PDF/UA verdes; necessidade real de
OCR (ADR própria com binário/idioma/qualidade); mudança de versão/licença do Ghostscript ou
veraPDF; ou falha de conformidade em auditoria real que exija `PDFA_def.ps`, política de
metadados ou parser de estrutura PDF.
