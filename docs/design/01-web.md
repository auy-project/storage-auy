# storage-auy — uso na web: entrega, cache, mídia e segurança

**Status: rascunho.** adendo de desenho ao [`00-superficie.md`](00-superficie.md); não é `MODULE.md`,
contrato congelado nem autorização de implementação.
**Atualização 2026-12-22:** as lacunas do `router-auy` apontadas em §1 e §3 foram atendidas em
`router-auy 0.3.0` (ADR 0017). Consulte [`02-router-0.3.0.md`](02-router-0.3.0.md) para a
superfície atual; o texto abaixo preserva o diagnóstico original que motivou a mudança.
Fontes: código real do `router-auy` (`router-auy/crates/router-auy/src/`), as skills
`web-performance`, `web-security-review`, `http-uri`, `html-moderno` e `rust`, e os guias
`optimize-image-priority` e `lazy-load-video-and-audio` do `modern-web-guidance`.

## 0. Veredito

Já existe uma boa superfície de bytes e URL assinada; o que falta para a web é **separar três
fronteiras** que a paste-1 misturava em uma só:

1. **Capability URL** (`/_storage/{token}`): bearer de curta duração para API/JS/CLI, opaca,
   `no-store`, não aparece em HTML cacheável.
2. **Rota estável de recurso** (ex.: `/media/{id}/{variant}`, no root): o HTML conhece só esta
   URL; o root autoriza por requisição (`auth-auy`), consulta o `Storage` e entrega/redireciona.
   É ela que resolve TTL curto em `<img>`/`<video>`, renovação de signed URLs e cache de página.
3. **Entrega isolada**: o `router-auy` continua dono de `DetectedType`, `nosniff`, CSP sandbox,
   `Content-Disposition`, `ETag`/condicional, `Range`, cache e headers de segurança. O
   `storage-auy` não emite headers de usuário nem importa `router-auy`.

Sem essas separações, três problemas aparecem na primeira página real: `untrusted_file` exige
`Bytes` (bufferiza mídia inteira e calcula digest em memória — inviável para vídeo), HTML colado
com URL de 5 minutos quebra depois da TTL, e `Cache-Control: private, no-store` impede qualquer
cache de derivado público.

Prioridades: **P0** streaming de conteúdo não confiável no `router-auy`, rota estável do root e
política de `Origin`/CSRF para `PUT` capability; **P1** `Range`/condicional/HEAD equivalentes a
assets, orçamento de stream correto e perfis de cache; **P2** CDN/derivados públicos, replay/key
rotation e hardening de edge.

## 1. O que o `router-auy` realmente oferece (e onde há lacuna)

| Mecanismo real | Como usar no storage | Lacuna que precisa de decisão |
|---|---|---|
| `untrusted::serve_untrusted` / `untrusted_file` (`router-auy/crates/router-auy/src/untrusted.rs`) | Reutilizar `DetectedType` e a política fechada de headers | Recebem `Bytes` e calculam `Repr-Digest` sobre o vetor completo; não há variante de stream nem digest pré-computado |
| `HANDLER_CACHE` + `ResponsePolicy::apply` (`router-auy/crates/router-auy/src/policy/headers/response.rs`) | Rota de download com `handler_cache = true` deixa o handler controlar `Content-Type`, `Content-Length`, `ETag`, `Cache-Control`, `Repr-Digest` e CSP não-HTML | `baseline` faz `insert` de `Referrer-Policy: strict-origin-when-cross-origin`; handler não consegue trocar por `no-referrer`. CSP de `serve_untrusted` é preservado em imagem/PDF (só `text/html` recebe CSP da rota) |
| `SecurityHeaders::MODERN` (`router-auy/crates/router-auy/src/policy/headers.rs`) | HSTS, CORP, COOP e Permissions-Policy no app | CORP é fixo `same-origin`; `usercontent.<domínio>` que precisa ser embeddado pelo app exige `cross_origin(false)` ou header no edge |
| `origin_gate` (`router-auy/crates/router-auy/src/adapter/route.rs`) | Origem/CSRF antes do handler | Para método não seguro sem `Origin` e sem header CSRF, nega mesmo rota `auth = public`. `curl -X PUT` e clientes server-to-server não enviam `Origin`; um `PUT` de URL assinada precisa de política explícita de capability |
| `evaluate_conditional_asset` (`router-auy/crates/router-auy/src/policy/conditional.rs`) | Reusar a semântica de `If-Match`/`If-None-Match`/`If-Range` | É `pub(crate)` e acoplado a `Asset`; `evaluate_conditional` público depende de `ResponsePolicy`. Storage/root precisam de helper público para validador arbitrário |
| `serve_asset` (`router-auy/crates/router-auy/src/adapter/asset.rs`) | Referência de 200/206/304/416, `If-Range`, `HEAD`, `Repr-Digest` | Range é só para `Bytes` em memória; não há leitura range de stream/backends |
| `HEAD` derivado de `GET` (`router-auy/crates/router-auy/src/adapter/routes_build.rs`) | Declarar só `GET` e `PUT`; `HEAD` segue `GET` | O handler `GET` roda de novo para `HEAD`; branch por `ctx.method()` evita abrir stream no `head` |
| `Budget` e `PermitBody` (`router-auy/crates/router-auy/src/adapter/response.rs`) | Limites de bytes, eventos e concorrência | `Ctx::body_stream` (`router-auy/crates/router-auy/src/adapter/context.rs`) não é limitado por `DefaultBodyLimit`; `max_events` conta frames do **stream de resposta** e o default 1024 corta download grande; `timeout` não cobre o stream após o handler retornar |
| `OriginPolicy`/CORS (`router-auy/crates/router-auy/src/adapter/security.rs`) | `origins`, `cors_expose`, `Vary: Origin` automático, preflight | Preflight reflete `Access-Control-Request-Headers` quando a origem é permitida; usar allowlist mínima de origem e headers necessários |
| `CachePlan` (`router-auy/crates/router-auy/src/contract/cache.rs`) | Planos `PRIVATE`, `NO_STORE`, `public`, `versioned`, `asset` | Cache longo/imutável exige `AssetVersion`; não usar `handler_cache` para escrever `Cache-Control` longo por fora do gate |

