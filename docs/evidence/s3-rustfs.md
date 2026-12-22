# Evidência S3/RustFS — etapa 4

- **Estado:** `not_run` para serviço real; testes de contrato offline `pass`.
- **Comando offline:** `cargo test --all-features --test s3`
- **Serviço real:** `STORAGE_S3_TEST_ENDPOINT=... cargo test --all-features --test s3 -- --ignored`
  (variáveis `STORAGE_S3_TEST_REGION`, `_BUCKET`, `_ACCESS_KEY`, `_SECRET_KEY` lidas apenas no
  teste). Nenhum serviço RustFS foi iniciado nesta execução.
- **Coberto offline:** validação HTTPS/loopback explícito, rejeição de bucket/região/prefixo/
  timeout/credencial inválidos, `Debug` redigido, `Capabilities` honestas
  (`range=true,digest=false,conditional_write=false`), `put` recusando ausência de
  `expected_size` e precondição condicional sem rede, `promote` retornando
  `UnsupportedCapability`.
- **Não provado:** roundtrip real (PUT/GET/range/HEAD/LIST/DELETE), comportamento de timeout e
  `If-None-Match`/`CopySourceIfMatch` no RustFS; permanece bloqueio para declarar
  `conditional_write`/`digest` ou promoção S3.
- **Limitações v1:** upload exige tamanho conhecido; sem multipart; metadata/content-type são
  propagados via headers; ETag S3 é opaco e não é digest SHA-256.
