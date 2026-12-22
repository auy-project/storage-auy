# 0008 — Imagem via `ffmpeg`/`ffprobe` fixos no sandbox, SSIM e sem upscale

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C2–C3 / L2 / E1

## Gatilho

A etapa 5.3 (`digest-image`) precisa gerar AVIF/WebP e fallback JPEG explícito a partir de
raster allowlist, com larguras nomeadas até 2048 px, sem upscale, metadata removida por
política explícita, limite de pixels/frames e relatório de qualidade por variante. O crate não
pode embutir decoders/encoders pesados nem aceitar HTML/SVG/JS como imagem.

## Pedido

Design 05 §3.1 e 12 §5.3: `ImageRecipe` explícito (sem `Default`, sem `from_env`), formatos
`[Avif, WebP]` com `jpeg_fallback` opcional/explícito, larguras `360,640,1024,1600,2048`
(preset `ImageRecipe::mobile_to_2k()`), qualidade por formato, `strip_metadata`,
`normalize_orientation`, métrica de qualidade com limite/aprovação, saída em quarentena e path
server-generated; rejeitar SVG/HTML/JS; truncada/bomba sem crash.

## População afetada

Composition root/operadores configuram wrapper de sandbox e ferramentas `ffprobe`/`ffmpeg`
com caminho absoluto, versão esperada, SHA-256 e timeout. Consumidores recebem apenas
`PresentationMetadata::Image(ImageSet)` e montam `<picture>`/`srcset`/`sizes` no root/template.
Quem não tem `ffmpeg` com `libaom-av1`/`libwebp` não habilita a feature; não há fallback
silencioso.

## Oráculo

`derived`: testes de integração `tests/digest_image.rs` (orquestração com ferramentas falsas
no sandbox real), `tests/digest_image_extra.rs` (validação/limites/sandbox/smoke real ignorado)
e `docs/evidence/image.md`. SSIM medido pela ferramenta configurada é gate objetivo, não prova
de aprovação visual humana.

## Contraexemplo

`image_never_upscales`, `image_2048_means_pixels_and_small_source_emits_fewer_variants`,
`image_quality_report_has_metric_threshold_and_approval`, `image_rejects_svg_html_js`,
`image_rejects_over_pixel_limit_and_truncated`, `image_output_paths_are_server_generated` e
`image_put_derivatives_are_quarantined` falham se upscale, allowlist, limite de pixels, gate de
qualidade, path server-generated ou quarentena forem removidos/afrouxados. Nome original em
argv ou metadata/HTML no `ImageSet` quebra os testes de argv/metadados.

## Alternativa real

Crates Rust de imagem (`image`/`ravif`/`webp`) evitam processo externo, mas embutem decoders e
encoders, aumentam superfície de ataque e binário, e não cobrem vídeo/áudio que já usam
FFmpeg/ffprobe. ImageMagick é outra opção, porém traz mais formatos/delegates e um modelo de
configuração maior para restringir. Chamar FFmpeg/ffprobe como processo externo, com argv fixo
e hash/versão verificados, mantém o encoder fora do processo e reutiliza a mesma política de
sandbox das demais receitas de mídia; o custo é depender de um build externo e de seus codecs.

## Escolha

- **Ferramentas e versão local:** papéis `ffprobe` e `ffmpeg` no `DigestConfig`; versão
  conferida em stdout de `-version` e SHA-256 do binário verificado a cada execução, além do
  SHA-256 do wrapper. Build local de referência: FFmpeg/ffprobe 9.0.3 (licença do pacote
  Fedora `GPLv3+`, processo externo não linkado), `libaom 3.15.3` (`BSD-3-Clause`),
  `libwebp 1.6.0` (`Apache-2.0`/`BSD-3-Clause`), bubblewrap 0.13.1 (`LGPL-2.1-or-later`).
- **Sandbox fail-closed:** `bubblewrap` com `--unshare-all`, `--die-with-parent`,
  `--new-session`, `--cap-drop ALL`, binds somente-leitura de sistema, `extra_ro_binds`,
  `--dev /dev`, `--proc /proc`, `--tmpfs /tmp` antes do bind do workspace, cwd no workspace,
  rede negada, ambiente limpo (`PATH=/usr/bin:/bin`, `HOME`/`TMPDIR` no workspace), stdin nulo,
  stdout limitado a 64 KiB, stderr nunca exposto, timeout com kill de grupo.
- **Receita explícita:** `ImageRecipe::try_new(ImageRecipeInput)` valida e normaliza:
  formatos não vazios, subconjunto de `Avif`/`WebP` em ordem canônica, `Jpeg` só via
  `jpeg_fallback: bool`; larguras `1..=2048`, ordenadas e deduplicadas; qualidades
  `avif_quality`/`webp_quality`/`jpeg_quality` em `0..=100`; `quality_threshold_millis` em
  `1..=1000`; `max_pixels` em `1..=1_000_000_000`; `max_frames` em `1..=1000`;
  `strip_metadata` e `normalize_orientation` booleanos explícitos. Sem `Default`, sem
  `from_env`. Preset nomeado `ImageRecipe::mobile_to_2k()`: `[Avif, WebP]`, larguras
  `[360, 640, 1024, 1600, 2048]`, sem fallback JPEG, qualidades `50/75/82`, SSIM mínimo `900‰`,
  `max_pixels = 24_000_000`, `max_frames = 1`, metadata removida e orientação normalizada.
