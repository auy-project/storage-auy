# storage-auy — capacidades do `router-auy 0.3.0`

**Status: rascunho.** Referência de integração derivada do código do `router-auy` 0.3.0 em
2026-12-22; não é `MODULE.md` do storage nem autorização de implementação. A autoridade do
router está em `router-auy/MODULE.md`, na ADR 0017
(`router-auy/docs/adr/0017-superficie-para-storage-e-capabilities.md`) e no guia
`router-auy/docs/usage/storage.md`, no repositório e na tag `v0.3.0` do router; os caminhos são
citação de versão fixada, não link para fora deste repositório.

O `router-auy 0.3.0` fecha as lacunas de entrega web levantadas em
[`01-web.md`](01-web.md). O router continua sem conhecer disco, S3, assinatura de URL, quarentena
ou antivírus; o `storage` e o composition root continuam donos dessas decisões.

## 1. Lacunas anteriores e superfície atual

| Lacuna em `0.2.x` | Superfície em `0.3.0` | Uso no storage/root |
|---|---|---|
| `PUT` de URL assinada negado sem `Origin` e sem CSRF | `CsrfRoute::Capability("motivo")`, macro `csrf = capability("motivo")` | Rota de upload `auth = public`, `effect = mutating`, sem cookie de sessão; token/assinatura/expiração/replay validados no handler/porta de storage |
| `Referrer-Policy` e `CORP` só globais | `referrer_policy = ...` e `corp = ...` por rota (`ReferrerPolicy`, `CrossOriginResourcePolicy`) | `no_referrer` em URL assinada; `cross_origin` só no host/handler de conteúdo que precisa ser embutido |
| Preflight CORS refletia headers pedidos | `OriginPolicy::with_allowed_headers(...)` e `cors_allow_headers = [...]` | Declarar só os headers usados pelo cliente (ex.: `content-type`, `range`); header fora da allowlist deixa o preflight sem grant |
| Stream não confiável só com `Bytes` | `Untrusted` (`headers`, `apply_headers`, `response`) e `serve_untrusted_stream(...)` | Entregar stream do storage com tipo detectado, nome sanitizado, `Content-Length` e `Repr-Digest` já calculados no upload |
| Condicional acoplado a `Asset`/`ResponsePolicy` | `evaluate_conditional_representation`, `evaluate_range`, `ByteRange`, `RangeDecision`, `unsatisfiable_content_range` | Avaliar `412`/`304`/`206`/`416` usando `ETag`/metadata do storage, sem reimplementar HTTP |
| `Ctx::body_stream()` sem teto de bytes | Cada frame conta contra `BUDGET.body_bytes`; excesso devolve `RouteError::BodyTooLarge`/`413` e encerra o stream | Upload em stream com `budget = (bytes, events, concurrent)`; `DefaultBodyLimit` continua antes dos extractors |
| Cache longo só por `AssetVersion` calculado no router | `AssetVersion::from_digest(&sha256)`, `asset::versioned_cache(version, uri)` e `asset::ASSET_CACHE` | Reutilizar o SHA-256 do upload para URLs content-addressed; sem `?v=` igual não há cache imutável |
| Erro de rota com `HANDLER_CACHE` podia herdar cache | Erro/redirect com `HANDLER_CACHE` sai com `Cache-Control: no-store` | Upload/download rejeitado, em quarentena ou com erro não herda cache público |

## 2. Rota de upload por capability

```rust
use router_auy::prelude::*;
use serde::Deserialize;

#[route(
    PUT,
    "/_storage/:token",
    "storage.upload",
    handler = upload,
    auth = public,
    effect = mutating,
    csrf = capability("URL assinada de upload"),
    origins = ["https://app.example"],
    cors_allow_headers = ["content-type"],
    referrer_policy = no_referrer,
    corp = cross_origin,
    budget = (1_073_807_360, 1_024, 8)
)]
#[derive(Deserialize)]
struct UploadParams {
    token: String,
}
```

Contrato de boot e de request:

- `Capability` exige motivo não vazio, `auth = public` e nenhum cookie de sessão; `auth =
  authenticated` com `csrf = capability(...)` falha no `finish()`.
- `Origin` é opcional quando o cliente não é navegador (CLI, servidor, SDK). Se `Origin` vier,
  precisa estar em `origins`; sem `Origin`, a capability no path continua sendo a autoridade
  avaliada pelo handler/storage.
- O handler valida assinatura AEAD, operação, path/escopo, expiração, `max_size` e replay antes de
  qualquer I/O; o router não valida a capability nem deve ganhar uma porta de storage.
- `effect = mutating` não exige `ConfirmationLedger`; promoção/remoção administrativas continuam
  rotas autenticadas com CSRF e, quando consequentes, com ledger.
- `Ctx::body_stream()` é a entrada de bytes; o contador do handler não substitui o teto do router,
  e `BUDGET.body_bytes` deve ser compatível com o maior `max_size` permitido.

## 3. Download, range e digest

Para um objeto cuja existência e estado `Ready` o storage já confirmou:

```rust
use router_auy::policy::{
    Conditional, RangeDecision, evaluate_conditional_representation, evaluate_range,
};

match evaluate_conditional_representation(
    ctx.method(),
    ctx.headers(),
    meta.etag(),
    meta.last_modified(),
) {
    Conditional::NotModified => return Ok(not_modified_response(&meta)),
    Conditional::PreconditionFailed => return Err(RouteError::PreconditionFailed),
    Conditional::Proceed => {}
}

match evaluate_range(ctx.headers(), meta.etag(), meta.length()) {
    RangeDecision::Unsatisfiable => return Ok(range_not_satisfiable(&meta)),
    RangeDecision::Partial(range) => {
        // range.start()/range.end() são inclusivos; abra só esse intervalo no backend.
        let _ = (range.start(), range.end(), range.byte_len());
    }
    RangeDecision::Full => {}
}
```

