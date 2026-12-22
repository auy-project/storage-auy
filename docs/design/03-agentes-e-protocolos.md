# storage-auy — agentes, protocolos e superfície operável por máquina

**Status: rascunho.** adendo de desenho a [`00-superficie.md`](00-superficie.md); não é `MODULE.md`,
contrato congelado nem autorização de implementação.
**Fontes:** [`00-superficie.md`](00-superficie.md), [`01-web.md`](01-web.md),
[`02-router-0.3.0.md`](02-router-0.3.0.md), `_NOTES/FRAMEWORK/docs/design/04-ecossistema.md`,
`05-desempenho-e-resiliencia.md`, `06-webmcp-e-mcp.md` e
`07-integracao-ia-profunda.md`; `commons-auy` (`agent`, `operation`, `diagnostic`, `telemetry`).
**Relacionado:** [`04-padroes-e-commons.md`](04-padroes-e-commons.md).

## 0. Veredito

**Não abrir MCP, A2A, WebMCP ou AG-UI dentro do `storage-auy`.** A frente agêntica que cabe na
biblioteca é a de **primitivos operáveis por máquina**, não a de protocolo, registro de
ferramentas ou identidade:

- capability URL opaca, vinculada a operação, expiração, limite e escopo;
- quarentena explícita (`Quarantined` → `Ready`) com `promote(path, etag)` e fencing;
- metadados determinísticos (`ObjectInfo`, ETag, tamanho, digest opcional, estado);
- streaming com teto, range, condicional e leitura sem bufferizar;
- erros estruturados e redigidos, sem token, path absoluto ou credencial.

O protocolo, o registro de operações, a delegação, a confirmação humana e a projeção de tool
pertencem ao composition root ou a um adaptador separado. Isso mantém uma única verdade: o
`storage-auy` conhece bytes e capabilities; MCP/A2A/WebMCP/AG-UI apenas projetam operações
registradas no root.

**A2A não é uma frente planejada em `_NOTES/FRAMEWORK/`.** Os documentos do framework tratam de
MCP, WebMCP, AG-UI, AP2/UCP e integração por operações; se A2A entrar depois, entra como mais um
adaptador no root, com ADR, sem contaminar o contrato do storage.

## 1. Fronteira: primitivo no storage, protocolo no adaptador

| Camada | Onde fica | Responsabilidade |
|---|---|---|
| Primitivo de bytes | `storage-auy` | `ObjectPath`, `ObjectInfo`, `ObjectState`, `Storage`, `StorageBackend`, `StorageUrls`, quarentena, `promote`, streaming, limites, erro |
| Operações e projeção | root / registry de operações | nomear `media.request_upload`, `media.get_status`, `media.request_download`, `media.delete`; derivar descritor e tool |
| Protocolo agêntico | adaptador no root (`mcp-auy`/`rmcp`, WebMCP, AG-UI; A2A só com ADR) | JSON-RPC/HTTP, tool schema, resource links, stream de eventos, autenticação do agente |
| Identidade e autorização | `auth-auy` + root | quem pede, o que pode, tenant, quota, delegação, revogação |
| Confirmação e efeito | root + `ConfirmationLedger` | `dry-run`, diff nomeado, decisão humana, registro do efeito |
| Scanner e mídia | root / worker | chamar `Storage::quarantine`/`get`, decidir, chamar `promote`/`delete`; pipeline de mídia |
| Entrega HTTP | `router-auy` + root | `DetectedType`, headers de segurança, `Content-Disposition`, `Range`, cache e rota estável |

O storage não importa `agent`, `router`, `auth`, `db`, `log` nem SDK de protocolo. Quando um
tipo do `commons-auy` for útil na fronteira, ele é consumido pelo adaptador/root; o contrato do
storage não vira um segundo registro de ferramentas.

## 2. Primitivos que o storage deve preparar

### 2.1 Identidade e recibo

`ObjectPath` é a chave **do servidor**, nunca um campo escolhido pelo modelo. O adaptador aceita
uma intenção do agente e o root resolve namespace, tenant e path. Para devolver uma referência
estável ao agente, o root usa o id opaco do próprio root (por exemplo, `MediaId` da rota
`/media/{id}` ou registro em `db-auy`) e o traduz para `ObjectPath`; o storage não cria um
segundo `FileId` (decisão de [`00-superficie.md`](00-superficie.md)).

