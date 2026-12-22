# ADRs — storage-auy

| ADR | Decisão | Status |
|---|---|---|
| [0000](0000-msrv-toolchain-1.100.md) | Toolchain 1.100.1 e uso de `std::mem::DropGuard`/tipos 1.100 | aceita |
| [0001](0001-urls-tokens-aead.md) | URLs opacas com AEAD, `TokenCodec` como terceira costura e relógio de parede explícito | aceita |
| [0002](0002-disco-capacidade-e-lock.md) | Disco confinado com `rustix` openat, arquivo-container hash-flat e lock `fs2` | aceita |
| [0003](0003-s3-cliente-e-rustfs.md) | Cliente `aws-sdk-s3` com `http-body` para streaming sem multipart e capabilities honestas | aceita |
| [0004](0004-extensao-digestao-sandbox.md) | Extensão opcional de digestão; worker concreto, sandbox fail-closed, sem nova porta | aceita |
| [0005](0005-encrypt-at-rest.md) | `EncryptedBackend` com PRF de nome físico, XChaCha20-Poly1305 por chunk, AAD/versão e rotação | aceita |
| [0006](0006-password-export.md) | Exportação ZIP AES-256 com senha opaca e aviso explícito de não equivalência at-rest | aceita |
| [0007](0007-porta-storage-backend.md) | Porta pública `StorageBackend` com orçamento de três costuras | aceita |
| [0008](0008-image-tool.md) | Ferramentas de imagem (`ffmpeg`/`ffprobe`), perfis AVIF/WebP/JPEG e relatório de qualidade | aceita |
| [0009](0009-audio-transcription.md) | Áudio Opus/Ogg e transcrição/legendas opcionais sem rede por padrão | aceita |
| [0010](0010-pdf-tool.md) | PDF via Ghostscript, perfis/validação explícitos e `Unverified` honesto | aceita |
| [0011](0011-sheets-html.md) | Planilhas via `calamine`/ZIP e HTML acessível com `html-auy` | aceita |
| [0012](0012-docs-sanitizer.md) | Conversão de documentos e sanitizador HTML server-side | aceita |
| [0013](0013-video-ffmpeg.md) | Vídeo com `ffmpeg`/`ffprobe`, WebM/MP4, poster e legendas | aceita |
| [0014](0014-zip-parser.md) | Parser ZIP bounded em processo, sem execução de entradas | aceita |
| [0015](0015-code-html.md) | HTML estático de código escapado, sem highlighter/execução em runtime | aceita |
| [0016](0016-precondicao-ausencia-e-limites-servico.md) | Precondição de ausência explícita no port e aplicação dos limites de serviço | aceita |
| [0017](0017-contagem-pdf-tolerante-e-falha-fechada.md) | Contagem de páginas PDF tolerante compartilhada e `max_pages` fail-closed | aceita |
| [0018](0018-promocao-idempotente-de-derivados.md) | `DigestWorker::promote_outputs` idempotente com reconferência de ETag/tamanho/digest | aceita |
| [0019](0019-metadados-de-apresentacao-por-tipo.md) | Metadados de apresentação por tipo: formato de origem, política de metadados e perfil PDF | aceita |
| [0020](0020-trace-com-saida-garantida-e-cobertura-total.md) | Trace com saída garantida em `?`/`return`, `required_ops` completo (189 ops), testes de captura/timing/custo/redação/fronteira e bench de overhead | aceita |
