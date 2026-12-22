# 0012 — Sanitizador HTML server-side dedicado e ferramentas isoladas para `digest-docs`

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho

O slice 5.7 (`digest-docs`) precisa converter documentos de usuário (DOCX/ODT/RTF/TXT/Markdown/
EPUB/HTML) em Markdown, HTML, PDF, DOCX e ODT sem transformar conteúdo não confiável em conteúdo
ativo. O design (§5.7 de `docs/design/12-digestao-e-otimizacao.md`) exige sanitização server-side
por allowlist, separada do builder `html-auy`, proteção contra mXSS, links externos não buscados,
macros nunca executadas, limites explícitos e validação PDF reaproveitando `PdfProfile`.

## Pedido

Entradas allowlist (DOCX/ODT/RTF/TXT/Markdown/EPUB/HTML) e saídas declaradas (`Markdown`, `Html`,
`Pdf(PdfProfile)`, `Docx`, `Odt`); HTML de saída sanitizado no servidor por parser/serializador
allowlist dedicado, separado do builder `html-auy`; documentos cifrados com política explícita;
macros rejeitadas; PDF usa `PdfProfile`/validação independente; sem rede, shell ou nome original.

## População afetada

Quem envia documentos ao storage, o root que compõe o job/worker e operadores que instalam
`libreoffice`/`verapdf`. Consumidores que esperam HTML estático acessível recebem página segura
com `lang`, `title` e headings; documentos com anexos/imagens remotas perdem objetos embutidos.

## Oráculo

`derived`: testes `docs_*` em `tests/digest_docs.rs`, `docs/adr/0012-docs-sanitizer.md` e o
contrato de `docs/design/12-digestao-e-otimizacao.md` §5.7. A decisão não prova conformidade
PDF/A ou PDF/UA nem garante que metadados de Office sejam removidos pelo LibreOffice.

## Contraexemplo

Devem falhar se a intenção for violada:

- HTML com `<script>`, `<style>`, `<iframe>`, `<object>`, `<embed>`, `<form>`, `<input>`,
  `<button>`, `<svg>`, `<math>`, `<meta>`, `<link>`, `<base>`, `<img>`, `on*` ou `style=`
  sobreviver na saída (`docs_html_sanitized_no_active_content`).
- mXSS com `<scr<script>ipt>`, comentários aninhados/malformados (`--!>`), NUL, aspas quebradas
  ou esquemas codificados (`java&#115;cript:`, `java%73cript:`, `&#106;avascript:`) virar
  atributo/script (`docs_html_sanitizer_is_server_side_and_blocks_mxss`).
- Link `javascript:`/`data:`/`vbscript:`/`file:` ou URL remota buscada; imagem remota ou `<link>`
  emitido (`docs_links_not_fetched_and_no_network`).
- DOCX com `vbaProject`/`vbaData`, ODT com `Basic/`/`scripts/`, EPUB com
  `META-INF/encryption.xml`/`rights.xml`, RTF com `\objdata`/`\object` ou OLE cifrado aceito
  (`docs_formats_allowlist_and_macro_policy`, `docs_encrypted_input_explicit_policy`).
- Saída HTML sem `title`/`lang`/heading/landmark ou com `alt` inventado
  (`docs_html_has_title_lang_headings_and_alt_policy`).
- Markdown com HTML cru ativo ou link perigoso (`docs_markdown_escapes_untrusted`).
- Limites de bytes/páginas/timeout ignorados ou ferramenta ausente passando em silêncio
  (`docs_limits_size_pages_timeout`).
- PDF sem validador anunciado como conforme, ou falha do validador publicando artefato
  (`docs_pdf_reuses_pdf_validation`).

## Alternativa real

Usar o `html-auy` como sanitizador economizaria código, mas o crate é builder tipado e não é
sanitizador de HTML arbitrário `[INFERENCE]`; assumir isso seria confiar em entrada não
confiável. A Sanitizer API nativa é client-side, com suporte desigual (Safari ausente) e não
serve como defesa única. DOMPurify só faria sentido como preview client-side. Usar Pandoc para
tudo adicionaria outra ferramenta/hash/versão sem resolver a sanitização do HTML nem a validação
PDF. Anunciar PDF/UA pelo exit code da conversão daria falso positivo de conformidade.

## Escolha

