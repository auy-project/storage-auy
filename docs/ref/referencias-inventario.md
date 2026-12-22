# storage-auy — primeira leitura das referências

**Status: rascunho.** inventário de mecanismos para iniciar o desenho; não é contrato, `MODULE.md` nem ADR.
Corpus pinado em [`referencias-corpus.md`](referencias-corpus.md); clones em `_ref/` (fora do git).
Contrato de citação: `_ref/<sistema>/<arquivo>:linha` para fato pontual; caminho apenas quando o
fato é do arquivo inteiro. Nada abaixo foi copiado de código de referência.

## 0. Recorte do problema

O módulo precisa cobrir cinco eixos:

1. armazenar bytes em **disco local** ou **S3 compatível** (AWS, MinIO, RustFS);
2. emitir **URL assinada** para leitura/escrita direta quando o backend suporta, e uma forma
   equivalente quando é disco local;
3. ter **URL ofuscada** — não enumerável e sem expor o nome/layout do arquivo do usuário;
4. permitir que um **scanner de antivírus** leia os bytes e emita veredito de aprovação ou
   rejeição, com quarentena até a aprovação;
5. continuar sendo um módulo auy: contrato sem I/O, portas injetadas, erro com `code/message/
   reproduce`, determinismo (relógio injetado), sem `unwrap`/`panic`.

O desenho existente em `_NOTES/docs/design/06-arquivos-de-usuario.md` já distribui donos:
`db-auy` guarda fatos (hash, tipo, tamanho, estado), `auth-auy` decide quem pode enviar/baixar,
um worker de mídia faz a varredura e `router-auy` entrega com headers fechados. O `storage-auy`
não deve virar scanner nem banco de estados: deve oferecer a **porta de armazenamento** com
operação de quarentena/promoção e o contrato de veredito que a composição conecta. Essa fronteira
é ponto de decisão da fase de desenho (§6).

## 1. Armazenamento local + S3 atrás de um contrato

### O que as referências fazem

- `object_store` define um trait único com `put_opts`, `put_multipart_opts`, `get_opts` e
  promete atomicidade visível: nenhum cliente observa objeto parcialmente escrito
  (`_ref/arrow-rs-object-store/src/lib.rs:996-1028`). A validação de caminho é um tipo `Path`
  com invariantes declarados — sem `.`/`..`, sem segmento vazio, sem controle ASCII
  (`_ref/arrow-rs-object-store/src/path/mod.rs:95-105`). O backend local confere o caminho antes
  de tocar o disco (`_ref/arrow-rs-object-store/src/local.rs:344-351`) e publica via arquivo
  temporário + `rename`/`hard link`, com `fsync` opcional
  (`_ref/arrow-rs-object-store/src/local.rs:415-438`). Presign não está no trait principal:
  existe um trait `Signer` separado (`_ref/arrow-rs-object-store/src/signer.rs:93-140`).
- `opendal` modela **capacidades** explícitas por backend. No serviço `fs`, `presign` devolve
  `Unsupported` (`_ref/opendal/core/services/fs/src/backend.rs:288-298`); no serviço `s3`, as
  capacidades de presign de stat/read/write/delete são ligadas explicitamente
  (`_ref/opendal/core/services/s3/src/backend.rs:1390-1393`), e há restrições específicas de
  fornecedor (RustFS recusa presign de escrita com intenção de checksum,
  `_ref/opendal/core/services/s3/src/backend.rs:1706-1710`).
- `Flysystem` separa a interface do adaptador (`write`/`writeStream`/`read`/`readStream`/
  `listContents`/`move`/`copy`, `_ref/flysystem/src/FilesystemAdapter.php:9-90`) de uma
  capacidade opcional de URL temporária (`TemporaryUrlGenerator`, exposta por
  `Filesystem::temporaryUrl`, `_ref/flysystem/src/Filesystem.php:204-213`). O adaptador S3
  delega ao SDK (`createPresignedRequest`,
  `_ref/flysystem/src/AwsS3V3/AwsS3V3Adapter.php:509-524`); o adaptador local do Flysystem não
  inventa presign.
