# 0013 — Vídeo via FFmpeg/ffprobe em sandbox: AV1/WebM, MP4 opcional, poster e WebVTT

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho

A fatia 5.8 (`digest-video`) precisa transformar vídeo de origem não confiável em derivados
normais em quarentena: `WebM` com AV1/Opus e, só quando pedido, `MP4` com H.264/AAC; poster
normal (política de imagem); legendas `WebVTT` sanitizadas; metadados removidos ou preservados
por escolha explícita; sem upscale, sem GPU por padrão, sem rede e sem shell. O ambiente já
tem runner fail-closed (ADR 0004) com `ToolRunner`/`Workspace`; era preciso fixar codecs,
opções de FFmpeg, licença/versão, limites, argumentos e política de transcrição antes de
escrever o adaptador.

## Pedido

Da especificação 5.8: “`VideoRecipe` explícito: saídas declaradas (`WebmAv1Opus`; `Mp4H264Aac`
opcional sujeito a codecs), resolução/bitrate/CRF/escada explícitos, sem upscale, `faststart`
para MP4, limites de duração/resolução/frames/bytes/concorrência; FFmpeg/ffprobe
caminho/versão/hash/args fixos, sandbox/timeout, sem GPU por padrão; HLS/DASH/DRM fora até ADR;
original preservado; saída quarentena; `VideoSet`/`MediaTrack` expõem dimensões/duração/codecs/
poster/legendas … Legendas: normalizar faixas existentes para WebVTT sanitizado; transcrição
nova via `digest-ai-transcribe` com política explícita; mux/sidecar decidido pela receita;
poster/still é derivado normal (respeita limites de imagem); metadados removidos conforme
receita; sem buffer do vídeo inteiro; ferramenta stderr sanitizado; prova de env/sem shell.”
Ficam de fora: HLS/DASH, DRM, GPU/`hwaccel`, biblioteca nativa de codecs dentro do crate,
transcodificação em request, player/template e transcrição nova sem adapter explícito.

## População afetada

Composition root que configura `ffprobe`/`ffmpeg`, limites, sandbox e enfileira jobs; usuários
que publicam e assistem vídeo com `<video>`/`<track>`/`poster`; quem opera o sandbox e precisa
auditar binários/versões/licenças; pessoas que dependem de legendas legíveis e poster sem
metadados. Quem precisa de transcrição automática de vídeo continua dependendo de
`digest-ai-transcribe` com política explícita e adapter próprio; `digest-video` nunca
transcreve implicitamente.

## Oráculo

`derived`: especificação 5.8, ADR 0004 (sandbox fail-closed), testes
`tests/digest_video.rs` e `tests/digest_video_extra.rs`, `cargo clippy` da feature e revisão da
superfície pública. Os testes offline usam `ffprobe`/`ffmpeg` falsos em sandbox `bwrap` real e
provam: perfis selecionados e ausência de upscale; rejeição por duração/resolução/bytes/codec/
probe malformado; metadados de apresentação puros; sanitização de `WebVTT`; rejeição de
transcrição sem adapter; limites de quadros e limpeza de workspace em timeout; argv fixo sem
shell, ambiente mínimo e rede negada; quarentena/CAS; limites de pixel/bytes do poster;
validação de receita/plano e fail-closed de sandbox ausente. O teste real
`video_real_ffmpeg_smoke` é `#[ignore]` e foi executado neste host com `ffmpeg`/`ffprobe`
9.0.3, `bwrap` 0.13.1 e fixture de 160×120/1 s gerada por `libx264`/`aac` (ver
`docs/evidence/video.md`). Os testes não provam qualidade perceptual, rendimento em arquivos
grandes, leitura em todos os players nem conformidade de acessibilidade de player.

## Contraexemplo

- Escolher perfis fora do pedido, gerar `MP4` sempre, ou aceitar `profiles` vazio/duplicado:
  `video_recipe_validates_explicit_input` e `video_outputs_selected_profiles_and_no_upscale`
  falham.
- Remover o teto de dimensões, arredondar para cima, ou emitir `scale` maior que a origem:
  `video_outputs_selected_profiles_and_no_upscale` falha ao exigir `scale=640:360`/dims ≤
  origem; `video_rejects_over_duration_resolution_and_malformed` falha nos limites.
