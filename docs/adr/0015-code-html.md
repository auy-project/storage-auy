# 0015 — HTML estático de código via `html-auy` sem runtime nem recursos remotos

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho

A subetapa 5.10 entrega `digest-code` como derivado normal em quarentena. O código-fonte é dado
não confiável (HTML/SVG/JS/Unicode/controle) e não pode virar script executável, preview ativo,
pedido de rede ou HTML injetado. O crate já permite compor `html-auy` atrás de feature + ADR
como exceção explícita ao núcleo; era preciso fixar o formato do HTML, o escape, a política de
CSS/CSP, os limites e a acessibilidade antes de escrever o adaptador.

## Pedido

Da especificação da etapa 5.10: “HTML estático via `html-auy`/highlighter server-side:
`<pre><code>` … **sem JavaScript/CodeMirror em runtime, sem execução/compilação/shell/rede,
sem recurso externo**; CSS sem `@import`/URL livre; saída em quarentena como derivado normal.”
Acessibilidade: números de linha `aria-hidden`/fora do texto copiado, linhas longas em região
rolável focável com nome acessível ou `pre-wrap`, contraste AA sem cor como único sinal.
Ficam de fora: editor, preview executável, highlighter com processo/rede e decisão de CSP no
storage.

## População afetada

Root/template que enfileira jobs, publica o derivado e o serve; pessoas que leem/copiam código
com leitor de tela, teclado ou zoom; mantenedores que revisam HTML/escape/CSS. Quem fica de fora:
`digest-code` não executa código, não compila, não chama ferramenta externa e não produz token
spans por heurística de linguagem nesta versão.

## Oráculo

`derived`: especificação 5.10, testes `tests/digest_code.rs`, revisão de API e revisão manual
de acessibilidade/CSP. Os testes provam escape, ausência de script/atributos de evento, ausência
de URL/`@import`, limites, controle, UTF-8, quarentena e sinais não cromáticos no CSS. Eles não
provam renderização em navegador, contraste medido em display real nem leitor de tela.

## Contraexemplo

- Remover o escape de título/código/atributos: `code_escapes_xss_payloads_in_static_html` e
  `code_output_has_no_script_or_event_attributes` falham com `</code><script>`, `<img onerror>`,
  `<!--` e aspas.
- Inserir `<script>`, `on*`, `style=`, `CodeMirror`, `<link>`, `@import`, `url(` ou URL no HTML/CSS:
  os testes de script/evento e de recurso externo falham.
- Emitir números de linha dentro de `<code>` ou sem `aria-hidden`/`user-select: none`: o teste
  de números de linha falha.
- Deixar linha longa sem `tabindex="0"` + rolagem horizontal ou sem `pre-wrap`: o teste de linha
  longa falha.
- Aceitar UTF-8 inválido, NUL/controle C0/C1 ou exceder bytes/linhas: os testes de UTF-8 e
  limites falham com `digest.unsupported`, `digest.input_invalid` ou `digest.limit_exceeded`.
- Publicar fora de quarentena ou com nome original no path: o teste de quarentena/CAS falha.

## Alternativa real

1. **Highlighter de biblioteca (syntect/tree-sitter) ou ferramenta externa**: produz spans
   coloridos mais ricos, mas adiciona dependência/feature, superfície de parsing hostil,
   gramática grande e, no caso externo, mais um binário/sandbox a auditar. A v1 não precisa de
   spans para cumprir o contrato; o CSS já reserva `.tok-*` com peso/itálico além de cor para
   quando um highlighter confiável for adicionado.
2. **CodeMirror/editor em runtime**: oferece edição e realce imediato, mas exige JavaScript,
   viola a proibição de runtime/execução e amplia XSS/DOM clobbering — rejeitado.
3. **Devolver só `CodeSet` puro e deixar o HTML 100% para o root**: preserva o worker sem HTML,
   mas a subetapa pede explicitamente o HTML estático via `html-auy` e seu gate de XSS/rolagem;
   o derivado continua sendo dado normal em quarentena, e o root mantém a decisão de servir/CSP.

## Escolha

- **Receita explícita:** `CodeRecipe` pública (re-exportada em `digest::CodeRecipe`) com campos
  públicos e sem `Default`/`from_env`: `title: Option<String>`, `language: String`,
  `line_numbers: bool`, `wrap_long_lines: bool` (`true` = `pre-wrap`, `false` = rolagem
  horizontal), `max_bytes: Option<u64>` e `max_lines: Option<u32>`. `None` em `max_bytes` usa o
  teto de entrada do worker; `None` em `max_lines` não acrescenta teto de linhas. Limite zero,
  teto acima do worker, título vazio/com controle, linguagem fora de identificador ASCII
  (`[A-Za-z0-9][A-Za-z0-9+#._-]*`, até 32 bytes) e entradas inválidas são `digest.config_invalid`.
- **Linguagem:** allowlist canônica (`rust`, `javascript`, `typescript`, `python`, `html`, `css`,
  `json`, `toml`, `yaml`, `markdown`, `bash`, `sql`, `c`, `cpp`, `csharp`, `go`, `java`,
  `kotlin`, `ruby`, `php`, `xml`, `diff`, `text`) com aliases comuns (`rs`, `js`, `ts`, `py`, …);
  identificador ASCII desconhecido vira `text`. O `CodeSet` e o HTML usam a linguagem canônica;
  o fingerprint cobre todos os campos declarados da receita.