- `Laravel` deixa claro que URL temporária em disco local é uma **rota assinada da aplicação**:
  `LocalFilesystemAdapter::temporaryUrl` chama `temporarySignedRoute('storage.<disk>', …, ['path' => $path])`
  (`_ref/laravel/src/Illuminate/Filesystem/LocalFilesystemAdapter.php:69-88`).
- `Rails` usa a mesma ideia com mais cuidado: `DiskService` centraliza toda defesa de travessia
  de caminho em `path_for` (rejeita segmentos `.`/`..`, resolve relativo ao root e confere
  contenção, `_ref/rails/activestorage/lib/active_storage/service/disk_service.rb:110-143`),
  faz streaming em blocos de 5 MiB (`_ref/rails/activestorage/lib/active_storage/service/disk_service.rb:185-192`) e fatia o diretório pelos dois primeiros
  pares de caracteres da chave (`_ref/rails/activestorage/lib/active_storage/service/disk_service.rb:195-196`).
- `Spring Content` também separa `ContentStore` (conteúdo associado a uma entidade, via
  `InputStream`/`Resource`) do store físico e da camada REST; serve como confirmação de que a
  fronteira "conteúdo lógico × backend" é a divisão natural, mas não traz decisão adicional de
  segurança que os anteriores já não cubram
  (`_ref/spring-content/spring-content-commons/src/main/java/org/springframework/content/commons/store/ContentStore.java`).

### Leitura para o desenho

- Um contrato único de armazenamento com **capacidades declaradas** (ler, escrever, listar,
  mover, presign de leitura/escrita, etc.) evita que o adaptador local finja uma capacidade que
  não tem. `Capability`/`Signer` são melhores que `Result` tardio ou fallback silencioso.
- O tipo de chave/caminho deve ser fechado (newtype validado), não `String`; a defesa local deve
  ficar num único ponto, como `path_for` do Rails e `Path` do `object_store`.
- Escrita local precisa ser atômica para quem lê (staging + `rename`) e o `fsync` deve ser
  opção explícita, não efeito colateral escondido.
- Streaming e multipart são parte do contrato, não detalhe do adaptador; o `object_store` já
  separa `put` de `put_multipart` e `BufWriter` para escolher conforme o tamanho.

## 2. URL assinada: S3 versus local

### S3 (SigV4 query presign)

- A URL assinada de query liga método, host, headers assinados e parâmetros de query; o
  servidor recalcula a assinatura. `Garage` valida isso no recebimento: exige
  `X-Amz-Credential`, `X-Amz-SignedHeaders`, `X-Amz-Signature`, `X-Amz-Date`, `X-Amz-Expires`,
  rejeita expiração acima de 7 dias e rejeita conflito entre query assinada e header
  (`_ref/garage/src/api/common/signature/payload.rs:542-579`, e o tratamento de headers
  `x-amz-*` em query em `_ref/garage/src/api/common/signature/payload.rs:135-215`).
- O limite de 7 dias é comum aos clientes: `minio-go` valida 1..604800 s
  (`_ref/minio-go/api-presigned.go:33`, `_ref/minio-go/utils.go:223-230`); `rust-s3` rejeita
  `> 604800` (`_ref/rust-s3/s3/src/bucket.rs:450-455`); `minio-js` usa 7 dias como máximo
  (`_ref/minio-js/src/helpers.ts:24`) e como default (`_ref/minio-js/src/internal/client.ts:2936-2937`);
  `rusty-s3` documenta o intervalo 1..604800 (`_ref/rusty-s3/src/signing/mod.rs:35-36`).
  O AWS SDK JS usa **900 s** como default (`_ref/aws-sdk-js-v3/packages/s3-request-presigner/src/presigner.ts:42-47`)
  e trata headers que podem ou não ser "hoisted" para a query, como os de SSE
  (`_ref/aws-sdk-js-v3/packages/s3-request-presigner/src/presigner.ts:75-104`).