## 2. Contrato HTTP recomendado

Endpoints no root (ou em crate de composição; o `storage-auy` continua sem `axum`):

| Operação | Rota | Auth | Efeito | Notas |
|---|---|---|---|---|
| Upload assinado | `PUT /_storage/:token` | capability (`auth = public`) | mutating | Handler valida token antes de I/O; corpo em stream |
| Download assinado | `GET /_storage/:token` | capability (`auth = public`) | read_only | `HEAD` derivado do `GET`; `HEAD_STATIC = false` |
| Recurso estável | `GET /media/:id/:variant` (root) | `auth = authenticated` ou público | read_only | Root decide por requisição; proxy ou redirect curto para assinado |
| Administração | `POST/DELETE` de promoção/remoção | `auth = authenticated` + CSRF + ledger | consequential quando aplicável | Nunca por claim `admin` em URL de cliente |

Esboço de declaração no root (o `PUT` depende da política de capability do item 3.1):

```rust
#[route(GET, "/_storage/:token", "storage.download",
        auth = public, effect = read_only,
        handler_cache = true, cache = no_store,
        origins = ["https://app.example"],
        cors_expose = ["etag", "content-range", "content-disposition", "repr-digest"],
        // max_events cobre os frames do response; 1024 do default corta mídia grande.
        budget = (1_048_576, 131_072, 32))]
#[derive(Deserialize)]
struct DownloadParams { token: String }

#[route(PUT, "/_storage/:token", "storage.upload",
        auth = public, effect = mutating,
        cache = no_store, timeout = 900,
        // body_bytes é teto do roteador; o limite real vem do token/StorageLimits.
        // Ctx::body_stream ainda precisa contar bytes no handler (ver §3.3).
        budget = (1_073_741_824, 1_024, 8))]
#[derive(Deserialize)]
struct UploadParams { token: String }
```

- Token só em segmento de path, base64url sem padding (`[A-Za-z0-9_-]`), tamanho máximo
  verificado **antes** do AEAD; rejeitar `%`, `/`, `.` e query livre. `GET`/`HEAD` por token de
  upload devolve `405` com `Allow: PUT`; `PUT` com token de leitura devolve `405` com
  `Allow: GET, HEAD`. A validação de op é do handler porque o mesmo path tem métodos diferentes.
- `OPTIONS` automático do router responde `204` com `Allow` completo; CORS só para origem
  declarada, nunca `*` com credenciais, sempre `Vary: Origin`. Token de capability não depende
  de cookie de sessão; a rota de emissão de URL é que exige auth/CSRF.