O recibo de upload deve ser pequeno, seguro e útil para o agente:

```text
{ state, etag, size, digest?, media_type?, expires_at? }
```

`ObjectPath`, nome original, metadata interna e credenciais ficam fora do recibo público. O
estado exibido é o estado do storage (`Quarantined`/`Ready`); o veredito do scanner e o motivo de
rejeição ficam no root (`db-auy`/`log-auy`).

### 2.2 Capability URL

`StorageUrls` emite `UploadUrl`/`DownloadUrl` opacos e distintos, com AEAD (claims seladas por `TokenCodec`):

- claims mínimas: `v`, `op`, `p` (path interno), `exp`, `max_size` e allowlist opcional de
  `media_type`;
- recomenda-se prever `kid`/`aud` para rotação e audiência entre serviços, `expected_size`/
  `expected_digest` para integridade e `jti` apenas quando houver requisito real de uso único
  com ledger (ADR);
- `PUT` só aceita claim de upload; `GET`/`HEAD` só aceitam claim de leitura e apenas de objeto
  `Ready`;
- `download_url` só é emitida depois de `head` confirmar `Ready`, e o handler recheca no
  momento da leitura;
- não existe claim `admin` em token de cliente; `promote`/`delete` são rotas/portas
  autenticadas do servidor.

O token é bearer: `Debug` redigido, nunca em log, span, erro público, HTML cacheável ou
`Referer`. O path do endpoint `/_storage/{token}` é redigido no edge/root.

### 2.3 Quarentena e veredito

O storage só conhece `Quarantined` e `Ready`. Todo `put` termina em quarentena; o scanner lê a
quarentena pela porta confiável `Storage::get` em stream, decide fora do storage e chama
`promote(&path, &etag)` ou `delete(&path)`. O agent do usuário **não** recebe essas operações.

Um endpoint de status para o agente (`media.get_status`) combina o `head` do storage com o
registro do worker/root; não existe `ScanVerdict` no contrato do storage. O agente pode observar
`Quarantined`, `Ready` ou ausência, mas não alterar o estado.

### 2.4 Operações que o root pode projetar

Os nomes abaixo são ilustrativos do root, não uma API do `storage-auy`:

| Operação do root | Primitivo do storage | Retorno ao agente |
|---|---|---|
| `media.request_upload` | `StorageUrls::upload_url` + `UploadOptions` | `{ upload_url, method, allowed_headers, max_size, expires_at, reference }` |
| `media.get_status` | `Storage::head` + registro do root/worker | `{ state, etag?, size?, ready, rejection? }` sem bytes |
| `media.request_download` | `Storage::head` (exige `Ready`) + `download_url` ou rota estável | `{ url }`/`{ stable_route }`; nunca `ObjectPath` |
| `media.delete` | `Storage::delete` | efeito consequente: `dry-run` + confirmação humana; não é tool livre |
| `media.promote` | `Storage::promote(path, etag)` | operação do worker/scanner, fora da superfície do modelo |

O modelo não recebe `ObjectPath`, bucket, backend, URL livre, header livre, credencial,
`list_bucket`, `promote`, `scan_verdict` ou `delete_any`. Listagens são paginadas e decididas
pelo root; o storage limita `ListOptions` (prefixo, cursor, `limit`).

### 2.5 Digestão opcional na fronteira

As extensões de [`05-digestao-e-otimizacao-de-assets.md`](05-digestao-e-otimizacao-de-assets.md)
continuam sendo primitivos do root/worker, não tools livres do storage:

- `DigestWorker::plan` é consulta pura/read-only: recebe `DigestJob` fechado e devolve plano
  versionado, sem ler bytes nem escolher ferramenta/provider;
- `DigestWorker::execute` é **consequente** (CPU, disco, rede/IA): root autoriza por operação,
  aplica quota/concorrência/lease/retry/auditoria e pode exigir confirmação humana para provider
  pago, rede ou trabalho expensivo; o agente nunca escolhe binário, argumento, URL, provider ou
  `ObjectPath`;
- o resultado é derivado normal (`Quarantined` → scanner → `promote` observado), com metadados de
  apresentação puros; HTML/`srcset`/`<video>`/tabela são montados pelo root/template, não pelo
  storage nem pelo protocolo de tool;
