# Evidência — `digest-image` (etapa 5.3)

- **Estado:** `pass` para orquestração com `ffprobe`/`ffmpeg` falsos no sandbox real e
  `pass` local para smoke com ferramentas reais; testes que dependem de ferramentas reais
  ficam `#[ignore]` no gate padrão.
- **Data:** 2026-12-22
- **Ambiente:** Linux x86_64, toolchain Rust 1.100, `bwrap` 0.13.1.

## Ferramentas locais usadas na evidência

| Ferramenta | Versão local | Licença do pacote | Observação |
|---|---|---|---|
| `ffmpeg` (`/usr/bin/ffmpeg`) | 9.0.3 | GPLv3+ (Fedora) | processo externo, não linkado; codecs `libaom-av1`, `libwebp`, `mjpeg`, muxer `avif` |
| `ffprobe` (`/usr/bin/ffprobe`) | 9.0.3 | GPLv3+ (Fedora) | `-version`, probe de raster |
| `libaom` | 3.15.3 | BSD-3-Clause | AVIF via `-c:v libaom-av1 -still-picture 1` |
| `libwebp` | 1.6.0 | Apache-2.0/BSD-3-Clause | WebP via `-c:v libwebp -quality` |
| `bubblewrap` (`/usr/bin/bwrap`) | 0.13.1 | LGPL-2.1-or-later | SHA-256 `b8167a9231854022ada406c4dcbb92ea2241d28bf08ceab3efcbce78e7beea95` |

## Comandos e resultados

1. Testes obrigatórios + extras falsos no sandbox real:

   ```sh
   cargo test --locked --features "digest-image,memory" --test digest_image --test digest_image_extra
   ```

   Resultado: `digest_image` **11 passed, 0 failed**; `digest_image_extra` **3 passed, 1
   ignored** (`image_real_ffmpeg_smoke`). Tempo local ~1 s.

2. Smoke com FFmpeg/ffprobe reais (fixture PNG 640×480 gerada por `testsrc`, receita com
   `quality_threshold_millis = 500`, formatos AVIF+WebP, larguras 360 e 640):

   ```sh
   cargo test --locked --features "digest-image,memory" --test digest_image_extra -- --ignored
   ```

   Resultado: **1 passed, 0 failed**; 4 derivados publicados (2 larguras × 2 formatos),
   AVIF via `libaom-av1` e WebP via `libwebp` dentro do `bwrap`. Tempo local ~6,5 s.

3. Lint dos alvos da slice:

   ```sh
   cargo clippy --locked --features "digest-image,memory" --lib --test digest_image --test digest_image_extra -- -D warnings
   ```

   Resultado: `pass`. O comando amplo
   `cargo clippy --locked --features "digest-image,memory" --all-targets -- -D warnings`
   não fecha neste checkout porque `tests/digest_pdf.rs` (outra slice, presente na árvore)
   recebe `missing_docs` no crate de teste; não é código de `digest-image`. O lint de
   `src/digest_image*.rs` e dos dois testes de imagem está limpo.

4. Comprimento de arquivos: `src/digest_image.rs` (342), `src/digest_image_pipeline.rs`
   (352), `src/digest_image_probe.rs` (176), `tests/digest_image.rs` (383),
   `tests/digest_image_extra.rs` (204), `tests/digest_image/support.rs` (279) — todos
   ≤ 500 linhas. O gate global ainda lista `src/digest_presentation.rs` (base/outra slice) e
   `tests/digest_pdf.rs`/`tests/digest_audio.rs` (outras slices), fora deste escopo.

## Cobertura provada pelos testes

- Preset `ImageRecipe::mobile_to_2k()` = `[360, 640, 1024, 1600, 2048]`, AVIF+WebP, 5 larguras
  por formato (10 variantes no pior caso), dimensões/bytes/relatórios.
- Sem upscale: origem 1000×500 emite só 360 e 640; origem 800×600 emite 4 variantes e 2048
  significa pixels reais; alturas escaladas 270/480.
- Qualidade: SSIM falso `0.95` → `value_millis = 950`, `threshold_millis = 900`, `approved =
  true`; limite 960 → `ValidationFailed` sem publicar.
- `ImageSet` é metadado puro; `Debug` da apresentação não contém `<`, `srcset`, `sizes`,
  `alt=`, `http`; `ValidationReport` fica `Unverified`.
- Fallback JPEG só com `jpeg_fallback = true` (variante `jpeg-360w`, extensão `jpg`, mídia
  `image/jpeg`); `Jpeg` em `formats` é `ConfigInvalid`.
- Metadata/orientação: argv contém `-map_metadata -1` e `-autorotate` quando pedidos; sem
  eles contém `-noautorotate` e não contém `-map_metadata`.
- Segurança: SVG, HTML e JS retornam `InputInvalid`; 4000×4000 com `max_pixels = 1_000_000`
  retorna `LimitExceeded`; PNG truncado (só assinatura) retorna `ToolFailed`/`LimitExceeded`;
  wrapper ausente retorna `SandboxUnavailable`.
- Publicação: paths `digest/<plan_fingerprint>/image/<variante>.<ext>`, sem nome original nem
  path absoluto em argv/conteúdo; derivados em `ObjectState::Quarantined` (outcome e `head`).
- Receita: validação de formatos vazios/duplicados/JPEG, largura 0/2049, qualidade 101,
  threshold 0, frames 0; normalização de ordem/dedup; plano respeita `max_outputs`.
- Sandbox/argv: scripts falsos recebem apenas nomes relativos fixos (`input.bin`,
  `<variante>.<ext>`, `ssim.log`) em cwd workspace; nome original nunca aparece.

## Não executado / limitações

- **EXIF/GPS real e orientação real de câmera:** não há fixture real com EXIF/GPS no teste
  padrão; a política é provada por argv (`-map_metadata -1`, `-autorotate`/`-noautorotate`) e
  o smoke real usa PNG sintético sem EXIF. Um fixture com EXIF real permanece `not_run`.
- **GIF/WebP animado real:** o parse de `nb_frames` e o limite `max_frames` existem, mas não
  há teste dedicado com animação real; a saída é sempre o primeiro frame (`-frames:v 1`).
- **Performance/overhead:** tempo de encode, CPU e memória em imagem fotográfica
  representativa não foram medidos (`not_run`, etapa 7/benchmarks).
- **Bytes de encoder:** não são golden; variam por versão de FFmpeg/libaom/libwebp. Golden é
  dimensão/formato/qualidade e fingerprint do plano.
- **Aprovação visual/AT:** SSIM é gate automático; revisão humana/visual continua necessária
  para declarar qualidade perceptual.