- Remover `-movflags +faststart` ou trocar codecs/args: o teste de perfis verifica
  `-c:v libsvtav1 -c:a libopus` no WebM e `-c:v libx264 -c:a aac -movflags +faststart` no MP4.
- Trocar argv por shell, herdar ambiente, incluir nome original ou permitir rede:
  `video_tool_runner_no_shell_no_network_by_default` falha em `ARGS`, `ENV` (allowlist de
  variáveis) e `/proc/net/route` (sem rota default); wrapper ausente deve virar
  `DigestError::SandboxUnavailable`.
- Remover limites de duração/pixels/bytes/quadros, ou não limpar workspace no timeout:
  `video_rejects_over_duration_resolution_and_malformed` e
  `video_frame_limits_and_timeout_cleanup` falham.
- Injetar `<script>`/`<img onerror>`/HTML no `WebVTT`, aceitar cues fora de ordem ou manter
  `NOTE`/settings: `video_subtitles_sanitized_webvtt` falha (saída canônica escapada, sem tags,
  timestamps monotônicos e sem sobreposição).
- Transcrever implicitamente ou ignorar `RequireTranscription`: `video_requires_explicit_
  transcription_policy` exige `DigestError::UnsupportedInput` sem adapter.
- Publicar fora de quarentena, nome original no path ou poster acima do limite de imagem/bytes:
  `video_outputs_quarantined` e `video_poster_limits_image_policy` falham.

## Alternativa real

1. **`libaom-av1` em vez de `libsvtav1`**: o build verificado tem ambos; `libaom-av1` é
   referência mais portável, mas bem mais lento em software para o mesmo preset. `libsvtav1`
   com `-preset 12` prioriza custo previsível no worker; trocar o encoder exige mudar o argv
   fixo/ADR e revisar compatibilidade do build.
2. **Muxar `WebVTT` dentro de WebM/MP4**: um único arquivo simplifica entrega, mas exige
   `-c:s webvtt`/`mov_text`, compatibilidade irregular entre players e mistura dados não
   confiáveis no container. O sidecar `captions.vtt` é derivado normal, servido por `<track>`
   e sanitizado em Rust antes de qualquer publicação; transcrição nova fica em
   `digest-ai-transcribe`.
3. **HLS/DASH/DRM ou GPU (`nvenc`/`vaapi`/`qsv`)**: reduziriam custo/entrega em produção, mas
   introduzem manifesto, segmentação, chaves/DRM, dependências de hardware/driver e superfície
   de rede/rede de entrega. Ficam fora até ADR própria; esta receita é transcodificação única
   progressiva, software, sem rede.
4. **Biblioteca de codecs via FFI no crate**: evitaria processo externo, mas traria `unsafe`,
   dependências pesadas e perda do sandbox; o projeto já fixou ferramenta externa explícita no
   runner (ADR 0004).

## Escolha

- **Superfície pública:** `digest::VideoProfile::{WebmAv1Opus, Mp4H264Aac}` e
  `digest::VideoRecipe` (reexportados por `digest.rs`), sem `Default`/`from_env`.
  `VideoRecipe::new` recebe explicitamente `profiles`, `max_width`, `max_height`, `crf`,
  `audio_bitrate_kbps`, `max_duration_ms`, `max_frames`, `max_pixels`, `max_bytes`,
  `strip_metadata`, `poster`, `poster_max_pixels` e uma `SubtitlePolicy` construída por
  `VideoRecipe::subtitles_none()`, `subtitles_vtt(language, label, vtt)` ou
  `subtitles_require_transcription(language, label)`; builders `with_normalized_vtt`,
  `with_required_transcription` e `with_poster` revalidam. `SubtitlePolicy` é enum explícito
  (`None | NormalizeVtt { language, label, vtt } | RequireTranscription { language, label }`)
  mantido no módulo interno e acessível pelos métodos acima; não há valor implícito.
- **Validação:** perfis não vazios e sem duplicata; `max_width`/`max_height` em `2..=8192`;
  `crf` em `0..=63` para AV1 e `0..=51` quando MP4 está selecionado; bitrate de áudio em
  `32..=320` kbps; duração `1..=86_400_000` ms; quadros `1..=10_000_000`; pixels e bytes
  `1..=1_000_000_000`; `poster_max_pixels` `1..=1_000_000_000`; idioma no subconjunto
  `BCP-47` (`2..=8` letras iniciais, subtags alfanuméricas), rótulo `1..=128` bytes sem
  controle; `WebVTT` deve ter cabeçalho, cues em ordem sem sobreposição, end > start e
  payload não vazio após sanitização. Violação é `DigestError::ConfigInvalid`.