- `PUT` devolve `200 OK` (PUT é idempotente; `201` exigiria distinguir criação de substituição,
  sem ganho de segurança) com recibo JSON **sem** `ObjectPath` nem metadata interna (só `etag`,
  `size`, `state` e talvez `expires_at`); `ETag` também no header. Erros sempre
  `Cache-Control: no-store`; o envelope HTTP do router já remove `reproduce`/`hint`/path cru.
- `GET`/`HEAD` 200: headers abaixo. `206` acrescenta `Content-Range` e `Content-Length` do
  range; `304` devolve `ETag`/`Cache-Control`/`Repr-Digest` sem corpo; `416` devolve
  `Content-Range: bytes */<len>`; `412`, `403`, `404`, `405`, `409`, `413`, `415`, `429`, `425`
  seguem o envelope canônico do router, com `Retry-After` só quando a política declara.

| Header | 200 / 206 | 304 | Observação |
|---|---|---|---|
| `Content-Type` | `DetectedType::content_type()` | não repetir | Nunca vem do `Content-Type`/nome do upload; `charset=utf-8` em HTML/CSV/Markdown/VTT |
| `Content-Length` | total ou tamanho do range | não repetir | Exato; `HEAD` mantém o do `GET`; em `EncryptedBackend` é o tamanho **plaintext** autenticado (sem ele, não fingir `Content-Length`/range) |
| `Content-Range` | só em `206` (`bytes a-b/total`) | — | `416` usa `bytes */total` |
| `Accept-Ranges` | `bytes` | — | Requer `Capabilities::range` do backend |
| `ETag` | forte, `"..."` | mesmo | `If-Match` usa comparação forte; `If-None-Match` fraca |
| `Repr-Digest` | `sha-256=:<base64>:` do objeto completo | mesmo | Nunca digest do range; `Content-Digest` não entra |
| `Cache-Control` | `private, no-store` (privado) | mesmo | Público versionado só por pipeline próprio (§5) |
| `Content-Disposition` | `inline` mídia; `attachment` PDF/zip | não | Nome sanitizado pelo `router-auy`; nunca string do cliente |
| `X-Content-Type-Options` | `nosniff` | — | Baseline do router |
| `Content-Security-Policy` | `default-src 'none'; sandbox` | — | De `serve_untrusted`; preservado em não-HTML com `HANDLER_CACHE` |
| `Referrer-Policy` | `no-referrer` desejado | — | Hoje baseline do router força `strict-origin-when-cross-origin`; usar edge ou política por rota |
| `Cross-Origin-Resource-Policy` | `same-origin` default | — | `usercontent` cross-origin exige `same-site`/`cross-origin` no edge ou `cross_origin(false)` |

Regras de conteúdo: não aplicar `Content-Encoding` (Brotli/gzip) em imagem, vídeo, áudio, PDF ou
zip; compressão de texto é do edge/assets, não do endpoint de bytes de usuário. Por padrão não
fazer negociação por `Accept` (`Content-Type` é o detectado/variante em URL estável); se o root
optar por negociar AVIF/WebP/Opus por `Accept`, `Vary: Accept` é obrigatório e testado com cache.
`HEAD` não abre stream: chama `head`, verifica `Ready`, avalia condicionais e devolve os mesmos
headers/status sem corpo. `GET` de `Quarantined`/ausente responde `404` genérico (sem oráculo de
existência); promoção/remoção é rota administrativa. Headers de segurança (`nosniff`, CSP,
`Referrer-Policy`, CORP) são preservados em `200/206/304/416` e erros/redirects saem `no-store`.
HTML estático derivado (planilha/código/documento) tem CSP por classe testada em navegador:
`default-src 'none'`, `script-src 'none'`, `form-action 'none'`, `base-uri 'none'`,
`frame-ancestors 'none'`, `sandbox`; `style-src` usa hash/`'self'` conforme o CSS emitido,
nunca `'unsafe-inline'` por omissão; `title`/`lang`/alt/ordem de leitura vêm do conteúdo ou
marcam `unverified`. Não presumir que `sandbox` + `style-src 'self'` renderiza sem prova.

## 3. Lacunas que precisam de correção/ADR no ecossistema

### 3.1 `router-auy`: capability route para `PUT` sem `Origin`

