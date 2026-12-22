# 0009 — Áudio `Opus` com `ffmpeg`/`ffprobe` em sandbox e transcrição por provider explícito

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E2

## Gatilho

A etapa 5.4 entrega `digest-audio` e `digest-ai-transcribe`: recodificação de áudio para
`Ogg/Opus` e `WebM/Opus`, metadados de apresentação puros, faixas acessíveis e transcrição
opcional. O núcleo do storage não pode carregar codecs por FFI nem rede/credenciais, e o
texto de transcrição é dado não confiável. É preciso fixar codec, ferramenta, política de
metadados, provider, privacidade, limites e prova de remoção.

## Pedido

“`AudioRecipe` explícita: saída `OggOpus` (e `WebmOpus` se pedido), taxa de amostra/canais/
bitrate ou VBR explícitos, limite de duração/tamanho, política de metadados; sem upscale de
áudio; biblioteca/ferramenta fixada por versão.” “Transcrição é feature separada e nunca
implícita: `TranscriptionConfig` exige provedor concreto, idioma/política de privacidade,
timeout/limite, egress permitido e `TranscriptionPolicy::Require|BestEffort` explícito.”
“Texto da IA é dado não confiável, escapado/limitado, sem HTML ativo; timestamps validados/
ordenados; VTT gerado com cabeçalho e cues sanitizados.”

## População afetada

Consumidores do root/`template-auy` que montam `<audio>`/`<track>`/transcrição acessível a
partir de `AudioSet`/`MediaTrack`; operadores que configuram `DigestConfig`, `ToolConfig` e
sandbox; mantenedores do worker. Quem precisa de players antigos, codecs fora de `Opus` ou
transcrição HTTP gerenciada pelo crate fica fora desta decisão e depende de política do root.

## Oráculo

`derived`: contrato `AudioSet`/`MediaTrack`/`BuiltOutput` em `digest_presentation`, testes
`tests/digest_audio.rs` e `tests/digest_audio_transcribe.rs`, e os gates de limite, escape,
sandbox e privacidade. `docs/evidence/audio.md` registra o que rodou e o que é `not_run`.

## Contraexemplo

- Container não pedido aparece na saída, ou nome original entra em path/argumento.
- `max_duration_ms` excedido ou entrada malformada é aceita.
- Política de metadados implícita ou `Strip` não passa `-map_metadata -1`.
- Provider falha sob `Require` e ainda publica derivado parcial; ou `BestEffort` falha o job
  em vez de registrar `digest.transcription_failed` e entregar o áudio.
- Provider sem `ToolConfig` é executado, ou o crate tenta rede sozinho.
- Cue com `<script>`, `&`, `<`, `>`, `-->` ou controle sai sem escape; timestamps fora de
  ordem ou acima do limite de caracteres são aceitos.
- Erro/`Debug`/aviso expõe áudio, transcript, PII ou stderr do provider.
- Derivado sai fora de `Quarantined` ou com path fora de `digest/<fingerprint>/audio/...`.

## Alternativa real

1. **FFI direto de `libopus`/`libavformat`**: evita processo externo, mas exige `unsafe`/FFI
   e bibliotecas de sistema no crate, contrariando `#![forbid(unsafe_code)]` e o orçamento de
   costuras; auditoria de memória/ABI fica no nosso código.
2. **Cliente HTTP de transcrição no crate**: simplifica o composition root, mas coloca rede,
   TLS, retry e credenciais no storage, violando “sem rede por padrão” e a fronteira de PII.
3. **Somente `WebVTT` e sem política de falha**: reduz superfície, mas não atende áudio com
   transcrição textual/Markdown nem a distinção explícita entre obrigatório e best-effort.

## Escolha

- **Codec/ferramenta:** `Ogg/Opus` (variante `ogg-opus`, `.opus`, `audio/ogg`) e `WebM/Opus`
  explícito (`webm-opus`, `.webm`, `audio/webm`) via `ffmpeg` com `libopus`, `-vn`,
  `-ar`, `-ac`, `-b:a`, `-vbr on|off` e `-f ogg|webm`. `ffprobe` mede `format=duration`
  antes de qualquer encode. Ambos são papéis de `ToolConfig` (programa absoluto, versão,
  SHA-256, prazo, `version_arg`), executados pelo runner fail-closed (`bwrap`, sem shell,
  `env_clear`, sem rede por padrão, stdout limitado, timeout e kill de grupo). Entrada é
  sempre `input.bin` relativo; saídas usam nomes fixos internos.