- **Ferramentas e argv fixo:** papéis `ffprobe` e `ffmpeg` vêm de `ToolConfig` (programa
  absoluto, versão exigida no `version_arg`, SHA-256, timeout) e são executados via
  `worker.run_tool` no `ToolRunner` fail-closed (`--unshare-all` com `NetworkPolicy::Deny`,
  `env_clear` + ambiente mínimo, cwd no workspace, stdio controlado, stderr oculto, timeout e
  kill de grupo). A entrada é sempre `input.bin` relativo; nunca há nome original em argv ou
  workspace.
  - `ffprobe -v error -select_streams v:0 -show_entries
    format=duration:stream=codec_name,width,height,avg_frame_rate -of
    default=noprint_wrappers=1 input.bin`. Requer codec de vídeo na allowlist
    (`h264`, `hevc`, `vp8`, `vp9`, `av1`, `mpeg4`, `mpeg2video`, `theora`, `prores`, `mjpeg`,
    `ffv1`, `vc1`, `wmv3`), largura/altura ≥ 2, duração > 0 e `avg_frame_rate` num/den > 0;
    falha de saída ou parse vira `InputInvalid`; truncamento vira `InputInvalid`.
  - **WebM/AV1/Opus:** `-hide_banner -nostdin -y -i input.bin -map 0:v:0 -map 0:a:0?
    -map_metadata { -1 | 0 } -vf scale=<w>:<h>:flags=lanczos -pix_fmt yuv420p
    -c:v libsvtav1 -crf <n> -preset 12 -c:a libopus -b:a <kbps>k -f webm video_av1.webm`.
  - **MP4/H.264/AAC (só se selecionado):** mesmos prefixos/map/filtro/pix_fmt, depois
    `-c:v libx264 -crf <n> -c:a aac -b:a <kbps>k -movflags +faststart -f mp4 video_h264.mp4`.
    O perfil depende de `libx264`/`aac` disponíveis no FFmpeg configurado; ausência/codec
    indisponível falha como `ToolFailed`/`ToolVersionMismatch`, nunca fallback silencioso.
  - **Sem upscale:** `target_dimensions` limita por `max_width`/`max_height` preservando
    proporção, arredonda lados para baixo em par (mínimo 2, `yuv420p`) e nunca excede a
    origem; quando a origem já cabe nos tetos, o filtro mantém as dimensões da origem (pares).
  - **Poster:** só com `poster == true`, `ffmpeg -hide_banner -nostdin -y -i input.bin
    -map 0:v:0 -map_metadata -1 -vf scale=<w>:<h>:flags=lanczos -frames:v 1 -q:v 4
    -f image2 -update 1 poster.jpg`; dimensões iguais às do vídeo de saída; pixels do poster
    acima de `poster_max_pixels` -> `LimitExceeded` antes de codificar; bytes passam pelos
    tetos `max_output_bytes` do worker; saída normal em quarentena, `VideoSet.poster =
    Some("poster")`.
  - **Sem GPU:** nenhum `-hwaccel`, `cuda`, `vaapi`, `qsv`, `nvenc` ou filtro de dispositivo;
    software puro.
- **Legendas:** `SubtitlePolicy::None` não gera saída/faixa; `NormalizeVtt` é sanitizado em
  Rust e gravado como `captions.vtt` (`text/vtt`, variante `captions`) com `MediaTrack { kind:
  Captions, language, label, format: Vtt }`; `RequireTranscription` retorna
  `DigestError::UnsupportedInput` em plano e execução enquanto não houver adapter de
  transcrição de vídeo configurado (fail-closed, nunca ignora nem chama rede). O sanitizador
  descarta `NOTE`/`STYLE`/`REGION`, exige `WEBVTT`, timestamps `HH:MM:SS.mmm`/`MM:SS.mmm`
  válidos e monotônicos sem sobreposição, ignora settings de cue, remove tags HTML e o
  conteúdo de `<script>`/`<style>`, escapa `&`/`<`/`>`, colapsa espaços e emite cabeçalho +
  cues canônicos; entrada inválida é `ConfigInvalid`. Sem muxing de legenda no container.
