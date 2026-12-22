//! Hash de saída de mídia (áudio/vídeo) sem confiar no stdout da ferramenta.

#![allow(
    clippy::redundant_pub_crate,
    reason = "módulo interno compartilhado entre áudio e vídeo; pub(crate) segue o padrão local"
)]

use sha2::{Digest, Sha256 as Sha256Hasher};
use tokio::fs::File;
use tokio::io::AsyncReadExt;

use crate::contract::Sha256;
use crate::digest_error::DigestError;
use crate::digest_workspace::Workspace;

/// Calcula tamanho e SHA-256 do arquivo de saída sem confiar no stdout da ferramenta.
pub(crate) async fn hash_output(
    workspace: &Workspace,
    file_name: &str,
) -> Result<(u64, Sha256), DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.media.hash", {
        hash_output_inner(workspace, file_name).await
    })
}

async fn hash_output_inner(
    workspace: &Workspace,
    file_name: &str,
) -> Result<(u64, Sha256), DigestError> {
    let mut file = File::from_std(workspace.open_output(file_name)?);
    let mut hasher = Sha256Hasher::new();
    let mut buffer = vec![0_u8; 65_536];
    let mut total = 0_u64;
    loop {
        let read = file.read(&mut buffer).await.map_err(DigestError::io)?;
        if read == 0 {
            break;
        }
        let Some(chunk) = buffer.get(..read) else {
            break;
        };
        let len = u64::try_from(chunk.len()).map_err(|_| DigestError::LimitExceeded)?;
        total = total.checked_add(len).ok_or(DigestError::LimitExceeded)?;
        hasher.update(chunk);
    }
    let digest: [u8; 32] = hasher.finalize().into();
    Ok((total, Sha256::from_bytes(digest)))
}
