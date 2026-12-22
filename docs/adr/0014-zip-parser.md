# 0014 — Parser ZIP em processo com limites explícitos, sem senha e com relatório parcial

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho

A subetapa 5.9 entrega `digest-zip` como derivado normal em quarentena. O ZIP de origem é dado
não confiável e pode carregar traversal (`..`), caminho absoluto/drive/UNC, `\`/controle,
symlink/tipo especial, nomes duplicados ambíguos, zip bomb por razão/total, entradas cifradas,
ZIP aninhado e arquivos executáveis. Era preciso fixar parser, limites, política de cifra,
semântica de rejeição total versus parcial, saída server-generated, limpeza e CAS antes de
escrever o adaptador.

## Pedido

Da especificação 3.7/5.9: “`ArchiveRecipe` explícita: extrair entradas como objetos normais
(`Storage::put` em quarentena, depois scanner/promote), com nomes/paths gerados pelo servidor;
nome original só metadata. Limites obrigatórios: número de entradas, bytes totais
descompactados, razão de compressão, tamanho de nome, profundidade de zip aninhado (aninhado só
se explicitamente permitido), timeout/memória, saídas totais; leitura em stream, sem carregar o
arquivo inteiro.” Segurança: “rejeitar/skip com relatório para `..`, caminho absoluto/drive/UNC,
`\`/controle, symlink/hardlink, duplicata ambígua, entrada cifrada sem política/senha explícita;
nunca escrever fora do workspace; nunca executar conteúdo; falha de uma entrada registra
resultado parcial/erro no manifesto”. Ficam de fora: decifrar entrada com senha, ZIP aninhado
sem permissão explícita, `7z`/`tar`, preview HTML/execução e scanner de malware (etapa do root).

## População afetada

Root/template que enfileira jobs e publica derivados; pessoas que baixam/extraem arquivos, que
recebem nomes/paths estáveis sem o nome original; mantenedores que auditam limites e rejeições.
Quem fica de fora: ZIP cifrado com senha (a v1 não decifra), ZIP aninhado sem `Allow`, conteúdo
servido sem scanner/validação independente, arquivos acima dos tetos explícitos.

## Oráculo

`derived`: especificação 5.9, `tests/digest_zip.rs`, revisão de API e `docs/evidence/zip.md`.
Os testes provam extração em objetos individuais em quarentena, rejeição de nomes/tipos hostis e
duplicatas, limites de razão/entradas/bytes/profundidade, política explícita de cifra, parcial
com entrada corrompida, limpeza/cancelamento/varredura, CAS concorrente, não execução e um
arquivo sintético limitado. Não provam fuzz/proptest, interoperabilidade com leitores ZIP
externos, decifração de entrada cifrada nem scanner de malware.

## Contraexemplo

- Remover a validação de nome ou a checagem de tipo Unix: `zip_rejects_traversal_absolute_symlink_and_duplicates`
  falha com `../`, `/etc`, `C:/`, `//`, `\`, controle, symlink ou duplicata.
- Remover a razão de compressão, `max_entries` ou `max_outputs`: `zip_rejects_bomb_ratio_and_entry_limit`
  e `zip_limits_total_bytes_and_nested_depth` falham com `digest.limit_exceeded`.
- Tratar entrada cifrada como texto claro ou ignorar implicitamente: `zip_encrypted_requires_explicit_policy`
  falha; `Reject` devolve `digest.input_invalid` e `SkipWithReport` só pula com `Skipped` + `partial`.
- Interromper a extração na primeira falha de leitura/CRC: `zip_partial_report_on_entry_failure`
  falha ao não entregar a entrada válida com `partial = true`.
- Remover `Drop`/varredura ou publicar antes do CAS: falham `zip_cleanup_on_cancel_and_no_outside_write`,
  `zip_startup_sweep_removes_crash_workspace` e `zip_concurrent_output_uses_cas`.
- Tentar abrir/executar a entrada: o teste `zip_never_executes_entries` veria o arquivo marcador e
  o `media_type` deixaria de ser `application/octet-stream`.

## Alternativa real

1. **`unzip`/`7z` externo no `ToolRunner`**: reduziria código de parser e melhoraria
   compatibilidade com formatos exóticos, mas exige mais um binário/versão/hash/arg fixo no
   `DigestConfig`, sandbox e superfície de ataque; a biblioteca Rust já faz parsing em processo
   sem shell/rede, então a ferramenta externa não compensa nesta subetapa.
2. **Decifrar entrada cifrada com senha já em 5.9**: atenderia ZIPs protegidos, mas exigiria
   tipo de segredo opaco/zeroize, política de senha por entrada, risco de oracle/canário e
   compatibilidade de KDF (AES/ZipCrypto); `digest-password-export` cobre os ZIPs gerados pelo
   próprio storage e a decifração pode ganhar ADR própria. A v1 só reconhece cifra e aplica
   política explícita sem tentar decifrar.