O `origin_gate` atual nega `PUT`/`POST` sem `Origin` e sem header CSRF quando não há `Grant`
(`adapter/route.rs:203-244`). Isso bloqueia `curl`, CLIs e clientes server-to-server que usam
URL assinada; navegador mesmo-origem normalmente envia `Origin`, mas não é garantia de cliente
HTTP. Recomendação: adicionar uma política explícita e nomeada, por exemplo
`CsrfRoute::Capability("url assinada; bearer é autoridade")` (ou `RouteSpec::CAPABILITY`),
validada no boot: exige `auth = public`, allowlist de origem declarada, sem cookie de sessão;
`Origin` presente continua validado, `Sec-Fetch-Site: cross-site` sem allowlist continua negado,
e IP/rate-limit/limites continuam antes do handler. Alternativa mínima para não mexer no router
agora: exigir `Origin` até a decisão, mas isso degrada clientes fora do browser. Decisão precisa
de ADR no `router-auy` e teste de que CSRF/sessão não foram enfraquecidos.

### 3.2 `router-auy`: entrega de stream não confiável

Adicionar (ou expor) uma forma de resposta que aceite `Body`/stream, `DetectedType`, nome
sanitizado, `length` e `Repr-Digest` já calculado, mantendo exatamente os headers de
`serve_untrusted`. O root lê um prefixo (ex.: 512 B) do `BodyStream` para
`DetectedType::from_bytes`, encadeia o prefixo de volta ao restante e entrega o stream; nada é
bufferizado além do prefixo. O digest SHA-256 é calculado incrementalmente no `put` e persistido
em `ObjectInfo`; sem digest, `Repr-Digest` é omitido (nunca recalcular varrendo o arquivo a cada
`GET`/range). `serve_untrusted(Bytes)` continua para downloads pequenos e testes.

### 3.3 `router-auy`: helpers públicos de condicional/range e budget de stream

- Expor avaliação condicional para validador arbitrário (`Method + HeaderMap + ETag +
  last_modified -> Conditional`), reaproveitando `evaluate_conditional_asset`; `parse_range`/
  `RangeSpec` já são públicos, mas `apply_range` só fatia `Bytes`. Storage precisa de range em
  stream (`Storage::get` com `GetOptions`), não de cópia integral.
- `Budget.body_bytes`/`DefaultBodyLimit` não limitam `Ctx::body_stream` no código atual; o
  handler/decoder precisa contar bytes. `Budget.max_events` é aplicado por `PermitBody` no
  **response**; um download de 100 MiB em frames de 16 KiB dá ~6.400 eventos e morre no default
  1024. Decidir: (a) rota de mídia declara `budget.max_events` alto e `Content-Length`/range
  limita bytes, ou (b) router separa orçamento de bytes/eventos para request e response e aplica
  `Limited` ao `body_stream`. O timeout atual não cobre o consumo do stream depois do retorno do
  handler; para download, idle timeout deve ser do edge/backend.
- `HEAD` automático executa o handler `GET`; não declarar rota `HEAD` separada (o `mount_operation`
  já trata `GET`/`HEAD` como conflito) e usar `head_static = false` porque o token/estado precisam
  ser verificados por requisição.

### 3.4 `router-auy`: cache público dinâmico e headers de sandbox

- `CachePlan::asset`/`versioned` exigem `AssetVersion`; `HANDLER_CACHE` bypassa a política de
  cache. Não escrever `Cache-Control: public, max-age=31536000, immutable` à mão no handler: isso
  fura o gate de invalidação. Para derivado público de storage, ou o root o publica no manifesto
  `Asset` (hash do conteúdo na URL) ou o `router-auy` ganha uma forma de `CachePlan::versioned`
  com `AssetVersion` derivado de digest de storage. Enquanto não houver, mantenha o endpoint de
  storage `private, no-store`.
- `SecurityHeaders::MODERN` fixa CORP `same-origin` e baseline de referrer; se o root usar
  `usercontent.<domínio>`, o edge precisa de CORP `same-site`/`cross-origin` e
  `Referrer-Policy: no-referrer` para `/_storage/*` e para o host de mídia, ou o router precisa de
  override de política por host/rota. Não remover `nosniff`/CSP sandbox para “deixar o vídeo
  funcionar”.

## 4. Upload em stream, limites e integridade

Fluxo do handler `PUT`:

1. Decodificar AEAD e validar `op = Put`, `exp`, `max_size`, `expected_size`/`expected_digest`
   opcionais e path; nada de I/O antes disso. Rejeitar `Content-Length` acima do teto com `413`
   antes de consumir corpo; com `Expect: 100-continue`, não iniciar o corpo até a validação.
2. Avaliar `If-Match`/`If-None-Match` (precondição de escrita) antes de ler o corpo; `412` sem
   consumir payload.