- se root/worker virarem processos separados, o schema protobuf (se usado) fica na fronteira do
  root, versionado, com `oneof`/`reserved`, `bytes` para digests, limites de mensagem/recursão e
  sem path/nome/PII/segredo; o contrato do storage não importa protobuf.

## 3. O que fica fora do storage

- **MCP:** servidor/adaptação via `rmcp` no root; tool descriptors derivados do registry de
  operações; resources apontam para rota estável/URL curta, não carregam bytes em base64.
- **WebMCP:** atributos e formulários vivem em `html-auy`/`router-auy`; o storage não emite
  markup nem atributo de agente.
- **AG-UI:** stream de eventos no root, usando o vocabulário fechado de
  `commons_auy::agent` (`AgentStreamEvent`, `AgentToolState`, `ConfirmationDecision`,
  `ConfirmationId`) quando aplicável.
- **A2A:** não há suporte planejado no framework hoje. Se for adicionado, o `AgentCard`, `Task`
  e `Artifact` são tipos do adaptador; um artefato referencia um objeto/capability do storage,
  não copia bytes para o protocolo.
- **Autorização, delegação e HITL:** `auth-auy`/root; `ConfirmationDecision` é dado, não
  autorização; toda ação consequente (`delete`, publicação, alteração de permissão) exige
  `dry-run` com diff nomeado e confirmação humana.
- **Entrega e política de conteúdo:** `router-auy` é dono de `DetectedType`, `nosniff`, CSP
  sandbox, `Content-Disposition`, `ETag`/condicional/`Range`, cache e headers. O `media_type`
  declarado no upload é dica, nunca autoridade.
- **Scanner, mídia e observabilidade de negócio:** worker de antivírus, transcodificação, EXIF,
  retenção, quotas por tenant, rate limit, `log-auy`/`db-auy` e purge/CDN.
- **Schema de processo/fila:** protobuf (se root/worker forem separados) fica no root/adaptador,
  nunca no núcleo do storage; MCP/WebMCP/AG-UI/A2A só projetam operações fechadas do root.

## 4. Segurança

| Ameaça | Defesa concreta |
|---|---|
| Modelo escolhe path, bucket, URL ou header | Operação fechada no root; path resolvido pelo servidor; `ObjectPath` não é parâmetro de tool; sem URL/credencial livre |
| Prompt injection em nome, metadata ou conteúdo | Tudo que vem do arquivo/agente é dado não confiável; nunca vira instrução, tool nova, path ou autorização; `router-auy` detecta tipo e escapa/entrega |
| Vazamento de token em log, prompt, `Referer` ou histórico | Token AEAD opaco, TTL curto, `no-store`, `no-referrer`; log/edge redigem `/_storage/*`; `UploadUrl`/`DownloadUrl` com `Debug` redigido; nunca em HTML cacheável |
| Replay de upload | `If-None-Match: *`/path imutável; TTL curto; `jti` + ledger só com requisito e ADR; `promote` já usa ETag observado |
| Malware, polyglot ou XSS | Todo upload `Quarantined`; scanner antes de `promote`; allowlist de tipo detectado; `nosniff`; CSP `default-src 'none'; sandbox`; PDF/zip em `attachment`; nenhum arquivo servido do diretório de storage |
| Escalada por capability | Sem claim `admin`; leitura de quarentena só por `Storage::get` interno; `promote`/`delete` administrativos e autenticados; `download_url` só para `Ready` |
| Path traversal/symlink | `ObjectPath` validado e segmentado; raiz local fora do webroot; sem `..`, barra absoluta ou controle; backend com staging atômico e proteção contra symlink |
| Exaustão/DoS | `max_size` streaming, `Content-Length` e preflight antes do corpo, limites de path/metadata/lista/token, `max_concurrent`, timeout e backpressure; root aplica rate limit/quota |
| Cross-tenant/confused deputy | Namespace e tenant vêm da identidade/root, nunca do modelo; capability emitida só após autorização por requisição; `ObjectPath` não é oráculo de existência |
| Atribuição e auditoria | Root registra ator, operação, referência, ETag, tamanho, digest e resultado do scanner em `log-auy`/`db-auy`, sem token/PII; agente não reescreve o histórico |
| Confirmação falsa | `ConfirmationDecision` não autoriza; efeito consequente exige `dry-run` + confirmação humana + ledger; storage apenas executa a transição autorizada |
| Digestão/IA abusiva | `execute` exige autorização/quota/lease do root; provider/rede/ferramenta só por config do root; confirmação para custo/rede; plano read-only não lê bytes; sem tool livre de binário/URL/argumento |

