//! Caso de uso `Storage::head`: observa estado lógico sem ler payload.

use commons_auy::auy_trace_result;

use crate::contract::{Error, ObjectInfo, ObjectPath};
use crate::storage::Storage;

impl Storage {
    /// Observa o objeto lógico atual pela precedência quarentena sobre ready.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::NotFound`] quando ausente nas duas áreas ou erro de backend.
    pub async fn head(&self, path: &ObjectPath) -> Result<ObjectInfo, Error> {
        auy_trace_result!(public, "storage", "storage.head", {
            let (_key, info, state) = self.locate(path).await?;
            Ok(Self::object_info(path.clone(), state, info))
        })
    }
}