- **Limites:** além dos tetos do worker, a receita aplica `max_bytes` ao arquivo de entrada,
  `max_duration_ms`, `max_pixels` e `max_frames` (estimado por `duração_ms × fps`,
  arredondado para cima) à origem; exceder é `LimitExceeded`. Cada saída é lida do workspace
  com hash SHA-256/tamanho computados pelo adaptador (`ValidationFailed` se vazia) e limitada
  por `max_output_bytes`; o total e a quantidade de saídas continuam sendo impostos pelo
  worker. O workspace 0700 é único por job, limpo em `Drop` e drenado em timeout/kill de
  grupo.
- **Saídas/quarentena:** variantes `webm-av1-opus` (`video/webm`, `video_av1.webm`),
  `mp4-h264-aac` (`video/mp4`, `video_h264.mp4`), `poster` (`image/jpeg`, `poster.jpg`) e
  `captions` (`text/vtt`, `captions.vtt`), nesta ordem determinística no plano; paths
  server-generated `digest/<plan_fingerprint>/video/<variant>.<ext>`, publicados pelo worker
  em quarentena/CAS. `PresentationMetadata::Video(VideoSet { source_width, source_height,
  duration_ms, variants, tracks, poster })` é puro, sem HTML/JS/decidir `<video>`; dimensões e
  duração das variantes derivam do probe + receita (não há segundo probe do derivado) e o
  relatório é sempre `ValidationReport::unverified("codecs e container de vídeo sem validador
  independente configurado")`.
- **Versão/licença verificadas:** `ffmpeg`/`ffprobe` 9.0.3 (pacote Fedora 45 `9.0.3-1.fc45`,
  licença reportada `GPLv3+`) e `bubblewrap` 0.13.1; encoders observados: `libsvtav1`,
  `libaom-av1`, `libopus`, `libx264`, `aac`. O FFmpeg é processo externo fixado pelo root via
  `ToolConfig` (caminho/versão/hash); o crate não redistribui binários. A licença efetiva do
  FFmpeg depende do build (o build GPLv3+ aqui inclui `libx264`); quem distribui precisa
  revisar licenças/obrigações (GPL/LGPL/BSD dos componentes) conforme o binário empacotado.
  `libaom-av1` permanece alternativa documentada, não selecionada.
- **Escopo:** HLS, DASH, DRM, GPU, preview/player, corte/edição e transcrição automática de
  vídeo não entram nesta receita; exigem ADR própria. Sem promessa de bit-exatidão entre
  versões de FFmpeg/encoders.

## Consequência

Fica fácil auditar um conjunto pequeno de argumentos fixos e reproduzir o pipeline offline
com scripts falsos; qualquer tentação de shell, rede, GPU, nome original no path ou fallback
implícito quebra teste. Fica proibido prometer vídeo validado independentemente sem validador
(permanece `Unverified`) e fica explícito que transcrição exige adapter/política própria. O
custo é depender de FFmpeg/ffprobe do host com os codecs certos, pagar encoding em software e
manter a licença do binário sob responsabilidade do composition root/deploy.

## Não provado

- Compatibilidade/qualidade perceptual em players reais, telas/zoom, legendas renderizadas e
  leitores de tela: `not_run`; o `VideoSet`/`VTT` é metadado/arquivo puro e o player é do
  consumidor.
- Validação independente de codecs/container (re-probe/decodificação do derivado): não existe
  nesta v1; `ValidationReport` é `Unverified`.
- Outros builds de FFmpeg (versões/codecs/patentes/licenças diferentes), containers/CI com
  ferramentas reais e fixtures maiores: apenas o smoke real local de 160×120/1 s foi
  executado; `libaom-av1` não foi usado em teste real; MP4 real só funciona com
  `libx264`/`aac` no binário.
- Transcrição de vídeo via `digest-ai-transcribe`, muxing de `WebVTT`, HLS/DASH/DRM, GPU,
  aceleração de hardware, legendas ASS/SRT e múltiplas faixas de áudio/legenda: fora de
  escopo/`not_run`.

## Gatilho de reavaliação

Build de FFmpeg sem `libsvtav1`/`libopus`/`libx264`/`aac` (ou troca de licença/pacote),
necessidade de transcrição de vídeo integrada, HLS/DASH/DRM, GPU/hardware, muxing de
legendas no container, limites/throughput que exijam segmentação ou worker dedicado, ou
validador independente que permita tirar `ValidationReport` de `Unverified`.
