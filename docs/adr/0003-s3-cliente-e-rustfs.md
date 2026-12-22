# 0003 — Cliente S3/RustFS, streaming sem multipart e capabilities

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho
A feature `s3` precisa de cliente compatível com RustFS/API S3, sem bufferizar objetos inteiros,
com credenciais explícitas e sem prometer condição/ETag forte que o serviço não garanta.

## Pedido
"Compatível com disco local e protocolo s3 like rustfs/aws" e "alerta de capacidades honestas".

## População afetada
Root que injeta endpoint/bucket/credenciais e operadores RustFS/AWS. Nenhum segredo lido de
ambiente pela biblioteca.

## Oráculo
`derived`: `tests/s3.rs` (config/redação/capabilities) e teste de integração `ignored` para
RustFS explícito; evidência em `docs/evidence/s3-rustfs.md` (`not_run` sem serviço).

## Contraexemplo
`put` sem `expected_size` coleta o corpo em `Vec` silenciosamente; `conditional_write=true` sem
`If-Match` atômico; `Debug` mostra endpoint/credencial; HTTP remoto aceito.

## Alternativa real
`rust-s3` é menor, mas mantém cobertura/compatibilidade desigual para streaming SigV4 e
condições; o SDK AWS é maior e traz árvore de deps, porém tem comportamento e timeout explícitos
com a licença Apache-2.0 já aceita pelo `deny.toml`.

## Escolha
`aws-sdk-s3 1.137+` com `default-features = false` (`sigv4a`, `http-1x`,
`default-https-client`, `rt-tokio`), `tokio` (feature `s3`) e `http-body = 1` (feature `s3`) para
adaptar `BodyStream` a `SdkBody` sem cópia/buffer total: upload exige `expected_size` e usa canal
limitado com backpressure; `S3Config` explícito (endpoint, região, bucket, prefixos, path-style,
credenciais, timeout, TLS); HTTP só em loopback com `LoopbackHttpOnly`; `Capabilities` =
`range=true, digest=false, conditional_write=false`; `promote` devolve
`UnsupportedCapability`; erros sanitizados (`NotFound`/`Timeout` mapeados).

## Consequência
Uploads têm Content-Length conhecido e streaming real; condição lógica e promoção atômica ficam
para ADR futura quando RustFS provar `If-None-Match`/`CopySourceIfMatch`. Gate: `tests/s3.rs`,
`cargo deny`, `--features s3`.

## Não provado
Nenhuma evidência real contra serviço RustFS nesta execução (`not_run`); multipart/resumable e
ETag forte SHA-256 não existem na v1.

## Gatilho de reavaliação
Serviço RustFS validar `If-None-Match`/CopySourceIfMatch e multipart reutilizável, ou licença/
tamanho do SDK mudar.