3. Ler `ctx.body_stream()` contando bytes; abortar ao ultrapassar `min(token.max_size,
   StorageLimits.max_object_size)` com `TooLarge`; calcular SHA-256 incremental; alimentar
   `Storage::put` (staging atômico). Cancelamento, erro de leitura ou `Drop` usa `DropGuard`/
   limpeza para remover o objeto parcial; nunca deixar arquivo temporário publicável.
4. Conferir tamanho/digest esperados (se declarados no token) no fim do stream; divergência
   apaga o staging e devolve `storage.integrity_mismatch` (`400`, não retryable). Responder recibo
   seguro; `state = Quarantined`.
5. TTL do token é verificado no início do request; upload longo não é interrompido por expirar no
   meio (documentar), mas o handler tem `timeout` e limite de concorrência. Upload URL é bearer
   reutilizável até expirar: para overwrite, usar `If-None-Match: *` ou path imutável; se houver
   requisito de uso único, claim `jti` + registro de replay (ADR; ver §7).

Upload por formulário (fallback progressivo): `html-auy` `Form::upload` + feature `multipart` do
router + `FromMultipart` que itera `field.chunk()` e chama `Storage::put` sem bufferizar; rota
com `auth = authenticated`, CSRF e `effect = mutating`. `accept` do `<input type=file>` é dica de
UX; o limite e a detecção continuam no servidor. Upload assinado via `fetch`/`XHR` não precisa de
multipart; `File`/`Blob` pode ir como corpo `PUT`, com `AbortController` para cancelamento.

## 5. Range, condicional, cache e CDN

**Leitura:** token válido → `head` → exigir `Ready`; avaliar condicionais antes de abrir stream;
`Range` de uma faixa apenas (multi-faixa ignorada → 200 completo, como o asset do router);
`If-Range` divergente → 200 completo; faixa inválida/fora → `416` + `Content-Range: bytes
*/len`. `Content-Range`/`Content-Length` exatos; `Repr-Digest` é sempre do objeto inteiro.
`HEAD` usa `head` (sem abrir `BodyStream`). Backend declara `Capabilities::range`; sem suporte,
`UnsupportedCapability` em vez de fingir 206.

**Perfis de cache:**

| Conteúdo | URL | `Cache-Control` | Validador | Onde |
|---|---|---|---|---|
| Upload/download privado | `/_storage/{token}` | `private, no-store` | `ETag`, `Repr-Digest` | Origem; sem CDN |
| Recurso privado estável | `/media/{id}` (root) | `private, no-store` | `ETag` | Origem; auth por requisição |
| Derivado público aprovado | `/media/{id}/{hash}` ou `/assets/...` | `public, max-age=31536000, immutable` | `AssetVersion`/`ETag`/`Repr-Digest` | CDN/edge, URL versionada |
| Público mutável | `/media/{id}` | `public, max-age=60` (máx. 1 dia) | `ETag` revalidação | Origem/CDN com purge |

- Nunca cachear resposta assinada; `no-store` preserva a expiração da capability. Para vídeo,
  `no-store` significa que cada faixa vai à origem; é o custo de manter TTL/revogação — se o
  produto aceitar cache no browser, modelar explicitamente e não confundir com pública.
- Conteúdo público imutável precisa de **URL com hash** e plano de purge/takedown no edge: cache
  imutável não sabe que um objeto foi removido. Conteúdo privado nunca entra em cache
  compartilhado.
- **Compressão:** nunca comprimir mídia/binário de usuário (quebra range e não reduz tamanho);
  Brotli/gzip só para assets de texto (CSS/JS/HTML) no Caddy/router, com `Vary: Accept-Encoding`.
  HTTP/2/3 no edge melhora multiplexação de ranges/seek; `Accept-Ranges` e `Content-Length`
  precisam estar corretos para o player.
- **Core Web Vitals:** a entrega de mídia afeta LCP (imagem hero), CLS (dimensões ausentes) e
  INP (player/JS); medir em campo (75º percentil: LCP ≤ 2,5 s, INP ≤ 200 ms, CLS ≤ 0,1) e usar
  `width`/`height`, formatos AVIF/WebP/JPEG, `srcset`/`sizes`, `loading="lazy"` só abaixo da
  dobra e `fetchpriority="high"` no candidato a LCP (no máximo 1–2; nunca junto com lazy).

## 6. HTML, mídia e rotas estáveis

O HTML não deve carregar URL assinada de curta duração: use `/media/{id}/{variant}` (root) e
deixe o root decidir entre proxy autenticado, redirect 302/307 para URL assinada ou CDN pública.
Assim a página pode ser cacheada, o player não quebra quando a TTL vence no meio do vídeo e a
revogação é verificada por requisição. URL assinada fica para API, JS de upload e clientes que
sabem renovar.