- `object_store` estende o presign básico com `SignedUrlOptions`: parâmetros extras de query
  (por exemplo `partNumber`/`uploadId` de multipart) e headers assinados (checksum, content-type,
  SSE), justamente para vincular a URL a uma requisição específica
  (`_ref/arrow-rs-object-store/src/signer.rs:48-90`).
- Para upload direto de navegador, o POST policy do S3 é outra primitiva: `minio-go` constrói
  condições de expiração, chave/prefixo, `Content-Type` e faixa de `Content-Length`
  (`_ref/minio-go/post-policy.go:77-116,178-193,246-260`). Isso não é a mesma coisa que URL
  PUT assinada: a policy permite impor tamanho e tipo no próprio S3 antes de o servidor ver os
  bytes.

### Local

- O que a referência faz é emitir um **token assinado** (com expiração e propósito) e servir o
  arquivo por uma rota da aplicação. No Rails, `DiskService` gera token contendo `key`,
  `disposition`, `content_type`, `service_name` e expiração, com `purpose: :blob_key`
  (`_ref/rails/activestorage/lib/active_storage/service/disk_service.rb:164-182`), e o
  `DiskController` verifica o token, resolve o serviço e serve o arquivo
  (`_ref/rails/activestorage/app/controllers/active_storage/disk_controller.rb:15-24,50-53`).
  A rota é `/disk/:encoded_key/*filename` (`_ref/rails/activestorage/config/routes.rb:13-14`).
- No Rails, a mesma ideia vale para upload direto: o token `:blob_token` carrega `key`,
  `content_type`, `content_length`, `checksum`, `service_name` e expiração
  (`_ref/rails/activestorage/lib/active_storage/service/disk_service.rb:86-104`); o controller
  valida tipo e tamanho declarados (`disk_controller.rb:60-62`) e o serviço confere o checksum
  após gravar, apagando o arquivo e falhando se divergir (`disk_service.rb:207-214`).
- O Laravel faz a mesma rota assinada, mas coloca o `path` cru no query string
  (`_ref/laravel/src/Illuminate/Filesystem/LocalFilesystemAdapter.php:69-88`). É ergonômico, mas
  **não ofusca** o caminho.

### Leitura para o desenho

- URL assinada é uma **capacidade do backend**: no S3 é query assinada (ou POST policy); no
  local é token + rota de entrega da aplicação. O contrato pode expor um `SignedAccess`
  uniforme (`url`, método, headers exigidos, expiração), mas cada adaptador impõe seus limites
  (7 dias no S3; TTL escolhido no local) e erra explicitamente se não souber assinar.
- A verificação de token local pertence a uma única porta de entrega/adaptador HTTP, não a cada
  handler. A rota precisa declarar propósito e expiração e servir somente o objeto vinculado.
- Um detalhe importante que `rusty-s3` demonstra: o signer pode ser **sans-IO** e receber o
  instante como parâmetro (`_ref/rusty-s3/src/lib.rs:1-7`, `_ref/rusty-s3/src/signing/mod.rs:17-46`).
  Isso encaixa na regra auy de não chamar `now()` no caso de uso: a porta de relógio injeta o
  tempo no signer.

## 3. URL ofuscada e chave opaca

URL assinada **não é URL ofuscada**: a assinatura garante integridade e expiração, não
confidencialidade.

- O Rails configura `ActiveStorage.verifier = app.message_verifier("ActiveStorage")`
  (`_ref/rails/activestorage/lib/active_storage/engine.rb:209-213`). `MessageVerifier` é
  assinatura (HMAC), não criptografia: o payload é decodificável por quem tem a URL, embora não
  possa ser alterado sem a chave. Logo, assinar um caminho não esconde o caminho.
- O Rails resolve isso separando três coisas:
  1. **ID público opaco** (`signed_id`, com propósito e expiração opcionais,
     `_ref/rails/activestorage/app/models/active_storage/blob.rb:214-217`), usado nas rotas
     estáveis `/blobs/redirect/:signed_id/*filename` e `/blobs/proxy/:signed_id/*filename`
     (`_ref/rails/activestorage/config/routes.rb:5-11`);
  2. **chave de armazenamento aleatória** (base36, 28 caracteres, com comentário explícito de que
     "não é para ser revelada diretamente", `_ref/rails/activestorage/app/models/active_storage/blob.rb:129-136,219-225`);
  3. **URL curta do serviço** (signed URL do S3 ou token `/disk/...`), exposta só como
     redirecionamento a partir da URL estável (`_ref/rails/activestorage/app/models/active_storage/blob.rb:279-286`).
     O comentário do Rails registra a vantagem extra: esconder a URL do serviço atrás de um
     redirect permite trocar de backend sem atualizar URLs públicas.
