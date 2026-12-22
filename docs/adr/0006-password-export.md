# 0006 — Exportação ZIP AES-256 compatível com senha de abertura

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho
A fatia 5.2 (`digest-password-export`) precisa entregar um arquivo baixável que abra com senha em
leitores comuns, sem criptografia caseira, sem guardar senha/recuperação e sem confundir esse
arquivo com a cifra em repouso de `encrypt-at-rest`.

## Pedido
"`PasswordExportRecipe` + `ExportPassword` opaco (sem `Debug`/`Display`/`Clone`; `try_new` rejeita
vazio; zeroize) e formato explícito `PasswordExportFormat::ZipAes256`; biblioteca padrão de ZIP AES
(ADR 0006), sem cripto caseira; ... senha nunca em metadata/nome/log/span/manifesto/URL/DB; ...
Limite de garantia: ZIP AES-256 é compatibilidade, com KDF legado fraco contra ataque offline; não
substitui `encrypt-at-rest` nem promete senha forte. ... nunca guardar senha/recuperação."

## População afetada
Root e consumidores que oferecem exportação protegida por senha; usuários que baixam o arquivo e
dependem de interoperabilidade; operadores que precisam decidir quando o arquivo é adequado para
conteúdo sensível. Quem espera garantia de cifra em repouso fica explicitamente de fora nesta
decisão e continua usando `encrypt-at-rest`.

## Oráculo
`derived`: testes `tests/digest_export.rs`, leitura independente com `7z` em
`tests/digest_export_external.rs` (executada localmente; `not_run` fora de host com 7z) e revisão
da superfície pública. Não prova força contra ataque offline nem interoperabilidade com todos os
leitores do mercado.

## Contraexemplo
Deve falhar: senha aparecendo em `Debug`/`Display`/erro/nome/path/metadados/arquivo; `ExportPassword`
com `Clone`, `Debug`, `Default` ou `From<&str>`; receita com `Default`; arquivo sem AES-256 ou com
nome de entrada original; saída publicada fora de quarentena; `ValidationReport::Validated` ou
`NotApplicable`; texto afirmando equivalência com `encrypt-at-rest`; arquivo parcial deixado após
limite/cancelamento; senha vazia ou acima de 256 bytes aceita; `try_new` ecoando o segredo no erro.

## Alternativa real
Usar `ZipCrypto` legado seria mais simples e universal, mas é quebrado por ataque conhecido; usar
um container 7z/AES reduziria a compatibilidade de leitores e exigiria formato próprio; usar apenas
`encrypt-at-rest` não entrega um arquivo portátil que o usuário abra com senha; implementar cripto
caseira no storage está descartado por política do projeto.

## Escolha
`ExportPassword` encapsula o segredo em `Zeroizing<String>` sem `Debug`/`Display`/`Clone`/`Default`
e sem `From<&str>`; `try_new` rejeita vazio e acima de 256 bytes; a exposição é `pub(crate)` e só o
escritor ZIP acessa. `PasswordExportRecipe::new(PasswordExportFormat::ZipAes256, ExportPassword)`
é a única receita; `Debug` mostra `password: "<redacted>"`. A saída usa `zip 9.1` com
`aes-crypto`: WinZip AE-2, AES-256, sal aleatório de 16 bytes por arquivo, chave derivada por
PBKDF2-HMAC-SHA1 com 1000 iterações e autenticação HMAC-SHA1-80, conforme o padrão WinZip;
compressão `Stored`; entrada única genérica `content.bin`; arquivo fixo `export.zip` no workspace.

O plano e o descritor incluem formato, parâmetros públicos e nome da entrada, nunca a senha; o path
publicado é `digest/<plan_fingerprint>/password-export/export.zip`, variante `export`, extensão
`zip`, mídia `application/zip`, em quarentena via CAS. A apresentação é
`PresentationMetadata::PasswordExport(PasswordExportSet { format: "zip-aes256", entry_count: 1,
bytes, digest })`. A validação é sempre `ValidationReport::unverified(...)` com limitação explícita
sobre KDF legado, compatibilidade e não equivalência a `encrypt-at-rest`. A entrada é lida em
stream limitado por `max_input_bytes`; qualquer escrita além de `max_output_bytes` aborta antes de
publicar; erro/cancelamento remove o parcial e o `Workspace` em `Drop` limpa o diretório. Senha não
é armazenada, registrada, recuperada nem incluída em fixture.

## Consequência
Arquivos abrem em leitores que suportam WinZip AES-256 (validado com `7z` local e com o leitor do
crate `zip`), sem criar dialeto próprio. O arquivo não é adequado como garantia forte contra
ataque offline, não esconde metadados estruturais do ZIP (tamanhos; aqui só há nome genérico) e não
substitui `encrypt-at-rest`. Por causa do sal aleatório, os bytes não são determinísticos entre
execuções; repetir o mesmo plano após uma publicação divergente falha com `OutputConflict` em vez
de sobrescrever. Um formato mais forte exige ADR próprio e não pode reutilizar criptografia
caseira.

## Não provado
Interoperabilidade com leitores além de `7z 26.06` e do leitor `zip` não foi medida; força do KDF
contra ataque offline moderno não é protegida por esta decisão; UX de senha, rate limit e quota
ficam no root. A validação permanece `Unverified` por desenho.

## Gatilho de reavaliação
Mudança de requisito que peça resistência offline forte ou troca do formato/KDF; atualização do
crate `zip` que altere sal/KDF/AE-2; necessidade de múltiplas entradas, compressão ou tamanhos
acima dos limites atuais; reclamação de interoperabilidade com um leitor real.
