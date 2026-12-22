# Matriz de aceitação — storage-auy (etapas 0–5)

| Capacity/feature | Comando | Esperado |
|---|---|---|
| Core sem features | `cargo test --no-default-features --locked` | `pass` |
| Tudo habilitado | `cargo test --all-features --locked` | `pass` (S3 real `ignored`) |
| UI compile-fail/pass (núcleo) | `cargo test --test ui --all-features --locked` | `pass` |
| UI compile-fail/pass (digestão) | `cargo test --test ui_digest --all-features --locked` | `pass` |
| Disco | `cargo test --all-features --test disk` | `pass` |
| S3 offline | `cargo test --all-features --test s3` | `pass`; integração `ignored` |
| S3/RustFS real | `cargo test --all-features --test s3 -- --ignored` com `STORAGE_S3_TEST_*` | `not_run` sem serviço |
| Instrumentação | `bash tools/check_instrumentation.sh --self-test && bash tools/check_instrumentation.sh` | `pass` |
| Contratos de fronteira | `python3 tools/gen_boundaries.py --check` | `pass` |
| Tamanho | `bash tools/check_file_length.sh .` | `pass` |
| Features isoladas | `cargo check --no-default-features --locked --features <feature>` para as 16 features | `pass` |
| Isolamento do digest | `! cargo tree --no-default-features --features digest -e normal \| grep -E ' (calamine\|zip\|html-auy\|aws-sdk-s3) v'` | `pass` |
| Digestão/imagem/áudio/PDF/planilha/vídeo/docs/zip/código | testes de cada fatia em `tests/digest_*.rs` (all-features) | `pass`; ferramentas reais `#[ignore]` sob demanda |
| `encrypt-at-rest` | `cargo test --all-features --test encrypt_at_rest` | `pass` Memory/Disk; S3 real `not_run` |
| Exportação com senha | `cargo test --all-features --test digest_export` | `pass`; `7z` externo `#[ignore]` passou localmente |
| PDF fail-closed + promoção idempotente | `cargo test --all-features --test digest_pdf_pages --test digest` | `pass`; `promote_outputs` e `max_pages` fechado |
| Pacote | `cargo package --allow-dirty --locked` | `pass` local; CI sem dirty |
