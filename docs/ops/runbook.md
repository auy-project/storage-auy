# Runbook operacional — storage-auy

## Escopo e plano adversarial

Ativos: objetos de usuário em `quarantine/` (não servíveis) e `ready/` (servíveis apenas via
router/root), tokens AEAD de capability, credenciais do backend, temporários de staging e locks.

Ameaças consideradas: path traversal/symlink escape no disco, troca de arquivo entre scan e
`promote`, corrida de `CreateOnly`/`Match`, vazamento de token/path em log/erro, leitura de
quarentena por URL de cliente, endpoint S3 não TLS, credenciais em `Debug`, zip/prompt/command
injection no root. Controles: `ObjectPath` tipado, diretórios-capacidade `openat`+`NOFOLLOW`,
arquivo único com digest/cabeçalho validado, lock por path, `DropGuard`, AEAD com AAD de versão,
redação, `Capabilities` honestas e testes de contraexemplo.

## Rotina de órfãos (disco)

1. Pare escritores do store antes de qualquer varredura destrutiva.
2. Inspecione `.staging/` e `lock_dir/`; temporários só podem ser removidos quando não há
   processo ativo com o lock correspondente e a idade excede a janela operacional acordada.
3. Nunca mova arquivos entre `quarantine/` e `ready/` manualmente: `promote` observa ETag e é a
   única transição. Para bloqueio de emergência, quebre o acesso no router/root.
4. Registre incidente com horário, área, quantidade e hash de evidência, sem path de usuário em
   log comum.

## Rollback e incidentes

- **Objeto promovido indevidamente:** remova do `ready/` pelo fluxo de `Storage::delete`/root e
  reavalie o scanner; não apague metadata/auditoria do root.
- **Token/chave comprometidos:** rotacione o `Keyring` (nova chave ativa, anterior mantida só
  pelo TTL máximo) no root; invalide capabilities emitidas expondo novo `kid` e reduzindo TTL.
  Chaves antigas saem do keyring após o maior TTL permitido.
- **Disco cheio/corrupção:** pare o serviço; `head`/`list` rejeitam cabeçalho inválido sem
  panic; restaure do backup o volume inteiro preservando `quarantine/` + `ready/` consistentes.
  Não edite cabeçalho manualmente.
- **S3/RustFS:** credenciais vêm do root; nunca as imprima. Se o backend devolver timeout, o
  erro é `storage.timeout` (único retentável); `put` não é reenviado automaticamente pelo
  storage. Em falha de bucket/permissão, pare uploads e verifique política do bucket fora do
  adapter.
- **Publicação/artefato:** liberação exige `./tools/verify.sh` verde 2×, `cargo package --locked`,
  `cargo publish --dry-run --locked`, revisão humana, tag `v0.3.0` e `cargo publish --locked` com
  token do ambiente de release. Rollback de pacote usa versão anterior do crates.io e tag assinada
  anterior, nunca sobrescrita de tag. `.cargo/config.toml` impõe `min-publish-age = "7 days"` no
  crates.io; o `pkg.dry_run` local usa `CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE=allow` só para
  validar o pacote enquanto `html-auy 0.4.0` está dentro da quarentena — o release real espera a
  janela ou alinha a versão a uma dependência elegível.

## Digestão, sandbox e `encrypt-at-rest`

- **Sandbox/ferramenta:** wrapper (`bwrap`), binário, SHA-256 e versão são conferidos pelo root;
  ausência/divergência retorna `digest.sandbox_unavailable`/`digest.tool_failed` sem execução
  direta. Não relaxe para "rodar sem sandbox"; atualize `ToolConfig`/`SandboxConfig` e a evidência.
- **Worker/lease:** `DigestWorker` não faz retry automático; o root elege lease, chama
  `execute`, reconcilia `DigestOutcome`/`DigestWarning` e promove derivados da quarentena somente
  após scan/política. Saídas conflitantes (`digest.output_conflict`) não sobrescrevem.
- **Temporários:** workspace do worker fica sob diretório dedicado e é limpo em sucesso/erro/
  cancelamento; após crash, sweep remove apenas workspaces órfãos sem processo/lease ativo.
- **Senha de exportação:** nunca logue/armazene a senha; ela é opaca e o ZIP AES-256 é
  compatibilidade de troca, não proteção at-rest do store. Rotação/descarte de segredo é do root.
- **`encrypt-at-rest`:** perda de chave ativa/anterior impede leitura; rotação usa
  `EncryptedBackend::reencrypt`/`EncryptedKeyring::with_previous` sob janela controlada. Em
  `Ready` a rotação usa estágio em quarentena + `promote` com reconferência de ETag (janela de
  corrida residual documentada na ADR 0005); não mova blobs manualmente.
- **Validação:** `Unverified`/`ValidationFailed` nunca viram "conforme" por conveniência; o root
  decide aceitar/rejeitar e registra o motivo com o validador independente (ex.: veraPDF).

## Diagnóstico mínimo

```sh
./tools/verify.sh          # catálogo de gates; falha se algum gate obrigatório falhar
python3 tools/gen_boundaries.py --check
bash tools/check_instrumentation.sh --self-test
```

S3/RustFS real: variáveis `STORAGE_S3_TEST_*` lidas apenas no teste `ignored`
`tests/s3.rs::s3_roundtrip_against_explicit_rustfs`; sem serviço, registrar `not_run` em
`docs/evidence/s3-rustfs.md`.