A resposta pública segue o padrão do root: token inválido/expirado/op errada falha antes de I/O;
quarentena/ausente responde 404 genérico sem oráculo; o envelope HTTP não expõe `reproduce`,
`hint`, path absoluto, token ou mensagem de backend.

## 5. Performance

Para IA, o ganho principal é **não passar bytes pelo modelo nem pelo protocolo de tool**:

1. A tool devolve `{upload_url, expires_at, ...}` ou `{download_url}`/rota estável; o agente
   faz `PUT`/`GET`/`Range` diretamente no HTTP, sem base64/JSON-RPC de conteúdo.
2. `status`/`head` usam metadados; `GET`/`Range` abrem `BodyStream` uma vez; `HEAD` não abre
   stream.
3. Digest SHA-256 é calculado no upload e persistido apenas quando observado; nunca é
   recalculado lendo o objeto a cada request/range.
4. Scanner roda fora do request de upload; `put` responde `Quarantined` cedo e o status é
   consultado por operação separada.
5. Listas e quarentena são paginadas com cursor, limite e filtro no servidor; nenhuma listagem
   ilimitada chega ao modelo.
6. O adaptador/root aplica orçamento de bytes, concorrência e timeout; o storage aplica
   `StorageLimits` e `max_size` do token sem copiar o stream inteiro.
7. Se houver upload direto para S3/RustFS no futuro, ele é capability/adapter posterior com
   observação/commit e ADR; o contrato atual não depende do provedor nem de multipart resumível.

## 6. Vocabulário compartilhado

- `commons_auy::operation::OperationId`: o adaptador/root nomeia a operação
  `media.request_upload` etc.; o storage usa nomes `storage.<op>` nos spans, validados contra
  `OperationId` por teste.
- `commons_auy::agent`: usado no adaptador que renderiza/transmite o estado (`ToolId` derivado
  do registro de operações, `AgentToolState`, `AgentStreamEvent`, `ConfirmationId`/
  `ConfirmationDecision`). O storage não importa esse namespace.
- `commons_auy::diagnostic`: o envelope de erro é projetado no adapter/root a partir do erro do
  storage; campos são redigidos antes da primeira projeção.
- `commons_auy::cache`: a URL assinada é `NoStore`; o storage não emite `Cache-Control`; a
  política final é do `router-auy`/root.
- `commons_auy::telemetry`: instrumenta as funções do storage e do adaptador; nenhum subscriber,
  exporter ou campo livre é adicionado pelo storage.

Detalhes de instrumentação, allowlist, erros e uso de cada namespace estão em
[`04-padroes-e-commons.md`](04-padroes-e-commons.md).

## 7. Aceite e próximo passo

Quando o storage for implementado, a frente agêntica deve provar, sem depender de protocolo:

1. `request_upload` não devolve `ObjectPath`, bucket, backend nem credencial; o path vem do
   servidor.
2. Token de upload não serve para `GET`/`HEAD`; token de leitura não lê `Quarantined`; token
   expirado/op errada falha antes de I/O.
3. Agente não consegue chamar `promote`/`delete` como tool livre; `delete` consequente exige
   confirmação humana e o ledger é do root.
4. `get_status` não lê bytes; `request_download` só emite URL/rota para `Ready`; `Range`/`HEAD`
   não bufferizam.
5. Listagem é paginada e limitada; nenhum caminho aceita `url`, `bucket`, `path` ou header livre
   do modelo.
6. Spans, erros e logs não contêm token, signed URL, path de usuário, body ou metadata.
7. Um adapter MCP simulado só expõe operações fechadas e um resource link; não há segundo
   registro de ferramentas nem tipo de protocolo no `storage-auy`.
8. Com `digest` ligado, `plan` não lê bytes, `execute` é autorizado, com quota e auditado no root,
   o agente não escolhe provider/binário/argumento/`ObjectPath` e o derivado continua passando
   por quarentena/`promote`; proto (se houver processo separado) fica só na fronteira do root.

O próximo passo de desenho é fechar [`04-padroes-e-commons.md`](04-padroes-e-commons.md) no
`MODULE.md` do storage (invariantes, seams, nomes de operação e gates) antes de escrever código.