O `meta` acima é o DTO do root/adaptador, composto de `ObjectInfo` (`etag`, `size`, `digest`,
`last_modified`) mais campos do domínio de mídia (nome original, magic bytes, digest HTTP). O
`Storage` não conhece `length()`, `repr_digest_header` nem headers de resposta; ele fornece
`ObjectInfo` e, quando aplicável, `GetOptions`; o root projeta o DTO.

Regras preservadas:

- `evaluate_conditional_representation` só deve ser usado quando a existência é conhecida;
  `If-None-Match: *` pode decidir `304`/`412`. Para existência ainda desconhecida,
  `evaluate_conditional` não inventa `304`.
- `evaluate_range` responde uma única faixa; multi-faixa e `If-Range` divergente devolvem `200`
  completo; faixa fora do tamanho devolve `416` com `unsatisfiable_content_range(total)`.
- `ETag` forte é o da representação completa; `Repr-Digest` também é o da representação completa
  em `206`/`304`/`416`, nunca o digest dos bytes de um range.
- O helper não abre stream nem lê disco: o storage escolhe `read_range`/`read_stream`; sem
  suporte a range, responda `UnsupportedCapability`, não finja `206`.
- `HEAD` não abre stream: o handler ramifica por `ctx.method()` e usa `head`/metadata.

## 4. Conteúdo de usuário em stream

```rust
use router_auy::untrusted::{DetectedType, Untrusted, serve_untrusted_stream};

let detected = DetectedType::from_bytes(&meta.magic_bytes)
    .ok_or(RouteError::UnsupportedMediaType)?;

let response = serve_untrusted_stream(
    storage.read_stream(&meta.path).await?,
    detected,
    Some(&meta.original_name),
    Some(meta.length()),
    meta.repr_digest_header.as_ref(),
);
```

- `DetectedType::from_bytes` reconhece só a allowlist fechada: PNG, JPEG, WebP, AVIF, GIF, MP4,
  WebM, MP3, OGG, PDF e ZIP; HTML, SVG e JavaScript não têm variante. O tipo nunca vem do nome nem
  do `Content-Type` do upload.
- `Untrusted` aplica os headers fixos (`nosniff`, CSP `default-src 'none'; sandbox`,
  `Content-Disposition` explícita, `private, no-store`, tipo detectado) e aceita `length` e
  `repr_digest` opcionais já calculados no upload. `serve_untrusted_stream` responde `200` sem
  bufferizar; para `206`/`304`/`416`, monte a resposta e use `headers()`/`apply_headers()`.
- Sem digest observado no upload, omita `Repr-Digest`; não releia o objeto inteiro para calculá-lo
  por request. O antivírus continua decidindo antes de `promote`; o router não modela quarentena
  nem estado de aprovação.

## 5. Cache, CORS e headers

- URL content-addressed: `AssetVersion::from_digest(&sha256)` produz o prefixo de 12 hexadecimais;
  `asset::versioned_cache(version, uri)` só libera `asset::ASSET_CACHE` quando `?v=` casa. Sem
  hash na URL, use revalidação/`private, no-store`, nunca `public, max-age=31536000, immutable`.
- `HANDLER_CACHE` deixa o handler decidir `ETag`, `Cache-Control`, `Content-Type` e
  `Content-Length`; em erro/redirect o adaptador força `Cache-Control: no-store`.
- `cors_allow_headers` é allowlist: preflight só recebe grant quando origem, método e **todos** os
  headers pedidos estão declarados; `Vary` cobre `Origin` e os `Access-Control-Request-*`.
- `referrer_policy = no_referrer` e `corp = ...` da rota valem para sucesso e erro e vencem o
  handler; `SecurityHeaders::cross_origin_resource_policy`/`cross_origin_opener_policy` controlam
  o default global.

## 6. O que continua fora do router

- Emissão e validação de URL assinada, AEAD, TTL, replay e rotação de chave.
- Porta `Storage`, quarentena, `promote`, antivírus/worker, metadados e leitura de disco/S3.
- Rota estável `/media/{id}/{variant}` e autorização por requisição do root.
- Compressão/normalização de mídia de usuário e pipeline de derivados/CDN.
- Qualquer `security.*`, projeção `a11y` paralela ou caminho que aceite URL/path livre do request.

## 7. Testes de aceite para o storage

1. `PUT` por capability com e sem `Origin`; origem fora da allowlist negada; cookie de sessão não
   influencia a rota.
2. Upload em stream acima de `budget.body_bytes` devolve `413`, encerra o stream e não publica
   objeto parcial.
3. `GET`/`HEAD`/`Range`/`If-Range`/`304`/`412`/`416` usam os helpers do router e preservam
   `ETag`/`Repr-Digest` da representação completa.
4. Download em stream grande não bufferiza e não recalcula digest por request.
5. Preflight com header fora de `cors_allow_headers` não recebe grant; erro com `HANDLER_CACHE`
   sai `no-store`.
6. HTML/SVG/JS e tipo fora da allowlist devolvem `415`/`UnsupportedMediaType`; nome do cliente
   não escolhe extensão nem disposição.
