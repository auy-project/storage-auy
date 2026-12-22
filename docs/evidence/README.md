# Evidência — storage-auy

| Área | Estado | Artefato |
|---|---|---|
| Contrato/UI/unitário/integração/features | `pass` (execução local; ver [`verify.md`](verify.md)) | `./tools/verify.sh`, `tests/ui*` |
| S3/RustFS real | `not_run` (sem serviço) | [`s3-rustfs.md`](s3-rustfs.md) |
| Imagem (`digest-image`) | `pass` (fakes+sandbox; smoke real `#[ignore]` passou localmente) | [`image.md`](image.md) |
| Áudio/transcrição (`digest-audio`, `digest-ai-transcribe`) | `pass` (fakes+sandbox; FFmpeg real; provedor IA real `not_run`) | [`audio.md`](audio.md) |
| PDF (`digest-pdf`) | `pass` (fakes+Ghostscript real, contagem fail-closed; veraPDF/PDF-UA real `not_run`) | [`pdf.md`](pdf.md) |
| Planilhas (`digest-sheets`) | `pass` (offscreen; navegador/AT/Office `not_run`) | [`sheets.md`](sheets.md) |
| Documentos (`digest-docs`) | `pass` (sanitizador/offline; LibreOffice real `#[ignore]` não executado) | [`docs.md`](docs.md) |
| Vídeo (`digest-video`) | `pass` (fakes+sandbox; FFmpeg real `#[ignore]` passou localmente) | [`video.md`](video.md) |
| ZIP (`digest-zip`) | `pass` (parser bounded; fuzz/leitor externo `not_run`) | [`zip.md`](zip.md) |
| Código (`digest-code`) | `pass` (estático escapado; navegador/AT `not_run`) | [`code.md`](code.md) |
| Criptografia em repouso (`encrypt-at-rest`) | `pass` Memory/Disk; S3 real `not_run`; sem benchmark | [`encrypt-at-rest.md`](encrypt-at-rest.md) |
| Exportação com senha (`digest-password-export`) | `pass` local + `7z` real; auditoria externa `not_run` | [`password-export.md`](password-export.md) |
| Overhead/benchmarks | `pass` (medição local; metas ligadas >3% registradas) | [`overhead.md`](overhead.md) |
| Validador PDF/UA real, provedor IA real, revisão manual navegador/AT | `not_run` | registrado por fatia e no `verify.sh` |
| MAIA `repo verify` | `not_run` (CLI ausente) | — |