- **Entrada:** enum explícito `DocumentInputFormat::{Docx,Odt,Rtf,Txt,Markdown,Epub,Html}`
  (`DocumentRecipe` sem `Default`). TXT/Markdown/HTML exigem UTF-8 sem NUL/controle; DOCX/ODT/EPUB
  exigem ZIP `PK\x03\x04` e são rejeitados se contiverem marcadores de macro (`vbaProject`,
  `vbaData`, `Basic/`, `scripts/`) ou cifra/DRM (`encryption.xml`, `rights.xml`); RTF exige
  `{\rtf` e rejeita `\objdata`/`\object`; OLE/formatos fora da allowlist falham como
  `digest.input_invalid`. A checagem é por marcadores no container bruto (conservadora; não
  descompacta Zip sem a feature `digest-zip`).
- **Saída:** enum `DocumentOutput::{Markdown,Html,Pdf(PdfProfile),Docx,Odt}`; variantes
  `markdown/html/pdf/docx/odt` e nomes fixos `document.md/.html/.pdf/.docx/.odt` no workspace;
  paths finais são server-generated pelo worker. Tipos de mídia declarados:
  `text/markdown`, `text/html`, `application/pdf`, MIME DOCX e MIME ODT. Receita rejeita lista
  vazia e variantes duplicadas.
- **Sanitizador:** módulo privado dedicado `digest_docs_sanitize.rs` (submódulos `attrs`,
  `serialize`, `text`), sem `innerHTML` e sem reparsear a própria saída. Tokenizador de passagem
  única sobre `char`s: comentários (`-->` e `--!>`), declarações, CDATA e instruções são
  descartados; texto tem entidades decodificadas uma vez e é reescapado por contexto
  (`html_auy::escape::text/attr` é usado apenas como escape de contexto, nunca como sanitizador
  ou builder); nomes de tag/atributo são normalizados e só a allowlist é emitida.
- **Allowlist de tags:** `p, br, h1..h6, ul, ol, li, strong, em, code, pre, blockquote, table,
  thead, tbody, tr, th, td, a, section, article, main, header, footer`. Tags ativas ou
  desconhecidas são removidas; `script/style/title/textarea/xmp/iframe/noembed/noframes/noscript/
  template/svg/math/object/plaintext` descartam também o conteúdo até o fechamento (ou EOF).
  `form/input/button/select/meta/link/base` descartam apenas a tag. Imagens (`img`) não estão na
  allowlist: são omitidas, nenhum `alt` é inventado e nenhum recurso remoto é buscado.
- **Allowlist de atributos:** `href` (somente em `a`), `title`, `lang`, `scope` (em `th`:
  `row|col|rowgroup|colgroup`) e `colspan`/`rowspan` (em `th`/`td`, inteiro 1..=1000). Sem
  `style`, `class`, `id`, `src`, `srcset`, `target` livre ou `on*`. Links só são emitidos quando
  `sanitize_links=true` e o destino é relativo ou `http://`/`https://`/`mailto:`; validação decodifica
  entidades uma vez, rejeita controles/espaços/aspas/`\`/parênteses/colchetes, `//`, esquema
  desconhecido e `%` no esquema; links externos recebem `rel="noopener noreferrer"` e não são
  buscados. `sanitize_links=false` remove tags `a` preservando o texto.
- **Documento HTML de saída:** `<!DOCTYPE html>`, `<html lang="…">` (BCP-47 simplificado,
  default `und`), `<meta charset="utf-8">`, `<title>` do título explícito ou `Document`, `<h1>`
  de fallback quando a entrada não tem heading nível 1, `<main>` quando não há landmark principal,
  tabelas semânticas e atributos numéricos normalizados. `strip_metadata=true` zera
  `DocumentSet.title/language` e usa defaults no HTML; conversões externas registram o aviso
  `digest.metadata_strip_best_effort` porque o LibreOffice pode preservar metadados do binário.
- **Markdown:** saída escapa HTML cru e esquemas perigosos; parser determinístico mínimo cobre
  headings, parágrafos, listas (`ul`/`ol`), citação, blocos/código inline e links com
  `[texto](url)`; a saída HTML usa a mesma allowlist e o mesmo sanitizador. Markdown para
  Markdown passa pelo fragmento canônico seguro antes de virar texto.
