//! Perfil por operação a partir dos eventos `elapsed_ns` emitidos pelo contrato.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::missing_docs_in_private_items,
    clippy::print_stdout,
    clippy::unwrap_used,
    reason = "benchmark agrega tempos por op e imprime evidência de perfil"
)]

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use storage_auy::{Etag, MediaType, ObjectPath};
use tracing::dispatcher::with_default;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Record};
use tracing::{Dispatch, Event, Id, Level, Metadata, Subscriber};

#[cfg(feature = "memory")]
use bytes::Bytes;
#[cfg(feature = "memory")]
use storage_auy::{
    Body, GetOptions, MemoryBackend, Metadata as ObjectMetadata, PutOptions, Storage,
    StorageBackend, StorageLimits, StorageLimitsInput, WritePrecondition,
};

const CORE_ITERATIONS: u64 = 100_000;

#[derive(Clone, Copy, Default)]
struct Stats {
    total_ns: u64,
    count: u64,
}

#[derive(Clone, Default)]
struct Profile(Arc<Mutex<BTreeMap<String, Stats>>>);

#[derive(Default)]
struct Fields {
    phase: String,
    op: String,
    elapsed_ns: u64,
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let text = format!("{value:?}");
        let unquoted = text.trim_matches('"');
        match field.name() {
            "phase" => unquoted.clone_into(&mut self.phase),
            "op" => unquoted.clone_into(&mut self.op),
            _ => {}
        }
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        if field.name() == "elapsed_ns" {
            self.elapsed_ns = value;
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "phase" => value.clone_into(&mut self.phase),
            "op" => value.clone_into(&mut self.op),
            _ => {}
        }
    }
}

impl Subscriber for Profile {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() <= Level::DEBUG
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        if fields.phase != "exit" || fields.op.is_empty() {
            return;
        }
        let Ok(mut map) = self.0.lock() else {
            return;
        };
        let stats = map.entry(fields.op).or_default();
        stats.total_ns = stats.total_ns.saturating_add(fields.elapsed_ns);
        stats.count = stats.count.saturating_add(1);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn run_core_ops() {
    for _ in 0..CORE_ITERATIONS {
        let _parsed = ObjectPath::parse("dir/file.bin");
        let _media = MediaType::try_new("image/png");
        let _etag = Etag::try_new(Box::from("etag-123"));
    }
}

fn print_profile(profile: &Profile) {
    let mut rows: Vec<_> = profile
        .0
        .lock()
        .expect("profile lock")
        .iter()
        .map(|(op, stats)| {
            (
                op.clone(),
                stats.total_ns,
                stats.count,
                stats.total_ns.checked_div(stats.count).unwrap_or(0),
            )
        })
        .collect();
    rows.sort_by_key(|row| Reverse(row.1));
    for (op, total, count, avg) in rows {
        println!("{op}: count={count} total_ns={total} avg_ns={avg}");
    }
}

#[cfg(feature = "memory")]
async fn storage_loop(storage: &Storage, path: &ObjectPath, opts: &PutOptions) {
    for _ in 0..200 {
        let Ok(info) = storage
            .put(
                path.clone(),
                Body::from_bytes(Bytes::from_static(b"payload")),
                opts.clone(),
            )
            .await
        else {
            continue;
        };
        let _head = storage.head(path).await;
        let _get = storage.get(path, GetOptions::full()).await;
        let _promote = storage.promote(path, &info.etag).await;
        let _delete = storage.delete(path).await;
    }
}

#[cfg(feature = "memory")]
fn run_storage_ops(profile: &Profile) {
    use tokio::runtime::Builder;
    let Ok(limits) = StorageLimits::new(StorageLimitsInput {
        max_object_size: 64 * 1024,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2048,
        max_list_limit: 1000,
        max_token_bytes: 4096,
        max_ttl_seconds: 86_400,
    }) else {
        return;
    };
    let backend: Arc<dyn StorageBackend> = Arc::new(MemoryBackend::new());
    let storage = Storage::new(backend, limits);
    let Ok(path) = ObjectPath::parse("bench/file.bin") else {
        return;
    };
    let Ok(media) = MediaType::try_new("application/octet-stream") else {
        return;
    };
    let Ok(metadata) = ObjectMetadata::try_new(BTreeMap::new()) else {
        return;
    };
    let opts = PutOptions {
        media_type: Some(media),
        metadata,
        max_size: Some(1024),
        precondition: WritePrecondition::Unconditional,
        expected_size: Some(7),
        expected_digest: None,
    };
    let dispatch = Dispatch::new(profile.clone());
    with_default(&dispatch, || {
        let Ok(runtime) = Builder::new_current_thread().enable_all().build() else {
            return;
        };
        runtime.block_on(storage_loop(&storage, &path, &opts));
    });
}

fn main() {
    let profile = Profile::default();
    let dispatch = Dispatch::new(profile.clone());
    with_default(&dispatch, run_core_ops);
    #[cfg(feature = "memory")]
    run_storage_ops(&profile);
    print_profile(&profile);
}
