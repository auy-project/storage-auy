//! Tempo decorrido vem de `commons_auy::telemetry::Clock`, nunca de `Instant` direto.
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::missing_panics_doc,
    clippy::unwrap_used,
    reason = "teste determina o relógio e lê o evento de saída capturado"
)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use commons_auy::telemetry::{Clock, set_clock};
use storage_auy::ObjectPath;
use tracing::dispatcher::with_default;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Record};
use tracing::{Dispatch, Event, Id, Level, Metadata, Subscriber};

struct StepClock;

impl Clock for StepClock {
    fn now_ns(&self) -> u64 {
        static TICK: AtomicU64 = AtomicU64::new(0);
        TICK.fetch_add(1_000, Ordering::Relaxed)
    }
}

static CLOCK: StepClock = StepClock;

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<Entry>>>);

#[derive(Clone)]
struct Entry {
    phase: String,
    op: String,
    elapsed_ns: u64,
}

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
            "phase" => self.phase = unquoted.to_owned(),
            "op" => self.op = unquoted.to_owned(),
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
            "phase" => self.phase = value.to_owned(),
            "op" => self.op = value.to_owned(),
            _ => {}
        }
    }
}

impl Subscriber for Capture {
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
        let entry = Entry {
            phase: fields.phase,
            op: fields.op,
            elapsed_ns: fields.elapsed_ns,
        };
        drop(self.0.lock().map(|mut list| list.push(entry)));
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn exit_elapsed(entries: &[Entry], op: &str) -> u64 {
    entries
        .iter()
        .find(|entry| entry.phase == "exit" && entry.op == op)
        .map_or(u64::MAX, |entry| entry.elapsed_ns)
}

#[test]
fn elapsed_ns_is_measured_with_injected_clock_across_nested_spans() {
    set_clock(&CLOCK);
    let capture = Capture::default();
    let dispatch = Dispatch::new(capture.clone());
    with_default(&dispatch, || {
        let _parsed = ObjectPath::parse("dir/file.bin");
    });
    let entries = capture
        .0
        .lock()
        .map_or_else(|_| Vec::new(), |list| list.clone());
    assert!(entries.iter().any(|e| e.phase == "exit"));
    assert_eq!(
        exit_elapsed(&entries, "storage.object_path.validate"),
        1_000
    );
    assert_eq!(exit_elapsed(&entries, "storage.object_path.parse"), 3_000);
}
