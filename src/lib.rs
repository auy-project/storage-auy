//! Armazenamento de arquivos com quarentena, promoção observada por ETag e URLs assinadas opacas.
//!
//! O núcleo é neutro em relação a framework HTTP e runtime. `Storage` concentra precedência de
//! estado, limites e integridade; `StorageBackend` é a porta mecânica de disco/S3/memória.
//! A biblioteca emite spans via `commons-auy` e nunca instala subscriber.

#![forbid(unsafe_code)]
#![deny(missing_docs, unreachable_pub)]
#![doc(html_root_url = "https://docs.rs/storage-auy/0.3.0")]

pub mod contract;
pub mod port;

#[macro_use]
mod trace_macros;

mod delete;
#[cfg(feature = "disk")]
pub(crate) mod disk_container;
#[cfg(feature = "disk")]
pub(crate) mod disk_fs;
#[cfg(feature = "disk")]
pub(crate) mod disk_list;
#[cfg(feature = "disk")]
pub(crate) mod disk_object;
mod error;
mod get;
mod head;
mod limits;
mod limits_validate;
mod list;
mod meta;
mod path;
mod promote;
mod put;
mod storage;
mod token;
mod urls;

#[cfg(feature = "links")]
mod links;

#[cfg(feature = "digest")]
pub mod digest;
#[cfg(feature = "digest")]
mod digest_config;
#[cfg(feature = "digest")]
mod digest_error;
#[cfg(feature = "digest")]
mod digest_hash;
#[cfg(feature = "digest")]
mod digest_presentation;
#[cfg(feature = "digest")]
mod digest_recipe;
#[cfg(feature = "digest")]
mod digest_runner;
#[cfg(feature = "digest")]
mod digest_worker;
#[cfg(feature = "digest")]
mod digest_workspace;

#[cfg(feature = "digest-audio")]
mod digest_audio;
#[cfg(feature = "digest-code")]
mod digest_code;
#[cfg(feature = "digest-docs")]
mod digest_docs;
#[cfg(feature = "digest-password-export")]
mod digest_export;
#[cfg(feature = "digest-image")]
mod digest_image;
#[cfg(any(feature = "digest-audio", feature = "digest-video"))]
mod digest_media;
#[cfg(feature = "digest-pdf")]
mod digest_pdf;
#[cfg(any(feature = "digest-pdf", feature = "digest-docs"))]
mod digest_pdf_pages;
#[cfg(feature = "digest-sheets")]
mod digest_sheets;
#[cfg(feature = "digest-video")]
mod digest_video;
#[cfg(feature = "digest-zip")]
mod digest_zip;
#[cfg(feature = "encrypt-at-rest")]
mod encrypt_at_rest;

#[cfg(feature = "s3")]
pub(crate) mod s3;
#[cfg(feature = "s3")]
mod s3_credentials;
#[cfg(feature = "s3")]
pub(crate) mod s3_list;
#[cfg(feature = "s3")]
pub(crate) mod s3_stream;

pub use contract::*;
pub use port::{
    AbsencePrecondition, BackendArea, BackendEntry, BackendGet, BackendInfo, BackendKey,
    BackendList, BackendPut, Body, BodyStream, BoxFuture, ListStream, StorageBackend, WallClock,
};
pub use storage::Storage;

#[cfg(feature = "digest")]
pub use digest::*;

#[cfg(feature = "encrypt-at-rest")]
pub use encrypt_at_rest::{
    EncryptedBackend, EncryptedConfig, EncryptedConfigInput, EncryptedKeyring,
};

#[cfg(feature = "memory")]
pub mod memory;
#[cfg(feature = "memory")]
pub use memory::MemoryBackend;

#[cfg(feature = "disk")]
pub mod disk;
#[cfg(feature = "disk")]
pub use disk::{DiskBackend, DiskConfig};

#[cfg(feature = "links")]
pub use links::{AeadTokenCodec, Keyring, SigningKey};

#[cfg(feature = "s3")]
pub use s3::{S3Backend, S3Config, S3TlsMode};
#[cfg(feature = "s3")]
pub use s3_credentials::S3Credentials;

#[cfg(all(test, feature = "memory"))]
#[path = "memory.test.rs"]
mod memory_tests;

#[cfg(all(test, feature = "digest"))]
#[path = "digest_runner.test.rs"]
mod digest_runner_tests;
