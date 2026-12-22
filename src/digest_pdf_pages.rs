//! Contagem conservadora de páginas PDF por objetos `/Type /Page` na saída/entrada.
//!
//! Streams comprimidos/object streams não são interpretados: quando nenhum objeto
//! `/Type /Page` é observável a função devolve `None`, nunca `0`. O resultado é
//! compartilhado entre `digest-pdf` e `digest-docs`.

#![allow(
    clippy::redundant_pub_crate,
    reason = "helper privado da crate chamado pelos adaptadores de feature"
)]

/// Conta objetos `/Type /Page` tolerando espaços ou ausência deles após `/Type`.
///
/// Retorna `None` quando nenhum objeto de página é observável; não inventa zero.
pub(crate) fn pdf_page_count(bytes: &[u8]) -> Option<u32> {
    const TYPE_NEEDLE: &[u8] = b"/Type";
    const PAGE_NEEDLE: &[u8] = b"/Page";
    let mut count = 0_u32;
    let mut index = 0_usize;
    while let Some(slice) = bytes.get(index..) {
        let Some(offset) = slice
            .windows(TYPE_NEEDLE.len())
            .position(|window| window == TYPE_NEEDLE)
        else {
            break;
        };
        let mut probe = index
            .saturating_add(offset)
            .saturating_add(TYPE_NEEDLE.len());
        while matches!(bytes.get(probe), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            probe = probe.saturating_add(1);
        }
        let end = probe.saturating_add(PAGE_NEEDLE.len());
        if bytes.get(probe..end) == Some(PAGE_NEEDLE)
            && !bytes
                .get(end)
                .copied()
                .is_some_and(|byte| byte.is_ascii_alphanumeric())
        {
            count = count.saturating_add(1);
        }
        index = end.max(index.saturating_add(1));
    }
    (count > 0).then_some(count)
}
