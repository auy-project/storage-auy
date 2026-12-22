# 0001 — URLs assinadas opacas, AEAD e `TokenCodec`

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho
O contrato exige capability URLs limitadas a operação/path/expiração/limite, sem path legível e
sem `admin`, e o núcleo precisa ser determinístico para expiração e validação.

## Pedido
"URL assinada é opaca de verdade", "quem valida o efeito" e "sem defaults silenciosos".

## População afetada
Root que emite/valida URLs e clientes que portam tokens; operadores que rotacionam chaves.
Consumidor não escolhe código AEAD nem lê claims sem passar pela porta.

## Oráculo
`derived`: testes de `links.rs`/`urls.rs`, UI de tipos opaco/privado e `Error::TokenInvalid`.

## Contraexemplo
Token base64 com path legível, ou token de download aceito num PUT, ou `claims` imprimindo token
em `Debug`.

## Alternativa real
`base64url(payload).hmac` com relógio global: mais simples, porém vaza path e dificulta rotação
e expiração determinística; HMAC não esconde claims.

## Escolha
`TokenCodec` é porta pública (terceira costura, junto de `StorageBackend`/`WallClock`).
`AeadTokenCodec` usa XChaCha20-Poly1305 com AAD fixo de versão, nonce explícito, `Keyring` com
`kid` atual/anterior, limites de token antes do decode, `Debug` redigido e zeroize. `WallClock`
é relógio de parede injetado; `telemetry::Clock` continua só para spans.

## Consequência
Tokens são opacos e vinculados a `TokenOp`, `ObjectPath`, `UnixTime` e `max_size`; operação
divergente falha antes do I/O. Gate: `cargo test --all-features --test urls` e UI.

## Não provado
Não há revogação online nem proteção contra vazamento por histórico/Referer (política de
cache/edge é do root). Chave real e HSM ficam fora do crate.

## Gatilho de reavaliação
Necessidade de revogação antes do TTL, troca de primitiva AEAD ou novo protocolo de token.
