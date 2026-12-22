# Evidência — áudio e transcrição (etapa 5.4)

- **Estado:** `pass` na orquestração com ferramentas falsas em sandbox real (`bwrap`),
  `pass` no teste real de `ffmpeg`/`ffprobe` executado com `--ignored`; sem chamada de rede
  em teste padrão.
- **Ambiente local:** Linux x86_64, `bubblewrap 0.13.1`, `ffmpeg 9.0.3` com `libopus`,
  `ffprobe 9.0.3`.
- **Comandos executados:**
  - `cargo test --locked --features "digest-audio,memory" --test digest_audio`
    → 4 passaram, 1 ignorado (`audio_real_ffmpeg_roundtrip_ignored`).
  - `cargo test --locked --features "digest-audio,digest-ai-transcribe,memory" --test digest_audio --test digest_audio_transcribe`
    → 10 passaram, 1 ignorado.
  - `cargo test --locked --features "digest-audio,memory" --test digest_audio -- --ignored`
    → `audio_real_ffmpeg_roundtrip_ignored` passou (WAV PCM pequeno → `Ogg/Opus`, duração
    450..=550 ms).
  - `cargo clippy --locked --features "digest-audio,memory" --lib --test digest_audio -- -D warnings`
    → ok.
  - `cargo clippy --locked --features "digest-audio,digest-ai-transcribe,memory" --lib --test digest_audio --test digest_audio_transcribe -- -D warnings`
    → ok.
- **Coberto pelos testes:**
  - `audio_opus_recipe_outputs_selected_containers`: containers pedidos (`ogg-opus`,
    `webm-opus`), tipos de mídia, args fixos (`libopus`, `-ar`, `-ac`, `-b:a`, `-vbr`,
    `input.bin`) e ausência de nome original.
  - `audio_rejects_over_duration_and_invalid_input`: `LimitExceeded` por duração,
    `InputInvalid` para probe inválido/zero e `ConfigInvalid` para containers/taxa/canais
    inválidos.
  - `audio_metadata_policy_explicit`: `Strip` vs `Preserve` muda spec/fingerprint e
    `-map_metadata -1`/`0`.
  - `audio_track_metadata_has_language_label_and_kind`: `MediaTrack` para VTT/SRT/texto/
    Markdown com `kind`, `language`, `label` e `format`.
  - `transcription_require_fails_on_provider_error`: `TranscriptionFailed`, nenhum derivado
    publicado, workspace limpo; VTT fora de ordem também falha.
  - `transcription_best_effort_records_failure`: aviso `digest.transcription_failed` e áudio
    entregue.
  - `transcription_never_uses_network_unless_configured`: sem papel `transcribe`, `Require`
    falha e `BestEffort` avisa; receita sem transcrição não avisa; provider local configurado
    roda com `NetworkPolicy::Deny`.
  - `transcription_vtt_is_escaped_and_valid`: `WEBVTT`, escape de `<script>`/`<b>`/`&`/
    `-->`, timestamps ordenados e ausência de controles.
  - `transcription_sends_no_pii_to_logs`: `Display`/`Debug`/`code`/`hint`/`reproduce` e
    `DigestOutcome` não carregam PII, transcript nem stderr.
  - `audio_outputs_are_quarantined`: estado `Quarantined`, path server-generated
    `digest/.../audio/...` sem nome original, `head` coerente e reexecução idempotente.
- **Ferramentas reais:** o teste real é `#[ignore]` e usa `ToolConfig` com
  `/usr/bin/ffmpeg`, `/usr/bin/ffprobe`, hash real e versão `ffmpeg version`/
  `ffprobe version`; passou nesta execução com `ffmpeg 9.0.3`. Em ambiente sem essas
  ferramentas ele permanece `not_run`.
- **Notas de base (fora do escopo deste adaptador):**
  - `DigestError::reproduce()` sugere `cargo test ... --test digest_audio` sem a feature
    `memory`; os testes usam `MemoryBackend`.
  - O runner monta `extra_ro_binds` antes de `--tmpfs /tmp`; diretórios de scripts falsos
    em `/tmp` ficam ocultos no sandbox. Os testes usam `/var/tmp` como base do tempdir
    enquanto a ordem do runner não for corrigida.
  - `cargo clippy --all-targets` compila alvos de teste de outras fatias ainda em andamento
    (ex.: `tests/digest_docs.rs`); por isso a verificação deste adaptador foi escopada em
    `--lib --test digest_audio --test digest_audio_transcribe`.
- **Não provado:** validação independente de codec/container (`ValidationReport` fica
  `Unverified`), provider HTTP real com TLS/egress/retenção (responsabilidade do root),
  bit-exatidão entre versões de `ffmpeg`/`libopus` e teste manual com leitor de tela/AT.