3. **Sucesso parcial só quando todos extraírem ou falhar tudo**: simplificaria o manifesto, mas
   contraria a especificação de registrar falha parcial e faria uma entrada corrompida descartar
   as válidas; a v1 separa rejeição hostil de arquivo inteiro (`InputInvalid`) de falha de
   entrada (`Rejected` + `partial`) e limite (`LimitExceeded`).

## Escolha

- **Biblioteca/feature:** `zip` 9.1 (`default-features = false`; `aes-crypto` e
  `deflate-flate2-zlib-rs`) apenas atrás de `digest-zip`, sem ferramenta externa e sem `Command`.
  `digest-zip` não usa `zeroize`; a v1 não aceita senha nem decifra entrada.
- **API pública:** `ArchivePolicy` e `ArchiveRecipe` reexportados por `digest`. `ArchivePolicy`
  tem campos explícitos e sem `Default`: `max_entries`, `max_total_bytes`,
  `max_compression_ratio`, `max_name_bytes` (`1..=4096`), `nested` e `encrypted_entries`.
  Os valores das políticas são constantes associadas de `ArchivePolicy`:
  `NESTED_REJECT`, `nested_allow(max_depth)`, `ENCRYPTED_REJECT` e
  `ENCRYPTED_SKIP_WITH_REPORT`. `ArchiveRecipe { pub policy }` oferece `new` (valida limites
  básicos) e `policy()`. Política inválida, `Allow` com profundidade zero, `> MAX_DIGEST_DEPTH`
  (8) ou acima de `limits.max_depth()` do worker é `digest.config_invalid`.
- **Plano e variantes:** `plan_variants` valida a política contra o worker e devolve uma
  variante representativa `archive` (`bin`, `application/octet-stream`) para o fingerprint; as
  variantes reais são dinâmicas (`entry-0`, `entry-1`, …) porque dependem do conteúdo e o
  worker não recebe o arquivo no plano. Cada variante real é revalidada na publicação
  (`prepare_outputs`/`output_path`), com `max_outputs`, `max_output_bytes` e
  `max_total_output_bytes` aplicados tanto no adaptador quanto no worker.
- **Leitura e memória:** `input.bin` é aberto como `File` e lido via `ZipArchive` (seek no
  diretório central, sem carregar o ZIP inteiro); cada entrada é lida em blocos de 16 KiB com
  teto por entrada, montando um `Vec` limitado por `min(max_output_bytes, total_limit)` e só
  então gravado no workspace com nome fixo. O container de ZIP aninhado é mantido em memória
  apenas dentro do teto da entrada; profundidade máxima é 8 (limite global) e limitada pela
  política explícita. Não há buffer de arquivo inteiro nem escrita fora do workspace.
