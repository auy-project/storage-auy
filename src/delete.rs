//! Caso de uso `Storage::delete`: remove só a área lógica atual.

use commons_auy::auy_trace_result;

use crate::contract::{Error, ObjectPath};
use crate::storage::Storage;

impl Storage {
    /// Remove o objeto lógico atual; ausente é `Ok(())` idempotente.
    ///
    /// # Errors
    ///
    /// Propaga erro do backend que não seja ausência.
    pub async fn delete(&self, path: &ObjectPath) -> Result<(), Error> {
        auy_trace_result!(public, "storage", "storage.delete", {
            let key = match self.locate(path).await {
                Ok((key, _info, _state)) => key,
                Err(Error::NotFound) => return Ok(()),
                Err(error) => return Err(error),
            };
            match self.backend.delete(key).await {
                Ok(()) | Err(Error::NotFound) => Ok(()),
                Err(error) => Err(error),
            }
        })
    }
}