```html
<!-- stable route: dimensões para CLS, prioridade para LCP, lazy só abaixo da dobra -->
<picture>
  <source type="image/avif" srcset="/media/42/hero-640.avif 640w, /media/42/hero-1280.avif 1280w"
          sizes="(max-width: 600px) 100vw, 1280px">
  <img src="/media/42/hero-640.jpg" alt="Foto do perfil"
       srcset="/media/42/hero-640.jpg 640w, /media/42/hero-1280.jpg 1280w"
       sizes="(max-width: 600px) 100vw, 1280px"
       width="1280" height="720" fetchpriority="high" decoding="async">
</picture>
```

- LCP vai sem `loading="lazy"` e com `fetchpriority="high"`; imagens abaixo da dobra usam só
  `loading="lazy"` (sem `fetchpriority="low"`); imagens acima da dobra mas ocultas (carrossel,
  mega menu) podem usar `fetchpriority="low"` + `loading="lazy"`.
- Vídeo abaixo da dobra: `controls`, `width`, `height`, `poster`, `preload="none"` ou
  `metadata`, `<source type="video/webm">`/`video/mp4` e `<track kind="captions">`; `loading="lazy"`
  em `<video>`/`<audio>` é melhoria progressiva (suportada em Chrome/Edge 150; Firefox/Safari
  ignoram e caem em `preload`), então não dependa dela para o fallback. `<audio loading="lazy">`
  exige `controls`. Autoplay só mudo/curto e com respeito a `prefers-reduced-motion`; não use o
  evento `load` da janela para detectar lazy media.
- Download: `<a href="/media/{id}" rel="noreferrer noopener">`; `download` do HTML é dica, o
  header `Content-Disposition` do servidor é a autoridade. Nunca usar `data:`/`blob:` para
  conteúdo de usuário persistente; preview local com `URL.createObjectURL` deve chamar
  `URL.revokeObjectURL` ao concluir/cancelar. `innerHTML` com metadados/nome de arquivo do
  usuário é proibido; texto vai por escape do template.
- Upload: `<form method="post" action="/media" enctype="multipart/form-data">` com
  `html-auy` (ou `fetch(PUT)` na URL assinada emitida por rota autenticada); `<input type="file"
  accept=...>` é dica; feedback de progresso/erro em região viva acessível e foco previsível.
  `Content-Disposition`/filename continuam sanitizados no servidor; nunca usar nome original
  como `ObjectPath`.
- Acessibilidade: `alt` obrigatório (vazio só decorativo), legendas/transcrição para vídeo/áudio,
  controles nativos, contraste e teclado; não esconder estado só em cor/ícone.

## 7. Segurança e privacidade na camada web

| Ameaça | Defesa concreta |
|---|---|
| Vazamento de token em log/Referer/histórico | Token AEAD em path, TTL curto, `Cache-Control: no-store`, `Referrer-Policy: no-referrer` no endpoint/edge, logs de acesso redigidos para `/_storage/*`, `UploadUrl`/`DownloadUrl` com `Debug` redigido, rota estável em vez de signed URL no HTML |
| Replay de upload URL | TTL curto + `If-None-Match`/path imutável; opcional `jti` + registro de uso único (ADR; não fingir stateless) |
| CSRF/CORS | Emissão de URL exige auth+CSRF no router; endpoint capability não usa cookie como autoridade; CORS só allowlist explícita, sem `*` com credenciais, `Vary: Origin` |
| XSS/polyglot/malware | Tipo detectado nos bytes pelo `router-auy`; allowlist fechada sem HTML/SVG/JS inline; `nosniff`, CSP `default-src 'none'; sandbox`, `Content-Disposition` explícita; PDF/zip sempre attachment; AV/worker antes de `promote` |
| HTML derivado (planilha/código/documento) | Sanitização server-side por allowlist (sem `innerHTML`/parse duplicado), CSS estático sem recurso remoto; CSP `default-src 'none'; script-src 'none'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'; sandbox` testada em navegador, `style-src` por hash/`'self'`; Sanitizer API nativa não é defesa única |
| Quebra de isolamento de origem | Conteúdo de usuário em `usercontent.<domínio>` sem cookie de sessão; CSP sandbox mesmo no domínio isolado; CORP/CORS coerentes; nenhum arquivo servido do diretório de storage pelo edge |
| Path traversal/symlink/execução | `ObjectPath` validado; raiz local fora do webroot, sem execução, staging atômico, proteção contra symlink (`openat`/capabilidade ou canonicalização estrita), permissões mínimas; bucket S3/RustFS privado com credencial de menor privilégio |
| Escalada de privilégio | Sem claim `admin` em token de cliente; scanner lê quarentena pela porta interna `Storage::get`; `promote`/`delete` são rotas administrativas autenticadas e com ETag observado |
| DoS | `max_size` streaming + `Content-Length` cedo, limite de metadata/path/token, `max_concurrent`, rate limit por IP/operação, timeout de upload e idle de download no edge/backend, limpeza de staging/órfãos, quota de disco |
| Oráculo de existência/erro | Token inválido/expirado/op errada antes de I/O com resposta genérica; quarentena/ausente responde 404; envelope HTTP sem `reproduce`, `hint`, path ou token; `Error` de I/O não carrega path (só `source`); contexto lógico/auditoria fica no root com redação |
| Segredo/chave | Chave AEAD e credenciais vêm do root; `kid`/rotação com janela de aceitação; AAD inclui versão/ambiente; `Debug` redigido; sem segredo em URL, golden ou log |