- **Segurança de estrutura:** `ZipArchive` rejeita duplicata exata (`has_duplicate_names`) e
  entradas sobrepostas (`has_overlapping_entries`) como `InputInvalid`; também se rejeita
  duplicata ambígua por chave normalizada (minúsculas ASCII e `/` final removido). Nome é
  validado em UTF-8/decodificação do crate, limite de bytes (`max_name_bytes`, acima do limite é
  `LimitExceeded`), vazio, começo `/`, `\`, controles (`char::is_control`), segmentos vazios/`.`
  /`..` e prefixo de drive (`X:`). Diretório só é ignorado depois de passar por essas checagens
  e pela checagem de tipo. Modo Unix diferente de regular/diretório/vazio (symlink, FIFO,
  dispositivo etc.) é `InputInvalid`; hardlink não tem tipo ZIP separável e só é distinguido se
  representado como symlink/modo especial — a v1 nunca cria links nem aplica permissão. O
  modo original nunca vira permissão no workspace (`write_output` grava `0600`).
- **Cifra:** entrada cifrada (`encrypted()`, AES ou ZipCrypto) nunca é lida/decifrada.
  `EncryptedEntriesPolicy::Reject` devolve `InputInvalid` sem outputs; `SkipWithReport` registra
  `ArchiveEntryStatus::Skipped` (sem digest/variante), marca `partial = true` e continua. ZIP
  só com entradas puladas/rejeitadas (zero derivados) termina em `InputInvalid`, pois o worker
  não publica job vazio. Não há senha implícita, `Debug` de segredo ou fallback para claro.
- **Aninhado:** detecção por magic (`PK\x03\x04`/`PK\x05\x06`), não por extensão. `NestedArchivePolicy::Reject`
  devolve `InputInvalid`; `Allow { max_depth }` recursa em `Cursor<Vec<u8>>` e devolve
  `LimitExceeded` ao tentar passar da profundidade da política/worker. O ZIP container não vira
  derivado; suas entradas folha viram `nested-<profundidade>-<índice>`. Falha de parse de
  aninhado é falha de entrada (`Rejected` + `partial`). Bytes do container contam no total
  descompactado (conservador contra amplificação).
- **Limites/zip bomb:** todos os cálculos usam checked/saturating. `total_limit = min(policy.max_total_bytes,
  worker.max_total_output_bytes, worker.max_workspace_bytes)`; por entrada
  `min(worker.max_output_bytes, total_limit)`; saídas limitadas por `min(policy.max_entries,
  worker.max_outputs)` na prática (contagem de entradas e de `outputs`). Razão excedida se
  `uncompressed > 0 && (compressed == 0 || uncompressed > compressed * max_ratio)` (com
  `checked_mul`; declaração e tamanho real são checados) ou se declarado/real excedem os tetos;
  qualquer excesso é `LimitExceeded` e aborta o job sem publicar. Entradas/bytes/diretórios
  contam para `max_entries`/`max_total_bytes`.
- **Falha parcial versus rejeição total:** nomes/tipos/duplicatas/sobreposição, cifra sob
  `Reject` e aninhado sob `Reject` são rejeição hostil do arquivo inteiro (`InputInvalid`).
  Limites são `LimitExceeded` inteiro. Erro de abertura/leitura/CRC de uma entrada, tamanho real
  divergente do declarado ou ZIP aninhado com magic inválido viram `ArchiveEntryStatus::Rejected`
  sem derivado, `partial = true` e continuam as demais; `SkipWithReport` idem com `Skipped`. O
  resultado usa `PresentationMetadata::Archive(ArchiveSet { entries, partial })`, aviso
  sanitizado `digest.archive_partial` quando parcial e `ValidationReport::unverified(...)` (sem
  scanner/validação independente nesta etapa).
- **Saídas e manifesto:** cada folha extraída vira `BuiltOutput` com variante
  `entry-<índice>` (topo) ou `nested-<profundidade>-<índice>` (aninhado), extensão/nome
  `*.bin`, `application/octet-stream`; `ArchiveEntry { index, size, digest, status, variant }`
  usa índice global DFS contíguo (inclui puladas/rejeitadas). Nomes originais nunca entram em
  path, arquivo, log ou erro; só são lidos para validação/duplicata. Bytes nunca são
  interpretados/executados; `mode` não é aplicado.
- **Limpeza, CAS e concorrência:** escalar o workspace em `Drop` cobre erro/cancelamento; o
  worker não publica se `execute_recipe` falha; `DigestWorker::sweep_stale` remove
  `digest-*` órfãos no boot sem tocar outros nomes; publicação usa worker/CAS (`CreateOnly` em
  backend condicional, idempotente quando idêntico) e cada folha é um objeto em quarentena.

## Consequência

- Fica fácil auditar: um parser em processo, uma máquina de limites/rejeições e nenhum nome
  original no disco/saída. Fica proibido adicionar senha implícita, aninhamento sem `Allow`,
  escrita fora do workspace, execução de entrada, nome original em path ou truncamento
  silencioso; qualquer um exige nova ADR.
- O root continua dono de scanner/malware, detecção de tipo, CSP/serving e `promote`; a validação
  `unverified` é honesta e impede anunciar conformidade automática.
- `ArchivePolicy`/`ArchiveRecipe` são a superfície reexportada; os valores dos enums ficam nas
  constantes associadas de `ArchivePolicy` (o arquivo `digest.rs` existente só reexporta esses
  dois nomes). Uma futura promoção dos enums a reexports públicos é aditiva e não muda o
  formato.

## Não provado

- Fuzz/proptest/mutation de ZIP e corpus de arquivos poliglotas: `not_run`; só há fixtures
  determinísticas construídas no teste.
- Interoperabilidade com leitores ZIP externos (unzip/7-Zip/Windows) e todos os métodos de
  compressão: `not_run`; a v1 aceita o que a feature `zip` suporta (`Stored`/`Deflated`/AES
  reconhecido sem decifra) e rejeita o resto por entrada ou na abertura.
- Decifração de entrada cifrada, senha/zeroize e KDF: fora da v1.
- Scanner de malware/detecção de tipo de cada folha e promoção: responsabilidade do root.
- ZIP64 > 4 GiB, muitos milhares de entradas e benchmark em release: o teste sintético cobre
  24 × 16 KiB; limites acima disso são `not_run`.
- Cancelamento durante o parse síncrono já dentro de `execute`: o cancelamento testado ocorre
  enquanto o worker aguarda leitura (antes do parser); o `Drop` do workspace cobre a queda.

## Gatilho de reavaliação

- Pedido de decifrar ZIP com senha (introduzir política/segredo explícito, zeroize e ADR).
- Necessidade de ZIP aninhado além de 8 níveis, ZIP64 acima dos tetos atuais ou stream direto
  para disco por entrada quando `max_output_bytes` crescer além do orçamento de memória.
- Falha de fuzz/corpus, nova versão da crate `zip`, método de compressão novo ou requisito de
  compatibilidade com leitor externo que exija outro parser/ferramenta.
