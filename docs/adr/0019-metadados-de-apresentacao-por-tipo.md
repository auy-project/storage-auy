# 0019 — Metadados de apresentação por tipo (origem, política e perfil)

- **Status:** aceita
- **Data:** 2026-12-22
- **Contexto:** `PresentationMetadata` já expunha dimensões, faixas, abas, páginas e qualidade,
  mas o consumidor não conseguia distinguir o formato real da origem, se a receita removeu
  metadados embutidos (EXIF/GPS/tags/container) ou qual perfil PDF foi alvo sem raspar o arquivo
  derivado. Expor os metadados crus ou confiar apenas na extensão declarada ampliaria PII e
  superfície de spoofing.

## Decisão

1. Adicionar enums públicos `#[non_exhaustive]` com rótulo estável (`as_str`):
   - `MetadataHandling`: `Stripped`, `BestEffort`, `Preserved`, `NotControlled`.
   - `ImageSourceFormat`: `Png`, `Jpeg`, `WebP`, `Gif`, `Avif`.
   - `TableSourceFormat`: `Xlsx`, `Ods`.
   - `DocumentSourceFormat`: `Pdf`, `Docx`, `Odt`, `Rtf`, `Txt`, `Markdown`, `Epub`, `Html`.
2. Estender os conjuntos de apresentação (dado puro, sem HTML):
   - `ImageSet`: `source_format` (detectado pelos bytes/`ffprobe`) e `metadata_handling` da
     receita (`Stripped`/`Preserved`).
   - `AudioSet` e `VideoSet`: `metadata_handling` (`Stripped`/`Preserved`).
   - `TableSet`: `source_format` (ZI{P, dados}) detectado pelo container, não pela extensão.
   - `DocumentSet`: `source_format`, `pdf_profile` (token estável, ex.: `pdfa-2b`) e
     `metadata_handling`: `Stripped`/`Preserved` em receitas puras; `BestEffort` quando a receita
     pede remoção mas há saída convertida por ferramenta externa; `NotControlled` em PDF, onde a
     leitura continua restrita a `/Title` e `/Lang` e a validação/limitações seguem em
     `ValidationReport`.
3. Os campos são allowlist fechada de apresentação. Metadados brutos (EXIF/XMP/GPS, DocInfo/XMP,
   tags de container, nomes internos de ZIP, propriedades de planilha) nunca entram no
   `DigestOutcome`; o root decide o que projetar.
4. Mudança de API pública (novos campos em structs) em pré-1.0 sobe a versão menor para `0.3.0`.

## Consequências

- Consumidores podem rotular origem, política de privacidade e perfil PDF sem abrir o arquivo;
  o exemplo `_fire2` usa a allowlist para montar a página e o JSON.
- Novos formatos ou políticas exigem variante/`as_str` e teste, sem quebrar `match` externo
  (`#[non_exhaustive]`).
- PDF permanece honesto: `NotControlled` não promete remoção de metadados; `Unverified` continua
  distinto de conformidade.
- A versão `0.3.0` da árvore documenta a mudança e segue o gate `./tools/verify.sh`; a publicação
  fica com o owner/CI.

## Evidência

- `tests/digest_image.rs` (`image_preset_produces_five_widths_per_format`,
  `image_strips_exif_orientation_normalized`).
- `tests/digest_audio.rs` (`audio_opus_recipe_outputs_selected_containers`,
  `audio_metadata_policy_explicit`).
- `tests/digest_video.rs` (`video_outputs_selected_profiles_and_no_upscale`).
- `tests/digest_sheets.rs` (`sheets_csv_per_sheet_utf8_rfc4180`,
  `sheets_ods_allowlist_and_csv`).
- `tests/digest_pdf.rs` (`pdf_output_quarantined`,
  `pdf_missing_alt_or_language_is_unverified_not_conformant`).
- `tests/digest_docs/cases_a.rs` e `cases_b.rs` (documento puro `Stripped`/`Preserved` e
  conversão externa `BestEffort`).
