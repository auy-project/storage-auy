# 0005 — Cifra em repouso como wrapper de backend com id opaco por HMAC

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho

A feature opcional `encrypt-at-rest` (etapa 5.1) precisa oferecer confidencialidade em repouso
sobre qualquer `StorageBackend` sem mudar `Storage`, URLs assinadas, quarentena ou precedência.
O design exige id físico opaco, cabeçalho/chunks autenticados, `ETag`/digest/tamanho de
plaintext, rotação explícita e ausência de fallback para texto claro.

## Pedido

“`EncryptedBackend` implementa `StorageBackend` envolvendo outro backend”; “o nome físico não
revela `ObjectPath`, nome, extensão, media type, quarentena/ready”; “rotação aceita keyring
anterior e re-cifra com troca atômica/CAS”; “nunca fallback plaintext”.

## População afetada

Root que injeta o wrapper e fornece `EncryptedKeyring`/`layout_key`; operadores que rotacionam
chaves e re-cifram objetos; consumidores de `Storage`/URLs que continuam vendo o objeto em
plaintext lógico. Quem lista áreas físicas vê apenas ids hexadecimais opacos e containers
cifrados; não há API para escolher primitiva ou desligar cifra por objeto.

## Oráculo

`derived`: testes nomeados de `tests/encrypt_at_rest.rs`, suíte de contrato Memory/Disk,
`docs/evidence/encrypt-at-rest.md`, `cargo clippy -D warnings` e revisão da API pública.

## Contraexemplo

Nome físico contendo `secret/photos/cat.png`, `image/png`, metadata ou `quarantine`/`ready`;
chunk adulterado fora/de dentro do range com comportamento invertido; objeto truncado aceito;
chave/layout key errada devolvendo plaintext ou erro com chave; `list` devolvendo metadado
físico em claro; rotação/promoção concorrente misturando versões; `Debug` imprimindo bytes de
chave; erro de config caindo em texto claro.

## Alternativa real

Usar AES-SIV determinístico ou um índice cifrado autenticado para listagem. AES-SIV exigiria
nova dependência/avaliação de licença e um formato de nome diferente; o índice cifrado exigiria
mais um arquivo ou chave e protocolo de atualização em `put`/`delete`/`promote`. XChaCha20-Poly1305
com nonce fixo/reutilizado é rejeitado: não é PRF e reutilizaria fluxo de chave. O PRF HMAC-SHA-256
com `layout_key` separada reaproveita `sha2` e mantém a listagem como varredura autenticada.

## Escolha

- **Chaves:** `EncryptedKeyring` guarda chave ativa de 32 bytes e `kid` em `1..=255`, mais até
  quatro chaves anteriores (`kid` único, sem zero). `Debug` redigido; chaves em `Drop` são
  zeroizadas. `layout_key` é separada do keyring e também zeroizada no `Drop` da configuração.
  `EncryptedConfigInput` é explícito (`keyring`, `layout_key`, `namespace`, `chunk_bytes`,
  `max_object_size`), sem `Default`/ambiente; `namespace` tem 1..=256 bytes sem NUL/controle;
  `chunk_bytes` fica em `1..=67_108_864`; `max_object_size > 0`.
- **Id físico:** `HMAC-SHA-256(layout_key, "storage.id.v1\0" || namespace || ObjectPath)` em
  hexadecimal minúsculo de 64 caracteres, usado como `ObjectPath` físico nas duas áreas. O nome
  não contém path, nome, extensão, media type, metadata nem estado; a área continua sendo a
  área do backend interno (semântica de quarentena/ready do contrato).
- **Cabeçalho:** prefixo binário fixo `SAE1` (4) + `kid` (1) + nonce aleatório de 24 bytes +
  tamanho `u32` big-endian + cabeçalho cifrado em base64url (postcard de `WireHeader`: versão,
  path, tamanho, chunk_bytes, digest SHA-256 do plaintext, media type e metadata). A chave do
  cabeçalho é `HMAC-SHA-256(chave_do_kid, "storage.header.v1\0" || id_opaco || nonce)` e o
  cabeçalho é selado com XChaCha20-Poly1305 usando o nonce aleatório; AAD inclui label de versão,
  versão, id opaco e `kid`. `kid` seleciona chave ativa ou anterior; desconhecido/adulterado falha
  em `IntegrityMismatch`.
