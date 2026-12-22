//! Caso de uso `Storage::promote`: transição observada de quarentena para ready.

use commons_auy::auy_trace_result;

use crate::contract::{Error, Etag, ObjectInfo, ObjectPath, ObjectState};
use crate::port::{BackendArea, BackendKey};
use crate::storage::Storage;

impl Storage {
    /// Promove a quarentena observada para ready; exige ETag observado.
    ///
    /// # Errors
    ///
    /// Devolve conflito, ausência, capacidade não suportada ou erro de backend.
    pub async fn promote(&self, path: &ObjectPath, observed: &Etag) -> Result<ObjectInfo, Error> {
        auy_trace_result!(public, "storage", "storage.promote", {
            self.limits.validate_path(path)?;
            if !self.backend.capabilities().conditional_write {
                return Err(Error::UnsupportedCapability);
            }
            let from = BackendKey::new(BackendArea::Quarantine, path.clone());
            let to = BackendKey::new(BackendArea::Ready, path.clone());
            let info = auy_trace_result!(internal, "storage", "storage.promote.fence", {
                self.backend.promote(from, to, observed.clone()).await
            })?;
            Ok(Self::object_info(path.clone(), ObjectState::Ready, info))
        })
    }
}
