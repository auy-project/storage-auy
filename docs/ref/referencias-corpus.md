# Corpus de referência — storage-auy

**Status: rascunho.** corpus de leitura para desenho; não é contrato nem `MODULE.md`.
Repositórios clonados em `_ref/` (shallow, `HEAD` pinado abaixo), fora do git.
A fonte de verdade é o código nesses commits, não documentação de versões posteriores.
Nada de código das referências é copiado para o crate; as licenças aparecem só para leitura.

## Critérios de seleção

1. **Abstração de armazenamento** local + S3 com fronteira explícita de capacidades.
2. **URL assinada** (SigV4 query presign, POST policy, URL assinada de rota local).
3. **URL ofuscada / chave opaca**, inclusive upload direto sem expor nome ou layout.
4. **Ciclo de vida para antivírus**: arquivo entra, é analisado, recebe veredito e só então é
   promovido ou descartado.
5. **Compatibilidade alvo** com AWS S3, MinIO e RustFS, incluindo o que cada um recusa.
6. **Segurança de caminho, atomicidade, streaming e integridade** como decisões de projeto.

## Sistemas pinados

| Sistema | Linguagem | Origem | HEAD | Licença | Arquivos (checkout/total) |
|---|---|---|---|---|---|
| `arrow-rs-object-store` | Rust | https://github.com/apache/arrow-rs-object-store | `50e87218b7f1d7bcc20efe1bfc403c36b9999298` | Apache-2.0 | 100/100 |
| `opendal` | Rust | https://github.com/apache/opendal | `240f0d1f585c0af5dd97ba1688cf409f3c99013b` | Apache-2.0 | 1282/3371 |
| `rust-s3` | Rust | https://github.com/durch/rust-s3 | `7a08426b311f8b10f4bf6e4e2a4db7d8db7e1164` | MIT | 59/60 |
| `rusty-s3` | Rust | https://github.com/paolobarbolini/rusty-s3 | `3ddabc1bb18e23320f9d8c6825bc8080aae312d5` | BSD-2-Clause | 56/56 |
| `garage` | Rust | https://github.com/deuxfleurs-org/garage | `d6ae3c216bbf584c617bd2afc8e48a3abf173b71` | AGPL-3.0 | 914/914 |
| `rustfs` | Rust | https://github.com/rustfs/rustfs | `650af06baf974b011ef06157128871c9364666ae` | Apache-2.0 | 803/5061 |
| `rust-clamav-client` | Rust | https://github.com/toblux/rust-clamav-client | `59722bd926f449943bf68185deaf7dce3d185200` | MIT | 17/17 |
| `minio-go` | Go | https://github.com/minio/minio-go | `6904dd698df591573b5d2e2817ac445fe188b9d9` | Apache-2.0 | 298/299 |
| `minio-js` | JS/TS | https://github.com/minio/minio-js | `1e50a93dbfb9a619f5c095fb42851e83fa7e0556` | Apache-2.0 | 106/106 |
| `aws-sdk-js-v3` | TS | https://github.com/aws/aws-sdk-js-v3 | `9825f5b998ddf4c934891addafa2192eada59e59` | Apache-2.0 | 123/53814 |
| `flysystem` | PHP | https://github.com/thephpleague/flysystem | `53fd5d4aa1946d00b12406ad21743146b952aa79` | MIT | 314/314 |
| `flysystem-aws-s3-v3` | PHP | https://github.com/thephpleague/flysystem-aws-s3-v3 | `a55c9bdb1d3014415653825daff4837354fa9b8b` | MIT | 10/10 |
| `laravel` | PHP | https://github.com/laravel/framework | `798e618b175d817d7c380f6178e7b20951045649` | MIT | 31/3549 |
| `rails` | Ruby | https://github.com/rails/rails | `40a55097585fdf594989cda82651e22eae882e51` | MIT | 283/5075 |
| `django-storages` | Python | https://github.com/jschneier/django-storages | `85928d63673190af4d689c9cad0e2ffaca21480a` | BSD-3-Clause | 60/60 |
| `django-private-storage` | Python | https://github.com/edoburu/django-private-storage | `bd6bf1db838d70fba0be1caeeeacdeb6592832c2` | Apache-2.0 | 34/37 |
| `files_antivirus` | PHP | https://github.com/nextcloud/files_antivirus | `05d429018bb00e6bce13f18a167363a7504c37e7` | AGPL-3.0 | 390/390 |
| `spring-content` | Java | https://github.com/paulcwarren/spring-content | `de0d41a19a033269b8fb98903123635663e7fb5e` | Apache-2.0 | 439/906 |

Notas de checkout:

- `opendal`: esparso em `core/` (núcleo, camadas e serviços `fs`/`s3`).
- `rustfs`: esparso em `crates/signer`, `crates/s3-ops`, `crates/ecstore` e `rustfs/src/{protocols,storage}`.
- `laravel`: esparso em `src/Illuminate/Filesystem`.
- `rails`: esparso em `activestorage`.
- `aws-sdk-js-v3`: esparso em `packages/s3-request-presigner`, `packages/s3-presigned-post` e `lib/lib-storage`.
- `spring-content`: esparso em `spring-content-{commons,fs,s3,rest}` e `content-s3-spring-boot-starter`.
- `django-private-storage`: esparso em `private_storage/`.

## O que cada sistema responde

### Rust — núcleo e compatibilidade

- **`arrow-rs-object-store`** — contrato `ObjectStore` com `Path` validado, escrita atômica no
  filesystem local e `Signer` como capacidade opcional (local não finge presign).
- **`opendal`** — `Capability` declarada por backend e composição por camadas; mostra onde
  `fs` devolve `Unsupported` para presign e onde `s3` habilita presign por operação. Trata
  RustFS como esquema distinto em pelo menos uma restrição (checksum em presign de escrita).
- **`rust-s3`** — cliente S3 completo com `presign_get/put/post/delete` e limite de 7 dias.
- **`rusty-s3`** — design sans-IO: signer puro que recebe `&Timestamp`, sem `now()` escondido;
  bom modelo para determinismo de URL assinada.
- **`garage`** — implementação S3 compatível em Rust que **valida** presign no servidor:
  limite de expiração, headers assinados, conflito entre query e header, semântica de `x-amz-*`.
- **`rustfs`** — alvo de compatibilidade; signer v2/v4 próprio, usado para conferir o que o
  servidor realmente aceita (e o que diverge de AWS/MinIO).
- **`rust-clamav-client`** — protocolo `zINSTREAM` de streaming para ClamAV; mostra que é
  possível escanear sem gravar arquivo temporário e onde faltam limites/ timeout.

### Outras linguagens — ciclo de vida, URL e antivírus

- **`minio-go`** — presign por método, `PresignedPostPolicy` com condições de chave,
  `Content-Type` e faixa de tamanho; limite de 7 dias e mínimo de 1 segundo.
- **`minio-js`** — mesma semântica no cliente JS, com constante explícita de 7 dias.
- **`aws-sdk-js-v3`** — presigner oficial: expiração padrão de 900 s, tratamento de headers
  `hoistable`/`unhoistable` (SSE) e URLs assinadas para operações específicas.
- **`flysystem`** + **`flysystem-aws-s3-v3`** — interface de adaptador com streams, metadados,
  normalização de caminho e `temporaryUrl` opcional (`TemporaryUrlGenerator`).
- **`laravel`** — `LocalFilesystemAdapter::temporaryUrl` como rota assinada da aplicação,
  não como capacidade do disco local; contraste importante de ergonomia e de exposição do path.
- **`rails`** (`activestorage`) — o modelo mais completo de referência: `signed_id` opaco com
  propósito e expiração, chave de objeto aleatória não exposta, rota local assinada que valida
  token e serve bytes, upload direto com criação prévia do registro e verificação de
  tipo/tamanho/checksum, e análise assíncrona como job separado.
- **`django-storages`** — `url()` gera URL pré-assinada via boto3 por padrão, com expiração
  configurável e opção de desligar query-string auth para estáticos.
- **`django-private-storage`** — autorização por callback no momento de servir e suporte a
  backends local/S3/MinIO; referência para "quem pode baixar", não para token opaco.
- **`files_antivirus`** (Nextcloud) — máquina de estados de veredito (`UNCHECKED`, `CLEAN`,
  `INFECTED`, `UNSCANNABLE`), políticas de bloquear/não bloquear, registro de data de
  verificação, re-varredura em background e leitura em stream alimentando o scanner.
- **`spring-content`** — separação entre store de conteúdo, storage físico e camada REST,
  com renditions; referência secundária de fronteira entre domínio e armazenamento.

## Fora do corpus

- **Servidor MinIO** — o cliente `minio-go`/`minio-js` cobre a semântica de presign; o
  servidor é grande e não acrescenta decisão de contrato nesta fase.
- **`boto3`/`botocore`** — a chamada de presign aparece em `django-storages`; o gerador de
  assinatura do AWS SDK JS já cobre as regras de SigV4 presign.
- **Uppy/Tus/upload resumível** — não é requisito declarado; só entra se o desenho pedir.
- **Servidor ClamAV/ICAP** — o protocolo está no cliente e a máquina de estados em
  `files_antivirus`; o servidor é execução, não contrato de armazenamento.

## Limites

Este arquivo só fixa o corpus e o motivo de cada escolha. As conclusões de mecanismo estão em
[`referencias-inventario.md`](referencias-inventario.md), com citação de arquivo e linha;
o que ainda não foi lido está listado como lacuna lá, não preenchido por suposição.
