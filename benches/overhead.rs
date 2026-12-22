//! Overhead de instrumentação: caminho desligado (sem subscriber) versus ligado.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::missing_docs_in_private_items,
    clippy::print_stdout,
    clippy::unwrap_used,
    reason = "benchmark imprime medidas controladas para evidência de overhead"
)]

use std::collections::BTreeMap;
use std::hint::black_box;

#[cfg(feature = "memory")]
use std::sync::Arc;

use commons_auy::telemetry::now_ns;
use storage_auy::{Etag, MediaType, ObjectPath};
use tracing::dispatcher::with_default;
use tracing::span::{Attributes, Record};
use tracing::{Dispatch, Event, Id, Level, Metadata, Subscriber};

#[cfg(feature = "memory")]
use bytes::Bytes;
#[cfg(feature = "memory")]
use storage_auy::{
    Body, MemoryBackend, Metadata as ObjectMetadata, PutOptions, Storage, StorageBackend,
    StorageLimits, StorageLimitsInput, WritePrecondition,
};

const ITERATIONS: u64 = 200_000;
#[cfg(feature = "memory")]
const STORAGE_ITERATIONS: u64 = 2_000;

struct Counting;

impl Subscriber for Counting {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() <= Level::DEBUG
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, _: &Event<'_>) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn measure_core<F: FnMut()>(mut op: F) -> u64 {
    let start = now_ns();
    for _ in 0..ITERATIONS {
        op();
    }
    let end = now_ns();
    end.saturating_sub(start)
}

fn object_path() {
    let _parsed = black_box(ObjectPath::parse("dir/file.bin"));
}

fn media_type() {
    let _parsed = black_box(MediaType::try_new("image/png"));
}

fn etag() {
    let _parsed = black_box(Etag::try_new(Box::from("etag-123")));
}

#[cfg(feature = "memory")]
async fn put_loop(storage: &Storage, path: &ObjectPath, opts: &PutOptions) {
    for _ in 0..STORAGE_ITERATIONS {
        let _result = black_box(
            storage
                .put(
                    path.clone(),
                    Body::from_bytes(Bytes::from_static(b"payload")),
                    opts.clone(),
                )
                .await,
        );
    }
}

#[cfg(feature = "memory")]
async fn head_loop(storage: &Storage, path: &ObjectPath) {
    for _ in 0..STORAGE_ITERATIONS {
        let _result = black_box(storage.head(path).await);
    }
}

#[cfg(feature = "memory")]
fn measure_storage_and_print() {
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
    let Ok(runtime) = Builder::new_current_thread().enable_all().build() else {
        return;
    };
    let start = now_ns();
    runtime.block_on(put_loop(&storage, &path, &opts));
    let put_ns = now_ns().saturating_sub(start) / STORAGE_ITERATIONS;
    let start = now_ns();
    runtime.block_on(head_loop(&storage, &path));
    let head_ns = now_ns().saturating_sub(start) / STORAGE_ITERATIONS;
    println!("storage.put {put_ns}");
    println!("storage.head {head_ns}");
}

fn measure_mode() {
    let path = measure_core(object_path) / ITERATIONS;
    let media = measure_core(media_type) / ITERATIONS;
    let etag = measure_core(etag) / ITERATIONS;
    println!("object_path.parse {path}");
    println!("media_type.try_new {media}");
    println!("etag.try_new {etag}");
    #[cfg(feature = "memory")]
    measure_storage_and_print();
}

fn report(label: &str, off_ns: u64, on_ns: u64) {
    let ratio = u128::from(on_ns)
        .saturating_mul(100)
        .checked_div(u128::from(off_ns.max(1)))
        .unwrap_or(0);
    println!("{label}: off={off_ns}ns/op on={on_ns}ns/op on/off={ratio}%");
}

fn parse_output(text: &str) -> BTreeMap<String, u64> {
    let mut map = BTreeMap::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if let (Some(label), Some(value)) = (parts.next(), parts.next())
            && let Ok(per_op) = value.parse::<u64>()
        {
            map.insert(label.to_owned(), per_op);
        }
    }
    map
}

fn run_mode(mode: &str) {
    if mode == "on" {
        let dispatch = Dispatch::new(Counting);
        with_default(&dispatch, measure_mode);
    } else {
        measure_mode();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mode = args
        .iter()
        .skip(1)
        .find(|arg| arg.as_str() == "on" || arg.as_str() == "off");
    if let Some(mode) = mode {
        run_mode(mode);
        return;
    }
    let exe = std::env::current_exe().expect("exe atual");
    let mut outputs = BTreeMap::new();
    for mode in ["off", "on"] {
        let output = std::process::Command::new(&exe)
            .arg(mode)
            .output()
            .expect("executar modo do benchmark");
        outputs.insert(
            mode.to_owned(),
            parse_output(&String::from_utf8_lossy(&output.stdout)),
        );
    }
    let Some(off) = outputs.get("off") else {
        return;
    };
    let Some(on) = outputs.get("on") else {
        return;
    };
    for (label, off_ns) in off {
        if let Some(on_ns) = on.get(label) {
            report(label, *off_ns, *on_ns);
        }
    }
}