- **Receita explícita:** `AudioRecipe::new(containers, sample_rate, channels, bitrate_kbps,
  vbr, max_duration_ms, metadata_policy)` valida containers não vazios/únicos, taxa
  `Opus` (8000/12000/16000/24000/48000), canais 1/2, bitrate 6..=510 kbps, duração
  1..=86_400_000 ms e política de metadados. Sem `Default`; `AudioMetadataPolicy::Strip`
  emite `-map_metadata -1` e `Preserve` emite `-map_metadata 0`. `AudioRecipe` expõe
  constantes `METADATA_STRIP`/`METADATA_PRESERVE` e campos públicos explícitos.
- **Limites e erros:** duração acima de `max_duration_ms` devolve `LimitExceeded`; probe
  inválido/zero, entrada malformada ou `ffprobe` falhando devolvem `InputInvalid`; ausência
  de papel `ffmpeg`/`ffprobe` devolve `UnsupportedInput`; divergência de hash/versão segue o
  runner (`ToolVersionMismatch`/`SandboxUnavailable`). Saída vazia vira `ValidationFailed`.
  `ValidationReport` é `Unverified` (sem validador independente de codec/container).
- **Transcrição:** somente com `digest-ai-transcribe` e `AudioRecipe.transcription: Some`.
  `TranscriptionConfig` exige `policy`, `provider`, `language` (`BCP-47` simplificado),
  `label` e `max_chars` (1..=8000); sem credenciais e sem `Default`. Provider concreto é
  `TranscriptionProvider::Command { role }`, um papel de `ToolConfig`; o crate não tem
  cliente de rede. O provider recebe `--input input.bin --language <idioma>` e devolve
  `WebVTT` ou texto puro no stdout limitado; stdout bruto é zerado (`zeroize`) após o parse.
- **Política de falha:** `Require` transforma falha/ausência do provider ou VTT inválido em
  `DigestError::TranscriptionFailed` sem publicar nada (worker limpa o workspace);
  `BestEffort` registra `DigestWarning { code: "digest.transcription_failed" }` e entrega o
  áudio. Erros de infraestrutura (`SandboxUnavailable`, I/O) não são mascarados.
- **Saída sanitizada:** `WebVTT` é sempre gerado (`transcript.vtt`, `text/vtt`); `SRT`,
  texto e `Markdown` só quando pedidos em `transcript_formats`. Timestamps são validados
  (`HH:MM:SS.mmm`/`MM:SS.mmm`), ordenados e não sobrepostos; blocos `STYLE`/`REGION` são
  rejeitados e `NOTE` ignorado. Controles são removidos, `&`/`<`/`>` escapados, total
  limitado a `max_chars` e 1024 cues; `Markdown` escapa meta-caracteres. `MediaTrack` expõe
  `variant`, `kind` (`Captions` para VTT, `Subtitles` para SRT, `Transcript` para
  texto/Markdown), `language`, `label` e `format`.
- **Quarentena e privacidade:** todos os derivados entram em `Storage` quarentena via CAS
  com path server-generated `digest/<plan_fingerprint>/audio/<variant>.<ext>`; nunca há nome
  original. `DigestError`/`Debug`/avisos não carregam áudio, transcript, PII, path ou stderr;
  provider/modelo/versão vêm do `ToolConfig` do root e a política de retenção/egress é do
  root.

## Consequência

Fica mais fácil auditar codec/ferramenta (hash/versão/args fixos), trocar provider sem
mudar o crate e consumir metadados puros no root. Fica proibido: usar shell/`PATH` herdado,
argumentos com nome original, rede implícita, credenciais na receita, HTML ativo no VTT ou
publicar derivado fora de quarentena. Gates: `tests/digest_audio.rs` e
`tests/digest_audio_transcribe.rs` cobrem containers, limites, metadados, tracks, políticas,
rede/ausência de provider, escape/ordem de VTT, privacidade e quarentena; teste real de
`ffmpeg`/`ffprobe` é `#[ignore]` e registrado em `docs/evidence/audio.md`.

## Não provado

Bit-exatidão entre versões de `ffmpeg`/`libopus` não é prometida; validação independente de
container/codec fica `Unverified`; provider HTTP real (TLS/egress/retenção) é
responsabilidade do root e não é testado aqui; leitura por leitor de tela/AT e reprodução
em players reais dependem de revisão manual no consumidor.

## Gatilho de reavaliação

Novo codec/container, mudança relevante de licença/versão do `ffmpeg`/`libopus`, necessidade
de transcrição com rede dentro do crate, aumento de limites de duração/transcrição, ou
surgimento de validador independente de áudio/VTT.
