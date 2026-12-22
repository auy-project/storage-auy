---
name: storage-auy
description: >
  Use storage-auy for quarantined object storage with observed-ETag promotion and opaque
  AEAD capability URLs in Rust. Covers limits, backends (memory/disk/S3), redaction and tests.
  Load when writing, reviewing or operating storage-auy code.
category: rust
version: "0.3.0"
tags: [rust, storage, quarantine, signed-url, s3, disk]
license: "MIT OR Apache-2.0"
---

# storage-auy — uso correto

`MODULE.md` é o contrato; `USAGE.md`/`llms*.txt` são derivados; esta skill nunca é normativa.
O sinal é `./tools/verify.sh`.

## Regras que não podem ser quebradas

- Todo `put` nasce `Quarantined`; `promote` exige o ETag observado e é a única transição para
  `Ready`. Quarentena nunca é servível por URL de cliente.
- Sem `Default`/`from_env` em limites, políticas, opções, `Capabilities` ou configuração de
  backend. `ObjectPath` só nasce de `parse`; `UrlPolicy` só nasce de `UrlPolicyParts`.
- URLs são tokens AEAD opacos (`links`): operação, path, expiração, tamanho e metadata ficam
  vinculados; erro/`Debug` redigem token, path, metadata, endpoint e credencial.
- Backends declaram `Capabilities` honestas. Sem `conditional_write`, precondições e `promote`
  respondem `UnsupportedCapability`. S3 v1: `range=true, digest=false, conditional_write=false`;
  `put` exige `expected_size` e não bufferiza o objeto.
- `Storage` não conhece HTTP, router, scanner, fila ou protocolo agêntico; headers/entrega/cache
  pertencem ao root/`router-auy`.
- Disco confinado: `rustix` `openat`+`NOFOLLOW`, arquivo hash-flat em `quarantine/`/`ready/`,
  staging com `DropGuard`, commit por `renameat` sob lock `fs2`; nunca `unsafe`.
- Toda operação nomeada emite `auy_trace!`/`auy_trace_result!` (ou `traced_sync!`/`traced_async!`/
  `traced_value_sync!` quando o corpo tem `?`/`return`; ADR 0020) com módulo `"storage"` e alvo
  `public`/`internal`; sem argumentos, sem subscriber na biblioteca; 189 ops no gate estrutural.

## Fluxo

1. Root constrói `StorageLimits`, backend (`MemoryBackend`, `DiskBackend::open`,
   `S3Backend::connect`) e `Storage::new(Arc<dyn StorageBackend>, limits)`.
2. Upload: `storage.put(path, Body, PutOptions)` → `Quarantined`; scanner/política do root decide;
   `storage.promote(&path, &observed_etag)` → `Ready`.
3. Transferência remota: `StorageUrls::new(storage, clock, codec, policy)` emite
   `UploadUrl`/`DownloadUrl`; `verify_*` valida antes do I/O; root chama `Storage` e responde.
4. Erros: `Error` tem `code`/`exit_code`/`retryable`/`reproduce`/`hint`; envelope HTTP é do root.

## Digestão, at-rest e exportação

- Features opcionais (`default = []`): `digest` + receitas, `encrypt-at-rest` e
  `digest-password-export`; nenhuma altera a semântica do núcleo.
- Todo derivado nasce em quarentena via `Storage::put`/CAS com path server-generated; depois do
  scan, o root chama `DigestWorker::promote_outputs(&outcome)`, que promove `Quarantined` por ETag,
  reconfere `Ready` por `head` (ETag/tamanho/digest) e propaga `digest.output_conflict` sem apagar
  derivados já promovidos (ADR 0018).
- Ferramentas externas rodam em sandbox fail-closed (wrapper/binário com SHA-256 e versão
  conferidos, `env_clear`, argv fixo, rede negada, timeout/kill de grupo); `DigestOutcome.presentation`
  é dado puro e `Unverified`/`ValidationFailed` nunca viram conforme.
- `PresentationMetadata` expõe só allowlist por tipo: `source_format` (`ImageSourceFormat`,
  `TableSourceFormat`, `DocumentSourceFormat`), `metadata_handling` (`MetadataHandling`) e
  `pdf_profile`; nunca metadado cru (EXIF/XMP/GPS, DocInfo/XMP, nomes internos). PDF é
  `not_controlled`; conversão externa com strip pedido é `best_effort` (ADR 0019).
- `PdfRecipe::max_pages` conta `/Type/Page` tolerando whitespace, ignora `/Pages`/lookalikes e
  falha fechado com `LimitExceeded` quando a saída não tem contagem observável (ADR 0017).
- `encrypt-at-rest` é independente do digest; senha ZIP é opaca e não substitui at-rest.

## Não fazer

- Não adicionar defaults, fallback de ambiente, segunda identidade (`FileId`) ou estado paralelo.
- Não declarar capability sem teste; não prometer S3 condicional/promoção sem prova em RustFS.
- Não logar path/token/credential/stderr de ferramenta; não colocar HTML/protobuf/MCP no crate.