- **Plano determinístico:** pior caso = larguras × formatos efetivos (com `jpeg` só se
  `jpeg_fallback`), sujeito a `limits.max_outputs`; variantes `avif-<w>w`/`webp-<w>w`/
  `jpeg-<w>w`, extensões `avif`/`webp`/`jpg`, mídias `image/avif`, `image/webp`, `image/jpeg`.
  O fingerprint da receita inclui todos os campos; o fingerprint do plano entra no path.
- **Allowlist raster e limites:** primeiros 32 bytes são magic PNG (`\x89PNG\r\n\x1a\n`), JPEG
  (`FF D8 FF`), GIF (`GIF87a`/`GIF89a`), WebP (`RIFF....WEBP`) ou AVIF (`ftyp` com marca
  `avif`/`avis`); SVG/HTML/JS e outros formatos retornam `InputInvalid` antes de chamar
  ferramenta. `ffprobe` confirma dimensões, `codec_name` (`png`/`apng`, `mjpeg`, `webp`, `gif`,
  `av1`/`avif`), rotação e `nb_frames`; `width*height > max_pixels` ou frames acima de
  `max_frames` retornam `LimitExceeded`; imagem truncada/decodificação falha retorna
  `ToolFailed`/`LimitExceeded`.
- **Sem upscale:** só são emitidas larguras `<=` largura da origem (após orientação, se
  normalizada); origem menor que todas as larguras pedidas retorna `UnsupportedInput`. O
  número de saídas pode ser menor que o pior caso do plano.
- **Argv fixo do `ffmpeg`:**
  `-nostdin -hide_banner -loglevel error -y`, `-autorotate` se `normalize_orientation` senão
  `-noautorotate`, `-i input.bin`, `-map_metadata -1` se `strip_metadata`, `-vf
  scale=<W>:<H>:flags=lanczos` (altura arredondada pela proporção da origem, sem crop),
  `-frames:v 1`, e codec:
  - AVIF: `-c:v libaom-av1 -still-picture 1 -crf <0..63> -b:v 0 -f avif`
    (`crf = round((100 - qualidade) * 63 / 100)`);
  - WebP: `-c:v libwebp -quality <0..100>`;
  - JPEG: `-c:v mjpeg -q:v <2..31>`
    (`q:v = 31 - round(qualidade * 29 / 100)`).
  A saída recebe nome fixo interno (`<variante>.<ext>`); `input.bin` e nomes relativos são os
  únicos caminhos passados. Nome/path original nunca entra em argv, workspace ou metadata.
- **Qualidade:** segunda execução fixa do `ffmpeg` compara a variante decodificada com a origem
  escalada (`[1:v]scale=W:H:flags=lanczos[ref];[0:v][ref]ssim=stats_file=ssim.log[out]`,
  `-f null -`), com a mesma política de orientação. O log fixo `ssim.log` é lido e convertido de
  `All:` para milésimos; `QualityReport { variant, metric: Ssim, value_millis, threshold_millis,
  approved }`; `value_millis < threshold_millis` retorna `ValidationFailed` sem publicar
  derivados. `ValidationReport::unverified(...)` registra que não há validador visual
  independente.
- **Apresentação e publicação:** `PresentationMetadata::Image(ImageSet { source_width,
  source_height, variants, quality_reports })` é metadado puro (sem HTML/srcset/sizes); cada
  `ImageVariant` tem dimensões reais, formato, bytes e SHA-256. O worker publica em quarentena
  via CAS no path server-generated `digest/<plan_fingerprint>/image/<variante>.<ext>`.
- **Segurança de conteúdo:** o worker nunca renderiza/avalia HTML/SVG; só bytes raster passam.
  EXIF/GPS são removidos com `-map_metadata -1` quando pedido (preset remove); orientação é
  explícita (`-autorotate`/`-noautorotate`); origem nunca é sobrescrita.

## Consequência

Novo formato, codec ou argumento exige alterar receita, plano, argv e este ADR; mudanças de
versão/args do FFmpeg mudam bytes (golden é de dimensões/formato/qualidade, não de bytes).
Composition root precisa fornecer wrapper e ferramentas fixadas; sem elas o job falha
fechado (`SandboxUnavailable`/`ToolVersionMismatch`). O gate de SSIM pode rejeitar o job; o
plano é de pior caso e pode gerar menos variantes para origens pequenas. Gate:
`cargo test --locked --features "digest-image,memory" --test digest_image`,
`cargo clippy --locked --features "digest-image,memory" --lib --test digest_image --test
digest_image_extra -- -D warnings` e `docs/evidence/image.md`.

## Não provado

SSIM é proxy perceptual e não garante aprovação visual/AT humana; o smoke real cobre um PNG
sintético (`testsrc`), não EXIF/GPS nem orientação real de câmera; bytes variam entre versões
de encoder/codecs; um teste dedicado com GIF/WebP animado real não foi executado (o limite de
`nb_frames` é implementado no parse do `ffprobe`, e a saída é sempre o primeiro frame); custo
de CPU/memória e tempo de encode não foram medidos; licenças de builds de FFmpeg diferentes do
Fedora local podem mudar.

## Gatilho de reavaliação

Mudança de versão/opções do FFmpeg, nova família de codec (ex.: JPEG XL), falha de
qualidade em fixture representativa, necessidade de largura > 2048 px, limite de
pixels/frames mais rígido, troca do wrapper de sandbox ou advisory de segurança em
FFmpeg/libaom/libwebp.