Privacidade: token não contém nome/PII; metadados de usuário minimizados; EXIF/re-encoding no
worker de mídia, não no storage; retenção e exclusão incluem variantes e caches/CDN (purge);
logs sem tokens. `Clear-Site-Data` no logout é do app, não do endpoint de arquivo.

## 8. Rust e estrutura de implementação

- Núcleo sem I/O e sem `axum`: `commons-auy`, `bytes`, `futures-core`, `thiserror`, `sha2`
  (digest forte/`expected_digest`; RustCrypto, sem AEAD) (e `pin-project-lite` só se o stream
  wrapper exigir; medir antes); `http`/`http-body` não entram no contrato nem no núcleo. Features
  aditivas `memory`, `disk`, `s3` e `links` (codec AEAD concreto), todas opt-in (`default = []`);
  as extensões opcionais de digestão/at-rest (`digest-*`/`encrypt-at-rest`) ficam em
  [`05-digestao-e-otimizacao-de-assets.md`](05-digestao-e-otimizacao-de-assets.md), também off
  por padrão e sem alterar o contrato. Esta crate não expõe handler/router HTTP — `router-auy`/
  root declaram as rotas e usam `Storage`/`StorageUrls`. `--no-default-features` tem que compilar
  e testar o contrato.
- Contrato compartilhado: `commons-auy = "0.1.1"` nas features padrão; `operation`, `diagnostic`
  e `telemetry` no storage, `agent`/`cache`/`semantic`/`telemetry_otel` somente no adaptador/root;
  `otlp` nunca é habilitado na biblioteca. Toda função pública e interna com regra/I/O segue a
  instrumentação de [`04-padroes-e-commons.md`](04-padroes-e-commons.md). A costura `TokenCodec`
  é pública (terceira costura `fake|swap`, ADR no mesmo diff); o codec concreto fica atrás de
  `links` e recebe a chave/RNG do root.
- Portas com `BoxFuture`/streams boxed, como o `router-auy`, para `dyn StorageBackend`; estado
  `Send + Sync`; nenhum lock atravessando `.await`; canais limitados/backpressure; `Bytes` e
  `Arc` para cópia barata; `spawn_blocking`/pool bloqueante limitado para disco quando necessário.
- `unsafe` proibido (`#![forbid(unsafe_code)]`), sem `unwrap`/`expect`/`panic`/indexação/cast no
  código de biblioteca; aritmética checada; erros com `source`; `#[non_exhaustive]`; tipos
  `ByteRange`, `Sha256`, `ContentLength`, `Etag`, `UploadUrl`/`DownloadUrl` para tornar estados
  inválidos irrepresentáveis; `std::mem::DropGuard` (Rust 1.100, MSRV declarada por ADR) para
  cleanup de staging em erro/cancelamento; `StorageLimits`/`UrlPolicy` sem `Default`.
- Testes nomeados por comportamento: range 206/416/If-Range, 304/412, HEAD sem corpo, token
  inválido/expirado antes de I/O, stream acima de `max_size` sem objeto parcial, cancelamento,
  op trocada, CORS preflight/expose, `--no-default-features`; provas de compilação (UI) para
  tipos/opções explícitas; manter arquivos ≤ 500 linhas.

## 9. Edge, observabilidade e operação

