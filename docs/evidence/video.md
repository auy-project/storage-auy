# Evidência `digest-video` — etapa 5.8

- **Estado:** `pass` nos testes offline e no smoke real local com `ffmpeg`/`ffprobe` 9.0.3 e
  `bwrap` 0.13.1; validação independente de codecs/container e compatibilidade de players
  ficam `not_run`/`Unverified`.
- **Feature:** `digest-video` (`digest`); ferramentas externas configuradas pelo root
  (`ffprobe` + `ffmpeg`), sem shell, GPU ou rede por padrão.
- **Ambiente verificado (2026-12-22):**
  - `bubblewrap 0.13.1` (`/usr/bin/bwrap`).
  - `ffmpeg version 9.0.3` e `ffprobe version 9.0.3` (`/usr/bin/ffmpeg`,
    `/usr/bin/ffprobe`); pacote Fedora 45 `ffmpeg 9.0.3-1.fc45`, licença reportada `GPLv3+`.
  - Encoders observados em `ffmpeg -hide_banner -encoders`: `libsvtav1`, `libaom-av1`,
    `libopus`, `libx264`, `aac` (nativo). O adaptador usa `libsvtav1`/`libopus` no WebM e
    `libx264`/`aac` no MP4 opcional; `libaom-av1` é alternativa documentada, não usada.
- **Comandos executados:**
  - `cargo test --locked --features "digest-video,memory" --test digest_video --test digest_video_extra`
    — `9 passed; 0 failed` em `digest_video` e `2 passed; 0 failed; 1 ignored` em
    `digest_video_extra` (o `#[ignore]` é o smoke real).
  - `cargo test --locked --features "digest-video,memory" --test digest_video_extra -- --ignored`
    — `1 passed; 0 failed` (`video_real_ffmpeg_smoke`: fixture real 160×120, 10 fps, 1 s com
    áudio gerada por `libx264`/`aac`, depois WebM AV1/Opus + MP4 H.264/AAC + `poster.jpg`
    pelo worker/sandbox; 2 variantes e 3 saídas em quarentena).
  - `cargo clippy --locked --features "digest-video,memory" --lib --test digest_video --test digest_video_extra -- -D warnings`
    — verde.
  - `cargo check --locked --no-default-features` — verde (módulo não compilado).
  - `cargo check --locked --features digest-video` — verde.
  - `rustfmt --edition 2024 --check src/digest_video.rs src/digest_video/media.rs
    src/digest_video/pipeline.rs src/digest_video/recipe.rs src/digest_video/subtitles.rs
    tests/digest_video.rs tests/digest_video_extra.rs tests/digest_video/support.rs
    tests/digest_video/helpers.rs` — verde.
- **Arquivos:** `src/digest_video.rs` (reexports) com helpers
  `src/digest_video/{recipe,media,pipeline,subtitles}.rs` (todos ≤ 500 linhas); testes
  `tests/digest_video.rs` (9 testes obrigatórios) e `tests/digest_video_extra.rs`
  (validação/plano + smoke real `#[ignore]`) com helpers `tests/digest_video/{support,helpers}.rs`.
  Nenhum `Cargo.toml`/`Cargo.lock`/`lib.rs`/`digest.rs` foi editado.
