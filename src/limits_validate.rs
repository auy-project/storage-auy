//! Validação de limites de serviço aplicada a paths, metadata e paginação.

use crate::error::Error;
use crate::limits::{ListOptions, StorageLimits};
use crate::meta::Metadata;
use crate::path::ObjectPath;

impl StorageLimits {
    /// Rejeita path lógico acima do teto configurável do serviço.
    pub(crate) fn validate_path(&self, path: &ObjectPath) -> Result<(), Error> {
        traced_sync!(internal, "storage", "storage.limits.validate_path", {
            if path.as_str().len() > self.max_path_bytes() {
                return Err(Error::TooLarge);
            }
            Ok(())
        })
    }

    /// Rejeita metadata acima dos tetos configuráveis do serviço.
    pub(crate) fn validate_metadata_limits(&self, metadata: &Metadata) -> Result<(), Error> {
        traced_sync!(internal, "storage", "storage.limits.validate_metadata", {
            if metadata.len() > self.max_metadata_entries() {
                return Err(Error::TooLarge);
            }
            let mut total = 0_usize;
            for (key, value) in metadata.entries() {
                total = self.metadata_total(total, key, value)?;
            }
            Ok(())
        })
    }

    fn metadata_total(&self, total: usize, key: &str, value: &str) -> Result<usize, Error> {
        if key.len() > self.max_metadata_key_bytes()
            || value.len() > self.max_metadata_value_bytes()
        {
            return Err(Error::TooLarge);
        }
        let next = total
            .checked_add(key.len())
            .and_then(|sum| sum.checked_add(value.len()))
            .ok_or(Error::TooLarge)?;
        if next > self.max_metadata_total_bytes() {
            return Err(Error::TooLarge);
        }
        Ok(next)
    }

    /// Rejeita paginação, prefixo ou cursor acima dos tetos configuráveis do serviço.
    pub(crate) fn validate_list_options(&self, options: &ListOptions) -> Result<(), Error> {
        traced_sync!(internal, "storage", "storage.limits.validate_list", {
            if options.limit.get() > self.max_list_limit() {
                return Err(Error::TooLarge);
            }
            if let Some(prefix) = &options.prefix {
                self.validate_path(prefix)?;
            }
            if let Some(start_after) = &options.start_after {
                self.validate_path(start_after)?;
            }
            Ok(())
        })
    }
}
