//! Rotação explícita de chaves com re-cifra condicional/CAS.

use bytes::Bytes;
use commons_auy::auy_trace_result;
use sha2::{Digest, Sha256 as Sha256Hasher};

use crate::contract::{Error, Etag, Metadata, ObjectPath, Sha256};
use crate::port::{AbsencePrecondition, BackendArea, BackendKey, BackendPut, Body};

use super::{EncryptedBackend, EncryptedKeyring, crypto, stream};

impl EncryptedBackend {
    /// Re-cifra explicitamente um objeto sob `new_keyring` com troca condicional/CAS.
    ///
    /// Na quarentena a troca usa `if_match` no ETag interno observado. Em `Ready`, o port
    /// atual não oferece CAS direto nessa área; o objeto é re-cifrado em quarentena e
    /// promovido com o ETag do novo container, recusando se houver quarentena concorrente.
    ///
    /// # Errors
    ///
    /// Devolve erro sanitizado de leitura, integridade, capacidade ou conflito de estado.
    pub async fn reencrypt_object(
        &self,
        area: BackendArea,
        path: ObjectPath,
        new_keyring: EncryptedKeyring,
    ) -> Result<(), Error> {
        auy_trace_result!(public, "storage", "storage.encrypt_at_rest.reencrypt", {
            self.reencrypt_inner(area, path, new_keyring).await
        })
    }

    async fn reencrypt_inner(
        &self,
        area: BackendArea,
        path: ObjectPath,
        new_keyring: EncryptedKeyring,
    ) -> Result<(), Error> {
        if !self.inner.capabilities().conditional_write {
            return Err(Error::UnsupportedCapability);
        }
        let opaque = crypto::opaque_id(&self.config, &path)?;
        let key = BackendKey::new(area, opaque.clone());
        let (old_info, stream) = self.inner.get(key.clone(), None).await?;
        let mut reader = stream::StreamReader::new(stream);
        let expected = crypto::ExpectedPath(Some(&path));
        let opened = crypto::open_from_reader(&mut reader, &self.config, &opaque, expected).await?;
        let plain = stream::decrypt_all_from_reader(&mut reader, &opened, &self.config).await?;
        let size = u64::try_from(plain.len()).map_err(|_| Error::TooLarge)?;
        let digest_bytes: [u8; 32] = Sha256Hasher::digest(&plain).into();
        let digest = Sha256::from_bytes(digest_bytes);
        if digest != opened.header.digest {
            return Err(Error::IntegrityMismatch);
        }
        let header = crypto::Header {
            path,
            size,
            chunk_bytes: self.config.chunk_bytes,
            digest,
            media_type: opened.header.media_type,
            metadata: opened.header.metadata,
        };
        let container = crypto::encrypt_container(&new_keyring, &opaque, &header, &plain)?;
        let container_len = u64::try_from(container.len()).map_err(|_| Error::TooLarge)?;
        match area {
            BackendArea::Quarantine => {
                let opts = BackendPut {
                    media_type: None,
                    metadata: Metadata::empty(),
                    if_match: Some(old_info.etag),
                    absence: AbsencePrecondition::None,
                    expected_size: Some(container_len),
                    expected_digest: None,
                };
                self.inner
                    .put(key, Body::from_bytes(Bytes::from(container)), opts)
                    .await
                    .map(|_| ())
                    .map_err(map_rotation_conflict)
            }
            BackendArea::Ready => {
                self.reencrypt_ready(key, &opaque, old_info.etag, container)
                    .await
            }
        }
    }

    async fn reencrypt_ready(
        &self,
        ready_key: BackendKey,
        opaque: &ObjectPath,
        old_inner_etag: Etag,
        container: Vec<u8>,
    ) -> Result<(), Error> {
        let container_len = u64::try_from(container.len()).map_err(|_| Error::TooLarge)?;
        let quarantine_key = BackendKey::new(BackendArea::Quarantine, opaque.clone());
        match self.inner.head(quarantine_key.clone()).await {
            Ok(_) => return Err(Error::StateConflict),
            Err(Error::NotFound) => {}
            Err(error) => return Err(error),
        }
        match self.inner.head(ready_key.clone()).await {
            Ok(info) if info.etag == old_inner_etag => {}
            Ok(_) => return Err(Error::StateConflict),
            Err(error) => return Err(error),
        }
        let put_opts = BackendPut {
            media_type: None,
            metadata: Metadata::empty(),
            if_match: None,
            absence: AbsencePrecondition::QuarantineOnly,
            expected_size: Some(container_len),
            expected_digest: None,
        };
        let staged = self
            .inner
            .put(
                quarantine_key.clone(),
                Body::from_bytes(Bytes::from(container)),
                put_opts,
            )
            .await
            .map_err(map_rotation_conflict)?;
        match self.inner.head(ready_key.clone()).await {
            Ok(info) if info.etag == old_inner_etag => {}
            Ok(_) | Err(Error::NotFound) => {
                self.discard_staged(&quarantine_key, &staged.etag).await;
                return Err(Error::StateConflict);
            }
            Err(error) => {
                self.discard_staged(&quarantine_key, &staged.etag).await;
                return Err(error);
            }
        }
        self.inner
            .promote(quarantine_key, ready_key, staged.etag)
            .await
            .map(|_| ())
            .map_err(map_rotation_conflict)
    }

    async fn discard_staged(&self, quarantine_key: &BackendKey, etag: &Etag) {
        if let Ok(info) = self.inner.head(quarantine_key.clone()).await
            && info.etag == *etag
        {
            // Conflito concorrente já impede a promoção; limpeza é melhor esforço.
            let _cleanup: Result<(), Error> = self.inner.delete(quarantine_key.clone()).await;
        }
    }
}

fn map_rotation_conflict(error: Error) -> Error {
    match error {
        Error::PreconditionFailed | Error::StateConflict => Error::StateConflict,
        other => other,
    }
}
