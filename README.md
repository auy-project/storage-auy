# storage-auy

Armazenamento de arquivos do ecossistema AUY: quarentena obrigatória, promoção observada por
ETag, URLs assinadas opacas e backends injetados (memória, disco confinado e S3/RustFS opcional).
Extensões opcionais de digestão/otimização de assets, criptografia em repouso e exportação com
senha ficam atrás de features desligadas por padrão.

**Estado:** versão 0.3.0; etapas 0–5 implementadas e verificadas localmente. Contrato:
[`MODULE.md`](MODULE.md). Uso detalhado: [`USAGE.md`](USAGE.md). Evidência e `not_run`:
[`docs/evidence/`](docs/evidence/).

## Começar por

- [`docs/README.md`](docs/README.md) — mapa de autoridade e leitura.
- [`docs/design/00-superficie.md`](docs/design/00-superficie.md) — superfície, estados e erros.
- [`docs/adr/README.md`](docs/adr/README.md) — decisões de toolchain, tokens, disco, S3, portas e
  etapa 5 (digestão/at-rest/exportação).
- [`docs/usage/README.md`](docs/usage/README.md) — índice de uso e limitações.

## Exemplo mínimo

```rust
use std::sync::Arc;
use storage_auy::{MemoryBackend, Storage, StorageBackend};

// `limits` é construído com `StorageLimits::new(StorageLimitsInput { .. })?;`
let backend: Arc<dyn StorageBackend> = Arc::new(MemoryBackend::new());
let storage = Storage::new(backend, limits);
let caps = storage.capabilities();
```
Executável: `cargo run --example minimal --features memory`.

## Features

Nenhuma feature é default; `cargo test --no-default-features` permanece suportado.

| Grupo | Features |
|---|---|
| Núcleo/entrega | `memory`, `links` (AEAD/rotação de token), `disk` (disco confinado), `s3` (S3/RustFS) |
| Digestão (base) | `digest` (worker, sandbox fail-closed, plano/outcome) |
| Receitas | `digest-image`, `digest-audio`, `digest-ai-transcribe`, `digest-pdf`, `digest-sheets`, `digest-video`, `digest-docs`, `digest-zip`, `digest-code` |
| Proteção/exportação | `encrypt-at-rest`, `digest-password-export` |

Ferramentas externas (`ffmpeg`/`ffprobe`, Ghostscript, LibreOffice, validadores) são configuradas
pelo root com hash/versão conferidos e rodam em sandbox fail-closed; nada roda no request. A
biblioteca nunca embute HTML/JS de página no storage: `DigestOutcome.presentation` é dado puro.

## Verificação

```sh
./tools/verify.sh
```

O relatório de gates, incluindo `not_run` (S3/RustFS sem serviço, validador PDF/UA real, provedor
de transcrição real, revisão manual de navegador/AT, CLI MAIA) e o benchmark de overhead
([`docs/evidence/overhead.md`](docs/evidence/overhead.md)), fica em
[`docs/evidence/`](docs/evidence/). A versão 0.3.0 é publicada pelo owner/CI a partir da tag
`v0.3.0` após `cargo package` e `cargo publish --dry-run --locked`; `0.1.0` e `0.2.0` já estão no
crates.io.