- O upload direto do Rails mostra o fluxo completo: o cliente pede `POST /direct_uploads`, o
  servidor cria o blob **antes** dos bytes e devolve `signed_id` + URL/headers de upload
  (`_ref/rails/activestorage/app/controllers/active_storage/direct_uploads_controller.rb:3-22`);
  o token de upload já amarra chave, tipo, tamanho e checksum
  (`disk_service.rb:86-104`).
- Em S3, a chave do objeto aparece no path da URL assinada (`…/bucket/key?X-Amz-…`). Portanto,
  para a URL não ser enumerável nem revelar o nome do cliente, a **chave do objeto** precisa ser
  opaca/aleatória; a assinatura só impede alteração e expiração. O `object_store` ainda mostra o
  caso sem URL assinada: `Signer::signed_url` recebe `Path` e não mascara o path
  (`_ref/arrow-rs-object-store/src/signer.rs:93-120`).
- `django-private-storage` segue outro caminho: serve por rota com callback de autorização
  (`can_access_file`, `_ref/django-private-storage/private_storage/views.py:27-28,66-78`);
  não há token opaco embutido. É referência para autorização por requisição, não para URL
  ofuscada.

### Leitura para o desenho

- Definir o que "ofuscada" significa é decisão de contrato, não de biblioteca:
  - **não enumerável**: ID/chave aleatória com entropia suficiente (128 bits ou mais), nunca
    sequencial, nunca nome original;
  - **sem metadados no URL**: se o token local carregar dados legíveis, usar opacidade real
    (mapeamento ID→objeto no store ou AEAD no token), não apenas HMAC sobre base64;
  - **compartilhável só temporariamente**: TTL curto e, se necessário, vínculo com sessão ou
    uso único; URL pré-assinada S3 é bearer por natureza e não impede cópia enquanto válida.
- A separação do Rails — URL estável opaca (`/f/<id>`) → redirect para URL curta do backend — é
  um candidato forte para a ergonomia do `auy`: o HTML só conhece a URL estável; o backend pode
  mudar sem quebrar links guardados, e o nome do arquivo do usuário fica só em metadado.

## 4. Antivírus, quarentena e aprovação

### O que as referências fazem

- `files_antivirus` (Nextcloud) define quatro resultados fechados:
  `UNCHECKED = -1`, `CLEAN = 0`, `INFECTED = 1`, `UNSCANNABLE = 2`
  (`_ref/files_antivirus/lib/Status.php:21-36`). Há políticas configuráveis para bloquear
  arquivo não escaneável e para bloquear quando o scanner está inacessível
  (`AvirWrapper.php:297-315`), e ação configurável para infectado (apagar ou apenas sinalizar)
  com evento de auditoria e registro de data de verificação
  (`_ref/files_antivirus/lib/Item.php:88-142`).
- O resultado só é registrado como escaneado quando o arquivo é aceito; se o antivírus está
  inacessível e o bloqueio está desligado, o arquivo **não** é marcado como escaneado para que o
  scanner de background tente de novo (`_ref/files_antivirus/lib/AvirWrapper.php:306-315`).
  O `BackgroundScanner` procura, nessa ordem: não escaneados, modificados e com assinatura de
  vírus desatualizada (`_ref/files_antivirus/lib/BackgroundJob/BackgroundScanner.php:70-116`).
  Ou seja: existe estado persistido e re-varredura quando as definições mudam.
