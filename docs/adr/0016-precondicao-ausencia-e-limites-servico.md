# 0016 — Precondição de ausência explícita e limites de serviço na porta física

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho

O endurecimento da revisão apontou duas lacunas no contrato físico:

1. `BackendPut` expressava ausência com dois booleanos (`if_none_match` para as duas áreas e um
   caso implícito para preparo em `Ready`), sem distinguir “quarentena vazia” de “namespace
   vazio”. A rotação em `Ready` precisava estagiar em quarentena sem sobrescrever um upload
   concorrente, mas sem falhar porque o próprio objeto `Ready` existe.
2. `StorageLimits` validava a configuração no boot, mas `put`/`head`/`delete`/`promote`/`list`/
   `quarantine` e as URLs assinadas não aplicavam os tetos de path, metadata e paginação ao
   pedido. Um chamador podia exceder `max_path_bytes`, `max_metadata_*` ou `max_list_limit`
   depois de `Storage::new`.

## Pedido

Fixar uma precondição de ausência fechada, exclusiva com `if_match`, e aplicar os limites de
serviço a toda entrada que chega à porta ou ao contrato de URLs, falhando fechado e de forma
determinística. O ajuste preserva a separação: o núcleo valida limites e regras de estado; o
backend mecânico só interpreta a precondição já traduzida.

## População afetada

Root/adaptador que escolhe `WritePrecondition` e opera rotação; backends mecânicos
(`MemoryBackend`, `DiskBackend`, `S3Backend`, `EncryptedBackend`) e seus testes de contrato;
consumidores que criam `StorageLimits` ou emitem URLs assinadas. Quem fica de fora: políticas
de autorização, conteúdo HTTP e limites de negócio do root.

## Oráculo

`derived`: testes de contrato (`tests/contract.rs`, `tests/contract/service_limits.rs`), testes
do backend em memória, suíte de `EncryptedBackend` e testes unitários S3. Os testes provam:

- `AbsencePrecondition::BothAreas` falha se quarentena ou ready existir;
- `QuarantineOnly` falha só com quarentena existente e permite rotação em `Ready`;
- combinar `if_match` com qualquer ausência devolve `ConfigInvalid`;
- `S3Backend` rejeita a precondição como `UnsupportedCapability`;
- path, metadata e listagem acima dos tetos do serviço devolvem `TooLarge` (ou stream de erro
  único na listagem), sem efeito parcial.

## Contraexemplo

- Trocar `QuarantineOnly` por `BothAreas` na rotação em `Ready`, com o objeto `Ready` presente:
  `rotation_accepts_previous_key_and_reencrypt_explicit` falha com `StateConflict`.
- Remover a validação de path antes de `head`/`delete`/`put`: asserção de `TooLarge` falha com
  `NotFound` ou gravação aceita.
- Remover `validate_metadata_limits` antes do `put`: metadata acima do teto do serviço é aceita.
- Devolver `Ok` em stream vazio para `ListOptions` acima de `max_list_limit`: asserção de
  `[Err(Error::TooLarge)]` falha.

## Alternativa real

1. **Manter dois booleanos e validar no chamador.** Conserva o struct, mas mantém a combinação
   contraditória possível e faz cada adaptador repetir a regra de exclusividade. Rejeitada: o
   contrato deve expressar a escolha e falhar no compilador.
2. **Aceitar a ausência só na quarentena como semântica de `if_none_match`.** Resolveria a
   rotação, mas quebraria `CreateOnly` após `promote` (o ready existente deixaria de bloquear) e
   contraria o texto do próprio `BackendPut`.
3. **Adicionar um método separado `put_if_absent_quarantine` à porta.** Aumentaria a superfície
   de três costuras e exigiria implementação em todo backend; o enum de precondição resolve o
   mesmo problema sem novo verbo.

## Consequências

`BackendPut` passa a carregar `absence: AbsencePrecondition`; `BackendPut.if_none_match` e o
campo temporário de quarentena saem sem alias. O `Storage` traduz `WritePrecondition` no
caminho público; a rotação de `EncryptedBackend` usa `QuarantineOnly` ao preparar troca em
`Ready`. `StorageLimits` ganha validação de serviço reutilizada por `put`/`head`/`delete`/
`promote`/`list`/`quarantine` e pelas URLs assinadas, mantendo `TooLarge` como erro observável
e sem estado parcial. O `S3Backend` continua sem escrita condicional e responde
`UnsupportedCapability`.
