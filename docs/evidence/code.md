# Evidência `digest-code` — etapa 5.10

- **Estado:** `pass` nos testes offline do adaptador; revisão manual de navegador/AT/CSP
  `not_run`.
- **Feature:** `digest-code` (`digest` + `html-auy` 0.4.0); sem ferramenta externa, processo,
  shell, rede ou highlighter em runtime.
- **Comandos executados (2026-12-22):**
  - `cargo test --locked --features "digest-code,memory" --test digest_code` —
    10 passaram, 0 falharam.
  - `cargo clippy --locked --features "digest-code,memory" --lib --test digest_code -- -D warnings`
    — sem avisos/erros.
  - `cargo check --locked --no-default-features` — passou (módulo `digest-code` não compilado).
  - `cargo check --locked --features digest-code` — passou.
- **Coberto pelos testes:**
  - `code_escapes_xss_payloads_in_static_html`: payloads `</code><script>`, `<img onerror>`,
    `<!--`, aspas e Unicode no código e no título saem escapados em texto/atributo.
  - `code_unknown_language_is_plain_text`: linguagem desconhecida vira `text`/`language-text`;
    alias `rs` vira `rust`.
  - `code_limits_bytes_lines_and_control_chars`: limites de bytes/linhas e teto acima do worker
    rejeitam (`digest.limit_exceeded`/`digest.config_invalid`); NUL e BEL rejeitados
    (`digest.input_invalid`); entrada válida dentro dos limites passa.
  - `code_output_has_no_script_or_event_attributes`: nenhuma tag `script`/`iframe`/`img`/
    `object`, nenhum atributo `on*`/`style=` e nenhum `CodeMirror`.
  - `code_no_external_css_import_or_url`: no HTML/CSS não há `@import`, `url(`, `http(s)://`,
    `<link>`, `src=`, `href=` nem `@font-face`.
  - `code_line_numbers_are_hidden_from_copy_and_at`: gutter separado, antes de `<pre>`, com
    `aria-hidden="true"` e `user-select: none`; conteúdo de `<code>` contém só o código.
  - `code_long_lines_are_keyboard_scrollable_or_wrapped`: modo rolagem tem
    `role="region" tabindex="0"` e `overflow-x: auto`/`white-space: pre`; modo quebra tem
    `white-space: pre-wrap`/`overflow-wrap: anywhere`.
  - `code_contrast_is_not_color_only`: CSS fixo com temas claro/escuro, contorno de foco,
    peso/itálico em tokens e gutter não cromático (separação por borda e `aria-hidden`).
  - `code_output_is_quarantined`: um derivado `code`/`text/html`, path `digest/…/code/code.html`
    sem nome original, estado `Quarantined`, `CodeSet` com variante/linguagem e validação
    `Unverified`.
  - `code_only_utf8_text_input_accepted`: UTF-8 inválido/truncado vira `digest.unsupported`;
    UTF-8 com acento/emoji é preservado e escapado.
- **Não provado / `not_run`:**
  - Renderização real, contraste medido em tela, zoom 200–400%, `prefers-contrast` e leitura
    manual em NVDA/VoiceOver/TalkBack: `not_run` (sem navegador/AT neste ambiente).
  - CSP com hash do `<style>` servida por router real: `not_run`; a ADR 0015 deixa a receita de
    headers/CSP como recomendação ao root.
  - Highlighter server-side com spans de token: não há na v1 (texto monoesquema escapado); o CSS
    reserva `.tok-*` com peso/itálico além de cor.
  - Não há ferramenta externa real a marcar `ignored`: a receita não configura nem executa
    processo algum (`DigestConfig` com zero ferramentas).