- A varredura pode ser por stream: o wrapper intercepta escrita/leitura e entrega pedaços para
  o scanner assíncrono, sem esperar o arquivo fechar
  (`_ref/files_antivirus/lib/AvirWrapper.php:285-315`). Os transportes incluem ClamAV local por
  processo filho, daemon TCP/Unix, ICAP (TCP/TLS) e executável externo
  (`_ref/files_antivirus/lib/Scanner/`).
- `rust-clamav-client` mostra o protocolo mínimo do ClamAV: `zINSTREAM\0`, seguido de blocos com
  tamanho `u32` big-endian e conteúdo, terminados por quatro bytes zero
  (`_ref/rust-clamav-client/src/lib.rs:34-91`). O stream é consumido sem gravar cópia em disco.
  O cliente inspecionado não configura timeout de leitura/escrita nem tamanho máximo de
  varredura nesses arquivos; isso precisa existir na porta do auy para não deixar uma conexão
  lenta prender o worker.
- `Rails` separa aceitação do upload de análise assíncrona: o blob guarda metadados
  `identified`/`analyzed` (`_ref/rails/activestorage/app/models/active_storage/blob.rb:206-212`),
  e `AnalyzeJob` roda depois, descartando arquivo inexistente e repetindo em erro de integridade
  (`_ref/rails/activestorage/app/jobs/active_storage/analyze_job.rb:1-13`). A mesma forma serve
  para "recebido em quarentena" × "aprovado para entrega".

### Leitura para o desenho

- O estado de veredito é uma máquina pequena e fechada, não um booleano:
  `Quarantined` (sem acesso público) → `Scanning` → `Clean/Approved` | `Infected/Rejected` |
  `Unscannable` | `ScanUnreachable` (retentável). A política padrão para
  `Unscannable`/`ScanUnreachable` é uma decisão de segurança do auy (fail-closed é o default
  conservador; o Nextcloud deixa configurável).
- O scanner deve ser uma **porta** (`ScanPort`/`Scanner`) que recebe um stream/leitor e devolve
  veredito com motivo e versão das definições; `storage-auy` não deve depender de ClamAV nem
  embutir regras de antivírus. ClamAV `zINSTREAM` mostra que o adaptador pode passar o stream
  direto do objeto quarentenado para o motor.
- A quarentena precisa ser um **namespace/prefixo separado** (ou bucket separado) sem rota de
  download público; só a promoção atômica para o namespace aprovado torna o objeto servível.
  Se o veredito for `Infected`, o descarte deve ser parte da porta (marcar/remover), com fato
  correspondente em `db-auy` e evento em `log-auy`.
- Re-varredura por atualização de definições exige guardar `scanned_at` + versão/assinatura das
  definições. Sem isso, não há como saber o que reescanear.
- Um limite de tamanho/partes precisa ser explícito: o ClamAV recusa stream acima do
  `StreamMaxLength` configurado; `files_antivirus` trata isso como `UNCHECKED` com detalhe
  (`_ref/files_antivirus/lib/Scanner/ScannerBase.php:134-146`). A porta deve distinguir
  "grande demais para escanear" de "limpo".

## 5. Compatibilidade RustFS / AWS / MinIO

O corpus mostra que "S3 like" não é um contrato uniforme:

- `Garage` exige validade de até 7 dias e rejeita conflito de valores entre query assinada e
  header; também move parâmetros `x-amz-*` da query para headers equivalentes
  (`_ref/garage/src/api/common/signature/payload.rs:135-215,542-579`).
- `openDAL` identifica `rustfs` como esquema próprio e **recusa** intenção de checksum em
  presign de escrita para RustFS (`_ref/opendal/core/services/s3/src/backend.rs:1706-1710`).
- `RustFS` mantém signer próprio com preassinatura v2 e v4
  (`_ref/rustfs/crates/signer/src/lib.rs`, `_ref/rustfs/crates/signer/src/request_signature_v4.rs`).
- `minio-go`, `rust-s3`, `minio-js` e `Garage` convergem no teto de 7 dias, mas divergem em
  default, headers assinados e suporte a policy/checksum. O AWS SDK JS assina por padrão 900 s e
  tem regras próprias de headers hoistable/unhoistable
  (`_ref/aws-sdk-js-v3/packages/s3-request-presigner/src/presigner.ts:42-47,75-104`).