- **Coberto pelos testes offline (`tests/digest_video.rs`):**
  - `video_outputs_selected_profiles_and_no_upscale`: `WebmAv1Opus` produz
    `video_av1.webm` com `-c:v libsvtav1 -c:a libopus -f webm`, `crf`, bitrate de áudio,
    `-map_metadata -1` e `scale=640:360` para origem 640×360 (sem upscale); com origem
    1280×720 e ambos os perfis, `scale=640:360` e `Mp4H264Aac` produz `video_h264.mp4` com
    `-c:v libx264 -c:a aac -movflags +faststart -f mp4`, `-map_metadata 0`, sem `libsvtav1`;
    dimensões das duas variantes ≤ origem.
  - `video_rejects_over_duration_resolution_and_malformed`: duração acima de
    `max_duration_ms`, pixels acima de `max_pixels`, arquivo acima de `max_bytes` →
    `LimitExceeded`; probe malformado (parse inválido), probe com exit 1 e codec fora da
    allowlist → `InputInvalid`.
  - `video_metadata_has_dimensions_duration_poster_and_tracks`: origem 800×600/2,5 s, teto
    400×400 → variante 400×300/2,5 s, `VideoSet` com `poster: Some("poster")`, `tracks` com
    `Captions`/`pt-BR`/`Português`/`Vtt`, 3 saídas (vídeo, `poster.jpg` `image/jpeg`,
    `captions.vtt` `text/vtt`), `ValidationStatus::Unverified`, `Debug` sem `<video>`,
    `<source>`, `<track>` ou `<`; argv do poster com `scale=400:300`, `-frames:v 1`,
    `-q:v 4` e `-map_metadata -1`.
  - `video_subtitles_sanitized_webvtt`: remove `NOTE` e settings, remove `<b>`/`<img ...>` e
    conteúdo de `<script>`, escapa `a < b & c` como `a &lt; b &amp; c`, emite `WebVTT`
    canônico com blank line entre cues; VTT fora de ordem, fim ≤ início, sem cabeçalho,
    timestamp inválido e payload só com script → `ConfigInvalid`; `SubtitlePolicy::None`
    não gera `captions` nem `MediaTrack`.
  - `video_requires_explicit_transcription_policy`: `with_required_transcription` aceita a
    receita, mas plano e execução falham com `DigestError::UnsupportedInput` sem adapter;
    receita sem transcrição gera só 1 saída, sem `tracks`/`captions`/transcrição implícita.
  - `video_frame_limits_and_timeout_cleanup`: origem 2 s a 30/1 (60 quadros) com
    `max_frames = 59` → `LimitExceeded` e com `60` → sucesso; 30.000/1001 a 1 s (30 quadros
    arredondados para cima) com `max_frames = 29` → `LimitExceeded`; `ffmpeg` falso que
    dorme com `tool_timeout = 300 ms` → `DigestError::ToolTimeout` retentável e nenhum
    workspace `digest-*` restante em `workspace_root`.
  - `video_tool_runner_no_shell_no_network_by_default`: origem em
    `privado/segredo-original.webm`, `ffmpeg` falso grava `ARGS`/`ENV`/`NETROUTE`; argv
    contém `-i input.bin`/codecs fixos, não contém nome original/`privado`/`/bin/sh`/` -c `/`;`/`|`;
    ambiente contém somente `PATH=/usr/bin:/bin`, `HOME`/`TMPDIR`/XDG no workspace,
    `LANG`/`LC_ALL=C.UTF-8`, `TZ=UTC`, `SOURCE_DATE_EPOCH=0` e variáveis de shell (`PWD`,
    `SHLVL`, `_`); `/proc/net/route` não expõe rota default nem interfaces `eth*`/`enp*`/`wlan*`;
    sandbox com wrapper ausente → `DigestError::SandboxUnavailable`.
  - `video_outputs_quarantined`: 3 derivados (`webm-av1-opus`, `poster`, `captions`) com
    path `digest/<fingerprint>/video/<variant>.<ext>`, sem nome original/`privado`, estado
    `ObjectState::Quarantined` no outcome e no `head`; plano lista as mesmas variantes.
  - `video_poster_limits_image_policy`: 400×300 exige `poster_max_pixels ≥ 120000`
    (`119999` → `LimitExceeded`); `poster: false` não gera poster/`VideoSet.poster`;
    `ffmpeg` falso com poster de 2000 bytes e `max_output_bytes = 1024` → `LimitExceeded`
    antes de publicar.
- **Coberto por `tests/digest_video_extra.rs`:**
  - `video_recipe_validates_explicit_input`: perfis vazio/duplicado, dimensões fora de
    `2..=8192`, `crf` 64 (AV1) e 52 com MP4, bitrate 31/321, duração/quadros/pixels/bytes
    zero, `poster_max_pixels = 0`, idioma `pt_BR`, rótulo vazio e transcrição sem idioma
    válido → `ConfigInvalid`; `crf 52` com WebM é aceito; getters refletem a receita válida.
  - `video_plan_respects_max_outputs_limit`: 2 perfis + poster + `captions` (4 variantes)
    com `max_outputs = 2` → `LimitExceeded` no plano.
- **Não provado / `not_run`:**
  - Validação independente dos derivados (re-probe/decode de container/codec): não existe
    validador configurado; dimensões/duração das variantes derivam do probe da origem +
    receita, e `ValidationReport` é `Unverified`.
  - Outros builds/versões de FFmpeg, containers/CI com as ferramentas reais, fixtures
    grandes/streaming de longa duração, múltiplas faixas de áudio, `libaom-av1` real,
    muxing de `WebVTT`, HLS/DASH/DRM, GPU/`hwaccel` e transcrição de vídeo via
    `digest-ai-transcribe`: `not_run`/fora do escopo da v1.
  - Qualidade perceptual, compatibilidade em players, renderização visual de `poster.jpg`
    e legendas em navegador/AT: `not_run`; o teste real só prova que o pipeline
    worker/sandbox produz WebM/MP4/poster com os codecs do host.
  - `cargo fmt --all --check` / `./tools/verify.sh` completos não foram executados nesta
    fatia (outras fatias em edição concorrente); o `rustfmt --check` foi aplicado apenas aos
    arquivos criados/alterados desta fatia.
