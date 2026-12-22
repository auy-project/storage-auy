//! Fachada de casos de uso do armazenamento.

use std::sync::Arc;

use commons_auy::auy_trace;

use crate::contract::{Capabilities, Error, ObjectInfo, ObjectPath, ObjectState, StorageLimits};
use crate::port::{BackendArea, BackendInfo, BackendKey, StorageBackend};

/// Serviço de armazenamento: dono de quarentena, precedência de estado e limites.
#[derive(Clone)]
pub struct Storage {
    pub(crate) backend: Arc<dyn StorageBackend>,
    pub(crate) limits: StorageLimits,
}

impl Storage {
    /// Monta o serviço sobre backend já aberto e limites explícitos; sem I/O.
    #[must_use]
    pub fn new(backend: Arc<dyn StorageBackend>, limits: StorageLimits) -> Self {
        auy_trace!(public, "storage", "storage.service.new", {
            Self { backend, limits }
        })
    }

    /// Capacidades declaradas pelo backend, delegadas sem inferência.
    #[must_use]
    pub fn capabilities(&self) -> Capabilities {
        auy_trace!(public, "storage", "storage.service.capabilities", {
            self.backend.capabilities()
        })
    }

    /// Limites validados do serviço.
    #[must_use]
    pub const fn limits(&self) -> &StorageLimits {
        &self.limits
    }

    pub(crate) async fn locate(
        &self,
        path: &ObjectPath,
    ) -> Result<(BackendKey, BackendInfo, ObjectState), Error> {
        traced_async!(internal, "storage", "storage.service.locate", {
            self.limits.validate_path(path)?;
            let quarantine_key = BackendKey::new(BackendArea::Quarantine, path.clone());
            match self.backend.head(quarantine_key.clone()).await {
                Ok(info) => Ok((quarantine_key, info, ObjectState::Quarantined)),
                Err(Error::NotFound) => {
                    let ready_key = BackendKey::new(BackendArea::Ready, path.clone());
                    match self.backend.head(ready_key.clone()).await {
                        Ok(info) => Ok((ready_key, info, ObjectState::Ready)),
                        Err(Error::NotFound) => Err(Error::NotFound),
                        Err(error) => Err(error),
                    }
                }
                Err(error) => Err(error),
            }
        })
    }

    pub(crate) fn object_info(
        path: ObjectPath,
        state: ObjectState,
        info: BackendInfo,
    ) -> ObjectInfo {
        ObjectInfo {
            path,
            etag: info.etag,
            size: info.size,
            state,
            digest: info.digest,
            last_modified: info.last_modified,
            media_type: info.media_type,
            metadata: info.metadata,
        }
    }
}
