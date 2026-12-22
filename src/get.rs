//! Caso de uso `Storage::get`: precedência, faixa e stream sem coleta.

use commons_auy::auy_trace_result;

use crate::contract::{Error, GetOptions, ObjectInfo, ObjectPath};
use crate::port::BodyStream;
use crate::storage::Storage;

impl Storage {
    /// Lê o objeto lógico atual; a política "só ready" pertence à emissão de URL/handler.
    ///
    /// # Errors
    ///
    /// Devolve erro de ausência, faixa, capacidade ou backend.
    pub async fn get(
        &self,
        path: &ObjectPath,
        opts: GetOptions,
    ) -> Result<(ObjectInfo, BodyStream<'_>), Error> {
        auy_trace_result!(public, "storage", "storage.get", {
            if opts.range.is_some() && !self.backend.capabilities().range {
                return Err(Error::UnsupportedCapability);
            }
            let (key, info, state) = self.locate(path).await?;
            if let Some(range) = opts.range {
                let end = range.end();
                if range.start() >= info.size || end > info.size {
                    return Err(Error::InvalidRange);
                }
            }
            let (info, stream) = auy_trace_result!(internal, "storage", "storage.get.stream", {
                self.backend.get(key, opts.range).await
            })?;
            Ok((Self::object_info(path.clone(), state, info), stream))
        })
    }
}