- `minio-go` tem `PostPolicy` com condições de chave, tipo e faixa de tamanho
  (`_ref/minio-go/post-policy.go:77-116,178-193,246-260`); isso é útil para upload direto com
  limites impostos no backend, mas precisa de matriz de compatibilidade antes de ser requisito.

### Leitura para o desenho

- O contrato deve declarar um **perfil mínimo** (GET/PUT/HEAD/DELETE presign com SigV4 query,
  expiração curta) e capacidades opcionais (POST policy, multipart presign, checksum). O
  adaptador S3 deve reportar o que o alvo suporta e falhar com erro nomeado quando o perfil não
  cobre a operação, em vez de degradar em silêncio.
- A matriz de provas precisa rodar contra AWS (ou emulador), MinIO e RustFS; o caso de checksum
  em presign de escrita é o primeiro candidato a teste de compatibilidade, dado o achado do
  OpenDAL.

## 6. Lacunas e decisões que precisam fechar antes do contrato

### Lacunas do corpus

- Não foram inspecionados no RustFS: tratamento de POST policy, multipart e códigos de erro
  de presign; no Garage: expiração/limpeza de objetos e detalhes de erros de assinatura.
- O corpus não tem um exemplo de **quarentena física** (pasta/bucket separado) com promoção
  atômica; o Nextcloud tende a apagar ou sinalizar o arquivo no lugar (`Item.php:88-142`).
  O desenho de quarentena é nosso, não copiado.
- Não foi visto no corpus um padrão de URL assinada **de uso único** ou vinculada a sessão;
  as URLs pré-assinadas S3 e os tokens Rails são bearer até expirar. Se o requisito "ofuscada"
  incluir não-replay, precisamos definir isso explicitamente.
- O desenho existente do workspace (`_NOTES/docs/design/06-arquivos-de-usuario.md`) atribui os
  fatos de quarentena ao `db-auy` e a varredura a um módulo de mídia. O `storage-auy` deve
  decidir se expõe apenas `quarantine`/`promote`/`scan_hook` como operações de bytes ou se
  também carrega o tipo de estado.

### Decisões abertas para a próxima rodada

1. **Significado de URL ofuscada**: basta chave aleatória não enumerável? Precisa esconder
   também tamanho/nome/metadados (token cifrado ou mapeamento)? URL estável + redirect é o
   modelo desejado?
2. **Upload direto**: navegador envia direto para S3/RustFS (presign/POST policy) ou sempre passa
   pela aplicação (rota assinada local e proxy)? Isso muda o contrato e a compatibilidade.
3. **Política de scanner**: default fail-closed para `Unscannable` e `ScanUnreachable`? Tamanho
   máximo de varredura? Escanear durante o stream ou só após upload completo?
4. **Fronteira com `db-auy`/worker**: quem persiste `Quarantined/Clean/Infected` e a versão das
   definições? O `storage-auy` guarda apenas a parte do objeto (namespace/prefixo) e devolve
   veredito, ou também um estado mínimo?
5. **Formato da chave**: aleatória opaca com sharding (Rails) é suficiente, ou hash de conteúdo
   serve para deduplicação/imutabilidade? Conteúdo endereçado por hash tem implicações de
   privacidade e de reuso entre usuários.
6. **Compatibilidade**: quais operações entram no perfil mínimo S3 e quais são opcionais? Qual
   matriz de servidores (AWS, MinIO, RustFS) será provada?

### Próximos artefatos sugeridos

- `storage-auy/docs/design/` com o recorte de portas e tipos (contrato sem I/O), incluindo
  `ObjectKey`, `Storage`, `Capabilities`, `SignedAccess`, `UploadTicket`, `ScanVerdict`.
- `storage-auy/MODULE.md` com `id`, `token`, `owner`, contrato público, invariantes e comandos de
  verificação.
- Se o desenho exigir dossiê auditável, registrar os trechos usados em `docs/evidence/` com
  citação `arquivo:linha`, `MANIFEST.md` e verificador mecânico, sem copiar código das
  referências para o crate.