Instrumentação de função, allowlist de campos, relógio e uso do `commons-auy` neste crate estão
em [`04-padroes-e-commons.md`](04-padroes-e-commons.md); o storage emite spans, nunca instala
subscriber.

Caddy/edge: HTTPS obrigatório, HSTS de 2 anos com `includeSubDomains`/preload só após testar
subdomínios; HTTP/2 e HTTP/3; `Referrer-Policy: no-referrer` para `/_storage/*` enquanto o
baseline do router não permitir override; `Cache-Control` do origin não sobrescrito salvo regra
explícita para assets públicos versionados; compressão só de texto; limites de corpo, timeouts
e rate limits como primeira barreira; nenhum `file_server` apontando para a raiz de storage;
`usercontent.<domínio>` isolado com CORP/CSP corretas. Logs de acesso devem redigir ou omitir o
path de `/_storage/{token}`; spans de storage não capturam URI/token; auditoria de
upload/promote/delete/scan fica em `log-auy`/`db-auy` com fato e redação. Medir campo (RUM) e,
se útil, `Server-Timing`; não logar token nem `ObjectPath` de usuário em erro público.

## 10. Ajustes propostos à superfície acordada (`00`)

Estes ajustes são adendos para habilitar a web; não reabrem `Target`/`LocalStorage`/`commit`:

| Item | Ajuste | Motivo |
|---|---|---|
| `ObjectInfo` | `digest: Option<Sha256>` (e `etag` forte) | `Repr-Digest` sem reler o objeto; ETag forte para `If-Range`/`If-Match` |
| `Storage::get` | `get(path, GetOptions { range: Option<ByteRange> })`; `GetOptions::full()` explícito | Seek de vídeo/download retomável sem copiar do início; sem `Default` silencioso |
| `PutOptions` | `precondition: WritePrecondition` (`Unconditional`/`CreateOnly`/`Match`), `expected_size`, `expected_digest` | Precondição HTTP/CAS e integridade do upload; sem flags contraditórias |
| URLs | `UploadUrl`/`DownloadUrl` distintos e opacos, sem `From`/`Deref` entre si; `UploadOptions` sem `Match` | Impede usar token de upload como GET/HEAD; substituição publicada só no root |
| `UrlPolicy` | TTL separado para upload/download, teto e base HTTPS validada; `UrlPolicyParts` nomeada, `UrlPolicy` privada, sem `Default` | Upload longo vs link curto; evita URL livre, TTL trocado e default implícito |
| Limites/opções | `StorageLimits`, `GetOptions`, `ListLimit`, `Ttl`, `PublicBaseUrl`, `PutOptions`, `UploadOptions`, `ListOptions`, `Capabilities` sem `Default`; construtores validados explícitos | Limite finito e escolha consciente no boot; caminho sem fallback de ambiente |
| `Capabilities` | `range`, `digest`, `conditional_write` explícitos em literal nomeado; `conditional_write` cobre `WritePrecondition` não `Unconditional`, `UploadPrecondition` e `promote` observado | Backend sem recurso responde `UnsupportedCapability`, nunca ignora precondição |
| Root | rota estável `/media/{id}/{variant}` + auth por requisição + proxy/redirect | HTML cacheável, TTL e revogação corretos |

## 11. Decisões abertas e próximos passos

1. **Router:** atendido em `router-auy 0.3.0` — `CsrfRoute::Capability`, `Untrusted`/
   `serve_untrusted_stream`, helpers condicionais/range, `BodyStream` com teto de bytes e política
   de rota `referrer_policy`/`corp`/`cors_allow_headers` (ADR 0017; ver
   [`02-router-0.3.0.md`](02-router-0.3.0.md)). Permanece do lado do root/storage o restante dos
   itens 2–4.
2. **Root:** confirmar rota estável de mídia (quem autoriza/consulta DB, redirect 302/307 vs
   proxy), host `usercontent`, CORP/referrer no edge e redação de log do Caddy.
3. **Produto:** caminho público imutável/CDN (hash, purge, takedown), tipos de arquivo fora da
   allowlist (hoje `415`; fallback `application/octet-stream` attachment exigiria ADR contra o
   invariante de conteúdo ativo), single-use upload/replay e rotação de chave.
4. **Testes de aceite da web:** `PUT` com e sem `Origin` conforme política; `GET`/`HEAD`/`Range`/
   `If-Range`/`304`/`412`; upload oversize/cancelado sem parcial; download em stream sem buffer;
   `HEAD` sem abrir backend; CORS expose; token ausente de logs; `--no-default-features`.