- **Ferramentas:** papel `libreoffice` é obrigatório para DOCX/ODT/RTF/EPUB entrada ou saída
  PDF/DOCX/ODT; argv fixo `--headless --norestore --nolockcheck --nodefault
  --nofirststartwizard [--infilter=<filtro fixo>] --convert-to <filtro fixo> --outdir out
  input.bin` (sem shell, sem nome original, workspace como HOME/TMPDIR, rede `Deny`). Entradas
  puras preparadas para ferramenta são gravadas como HTML sanitizado em `input.bin` com
  `--infilter=HTML (StarWriter)`. Saída da ferramenta é lida de `out/input.<ext>` com teto de
  bytes e recopiada para `document.<ext>`; `out/` é criado 0700 no workspace. `pandoc` não é
  usado neste slice; EPUB depende do suporte do LibreOffice configurado (falha explícita se a
  ferramenta não converter).
- **PDF:** `Pdf(PdfProfile)` reusa o tipo de `digest-pdf` (`PdfA2b`, `PdfA3b`, `PdfUa1`,
  `PdfUa2`) na receita; conversão gera PDF via LibreOffice. Validação: se o papel `verapdf`
  estiver configurado, executa `verapdf --flavour {2b|3b|ua1|ua2} document.pdf`; sucesso grava
  `ValidationReport::validated("verapdf", versão)` com limitação explícita de que o perfil não
  prova título/idioma/ordem de leitura/alt; falha (`ToolFailed`) vira `digest.validation_failed`
  e nada é publicado; erro de configuração/timeout propaga; papel ausente gera
  `ValidationReport::unverified` com limitação, nunca conforme. Conversão sozinha nunca vira
  `Validated`.
- **Limites:** teto de entrada `min(recipe.max_bytes, limits.max_input_bytes)`, teto por saída
  `min(recipe.max_bytes, limits.max_output_bytes)`, soma `max_total_output_bytes`, timeout por
  ferramenta do runner e `max_timeout` do worker. `max_pages` é aplicado a páginas estimadas por
  texto (1800 caracteres por página) e a contagem de objetos `/Type /Page` em PDF; se a contagem
  não for observável, fallback conservador estima 100000 bytes por página, registra
  `digest.page_count_estimated` e ainda aplica o teto.

## Consequência

HTML/Markdown puros não dependem de ferramenta e produzem saída determinística; conversões
externas são fail-closed e confinadas ao sandbox com hashes/versões. Qualquer tag, atributo,
esquema ou formato novo exige atualizar allowlist, testes e este ADR. A saída perde imagens,
estilos, classes, formulários e scripts de propósito; `alt` de imagens não é importado nem
inventado. O teto de páginas em binários Office sem conversão HTML é estimado; a remoção de
metadados em DOCX/ODT/PDF externos é best-effort e sinalizada. Gates: `tests/digest_docs.rs`,
`cargo clippy --features "digest-docs,memory"` e revisão deste ADR.

## Não provado

- Ferramentas reais: `verapdf` está ausente no ambiente; o teste real de LibreOffice é
  `#[ignore]` e não foi executado (ver `docs/evidence/docs.md`). Conformidade PDF/A/PDF/UA real
  não é provada por fake nem por exit code; fixtures reais de perfil são pendência.
- EPUB real depende do importador do LibreOffice instalado; conversão de EPUB não foi validada
  com fixture real.
- Remoção de metadados/PII em documentos externos não é garantida pelo LibreOffice.
- A extração de texto/alt de DOCX/ODT/PDF não existe: estrutura acessível de origens binárias
  depende da conversão e não é afirmada como conforme.
- O sanitizador é linear e testado contra payloads mXSS nomeados, mas não passou por fuzz,
  auditoria externa ou prova formal; a checagem de macros/cifra em ZIP é por marcadores brutos,
  podendo rejeitar falso positivo ou deixar a ferramenta falhar em container cifrado sem marcador.
- Contagem de páginas em PDF comprimido pode usar fallback por bytes; não é contagem exata.

## Gatilho de reavaliação

Novo formato/tag/atributo/esquema; inclusão de Pandoc ou outro extrator de estrutura/alt;
exigência de remoção comprovada de metadados; validador PDF real com fixtures PDF/A e PDF/UA;
mudança de importador EPUB do LibreOffice; ou revisão de segurança/fuzz do sanitizador.