- **Entrada:** leitura de `input.bin` apenas; UTF-8 inválido/binário -> `digest.unsupported`;
  NUL e controles fora de `\t`, `\n`, `\r` -> `digest.input_invalid`; CRLF/CR normalizados para
  LF só para contagem/renderização; bytes/linhas acima do teto -> `digest.limit_exceeded`.
  `line_count` é `lines().count()` e `truncated` é sempre `false` (v1 rejeita em vez de truncar).
- **HTML:** via `html-auy` (`escape::text`/`escape::attr`) para todo valor dinâmico, dentro de um
  esqueleto estático fixo: `<!DOCTYPE html>`, `<html lang="pt-BR">`, `<title>`/`<h1>` opcionais,
  `<main><article>`, `<div class="code-scroll ..." role="region" tabindex="0" aria-label="...">`,
  gutter separado opcional `<div class="gutter" aria-hidden="true">`, e
  `<pre class="code-block"><code class="language-…">` com o texto escapado. Não há `<script>`,
  `CodeMirror`, `<iframe>`, `<link>`, `style=`, `on*`, `@import`, `url(`, `http(s)://` nem
  recurso remoto. O CSS é um bloco `<style>` constante com tokens de cor AA para tema claro e
  escuro (`prefers-color-scheme`), foco `:focus-visible` com contorno, e distinção não cromática:
  gutter tem borda e `user-select: none`; `.tok-keyword` usa peso 700 e `.tok-string`/
  `.tok-comment` usam itálico. A v1 é monoesquema (sem spans de token), então cor não é sinal
  de semântica; tokens futuros já têm contraste + peso/itálico.
- **Acessibilidade:** gutter fora de `<code>` e `aria-hidden="true"`/`user-select: none`;
  região rola horizontalmente quando `wrap_long_lines == false` ou quebra com `pre-wrap` +
  `overflow-wrap: anywhere` quando `true`; região tem nome acessível (“Código” ou “Código:
  <título>”); título escapado em `<title>` e `<h1>`. O HTML estático não é anunciado como
  conforme: `ValidationReport::unverified(...)` registra a falta de validação independente em
  navegador/AT.
- **Saída/CAS:** variante `code`, extensão `html`, arquivo interno `code.html`, media type
  `text/html`, publicado como objeto normal em quarentena via worker/CAS; `CodeSet { title,
  language, line_count, truncated: false, variant: "code" }`. Nenhuma ferramenta externa é
  configurada ou executada; `DigestConfig` pode ter zero ferramentas.
- **CSP/headers recomendados ao root:** como o CSS é inline, o router deve calcular o hash
  SHA-256 do conteúdo de `<style>` (ou extrair o CSS para same-origin) antes de servir, e não
  confiar em `'unsafe-inline'` como padrão. Baseline recomendada: `default-src 'none';
  script-src 'none'; style-src 'sha256-…'; img-src 'none'; font-src 'none'; connect-src 'none';
  base-uri 'none'; form-action 'none'; frame-ancestors 'none'; sandbox`, com
  `Content-Type: text/html; charset=utf-8`, `X-Content-Type-Options: nosniff`,
  `Referrer-Policy: no-referrer` e `Content-Disposition` coerente. O `MediaType` do contrato não
  carrega `charset`; o parâmetro fica no HTTP.

## Consequência

- Fica fácil auditar o HTML inteiro: esqueleto constante + três pontos de escape de `html-auy`.
- Fica proibido adicionar script, runtime, `on*`, `style=` livre, URL/`@import`, ferramenta
  externa ou truncamento silencioso nesta receita; qualquer um deles exige nova decisão.
- O root continua dono de CSP/headers, cache e decisão de servir; `storage-auy` não promete que
  o HTML é conforme nem que CSP foi testada em navegador.
- O highlighter real fica para outra ADR; a v1 entrega texto escapado e legível com contraste AA
  planejado, e qualquer span futuro deve passar pelo mesmo escape e pela regra não cromática.

## Não provado

- Renderização real em navegador, cálculo de contraste medido e leitura por NVDA/VoiceOver/
  TalkBack não foram executados nesta subetapa (`not_run` em `docs/evidence/code.md`).
- O CSS usa valores de contraste calculados manualmente/por inspeção, não medidos por ferramenta
  de auditoria; `prefers-contrast`, zoom de 200–400% e cópia real do gutter não foram testados.
- Não há highlighter de linguagem nem spans de token emitidos; apenas classes CSS reservadas.
- A CSP recomendada é orientação de composição, não uma prova de política ativa neste crate.

## Gatilho de reavaliação

- Entrada real com highlighter de biblioteca/ferramenta que exija spans, novos formatos ou
  dependência adicional.
- Requisito de truncamento explícito (`truncated: true`) ou de chunking de código maior que os
  limites atuais.
- Falha de revisão manual de AT/contraste ou necessidade de CSP testada em navegador que não
  caiba em `style-src 'sha256-…'` sem extrair o CSS.