- **Chunks:** plaintext dividido em chunks de `chunk_bytes` (o tamanho fica autenticado no
  cabeçalho). A chave de payload é `HMAC-SHA-256(chave_do_kid, "storage.payload.v1\0" || id_opaco)`.
  O nonce do chunk `i` é o nonce aleatório do cabeçalho com os 8 últimos bytes XOR `i` em
  little-endian: único por chunk dentro do objeto e novo a cada cifragem. AAD de cada chunk:
  label de versão, versão, id opaco, índice `u64` big-endian, flag final (`i == último`) e tamanho
  total do plaintext `u64` big-endian. Container não tem fallback plaintext; truncamento, troca de
  chunk/ordem/tamanho ou tag inválida falham em `IntegrityMismatch`.
- **ETag/digest/tamanho:** `ETag = "sha256:" || digest_hex` do plaintext; `size`, `digest`,
  `media_type` e `metadata` expostos são os do plaintext. O backend interno recebe apenas bytes
  cifrados, `media_type = None` e metadata vazia.
- **Range:** `get(range)` valida contra o tamanho autenticado, localiza os chunks que cobrem o
  intervalo e decifra apenas esses chunks (via range do backend interno; se ele não declarar
  `range`, descarta ciphertext anterior e ainda decifra apenas os chunks cobertos). Adulteração
  fora do intervalo pedido não quebra o range; adulteração/truncamento dentro do intervalo falha.
  O range devolve o recorte exato do plaintext.
- **Head/list/delete/promote:** `head` abre só o cabeçalho autenticado. `list` pagina o backend
  interno, decifra cada cabeçalho, valida que o HMAC do path lógico confere com o id físico, filtra
  prefixo/`start_after` lógicos em ordem lexical e mantém no máximo `limit` menores paths; não há
  metadata plaintext no backend. `delete` delega idempotente. `promote` traduz o ETag de plaintext
  observado para o ETag interno da quarentena e delega `promote` com fencing; repetição idempotente
  é aceita quando o ready tem o mesmo ETag lógico.
- **Capabilities:** `range = true` e `digest = true` (o wrapper cifra/decifra e calcula digest
  do plaintext); `conditional_write` espelha o backend interno; `promote`/re-cifra devolvem
  `UnsupportedCapability` quando o interno não tem escrita condicional.
- **Rotação:** leitura aceita chave anterior pelo `kid` do cabeçalho. `reencrypt_object` lê,
  valida e re-cifra sob o keyring ativo de `new_keyring` explicitamente. Em quarentena grava com
  `if_match` no ETag interno observado (CAS atômico; rotação/promoção concorrentes falham sem
  misturar versões). Em `Ready`, como a porta atual não expõe CAS direto nessa área, o container
  novo é estagiado na quarentena e promovido após reconferir o ETag interno do ready; conflito
  retorna `StateConflict` e limpa o estágio quando ainda é a versão própria. Essa lacuna de porta
  é registrada como limitação.
- **Limites/observabilidade:** v1 coleta o body até `max_object_size` para autenticar o tamanho
  total no AAD e montar o container antes do `put` interno; operações usam spans
  `storage.encrypt_at_rest.*` sem path/chave/metadados; erros e `Debug` não imprimem segredo.

## Consequência

`Storage`, URLs e backends existentes não mudam; a feature é opcional e sem fallback. Fica mais
fácil garantir integridade ponta a ponta e rotação por `kid`; fica mais difícil escalar objetos
maiores que `max_object_size` em memória e listar milhões de objetos (custo O(N) de decifrar
cabeçalhos). O gate é a suíte `encrypt_at_rest.rs` (Memory/Disk + clippy) e a evidência local de
overhead.

## Não provado

S3/RustFS real (`not_run` sem serviço): roundtrip, range, promote e rotação sobre S3 não foram
medidos; S3 declara `conditional_write=false`, então `promote`/re-cifra devolvem
`UnsupportedCapability` nesse perfil. A troca em `Ready` não é CAS estritamente atômico por
lacuna da porta `StorageBackend`; a limpeza de estágio é melhor esforço em corrida extrema.
Overhead é medição local em teste debug (sem benchmark de produção), e zeroização de cópias na
pilha do chamador não é provada sem `unsafe`/inspeção de memória.

## Gatilho de reavaliação

Porta com CAS/rename atômico em `Ready`, upload em streaming/multipart com tamanho conhecido
para evitar buffer, catálogo de objetos que exija índice cifrado, troca de primitiva AEAD/PRF,
ou orçamento de overhead/CPU que contrarie a medição local.
