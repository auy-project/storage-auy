//! Observabilidade via `commons-auy`: alvos, pares de fases, allowlist e ausência de valores.
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::missing_panics_doc,
    clippy::unwrap_used,
    reason = "testes capturam eventos em memória e usam asserções diretas"
)]

use std::sync::{Arc, Mutex};

use storage_auy::{MediaType, ObjectPath};
use tracing::dispatcher::with_default;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Record};
use tracing::{Dispatch, Event, Id, Level, Metadata, Subscriber};

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<Entry>>>);

#[derive(Clone, Debug)]
struct Entry {
    target: String,
    phase: String,
    op: String,
    outcome: String,
    variant: String,
    unexpected: Vec<String>,
}

#[derive(Default)]
struct Fields {
    phase: String,
    op: String,
    outcome: String,
    variant: String,
    unexpected: Vec<String>,
}

impl Fields {
    fn check_field(&mut self, name: &str) {
        if !matches!(
            name,
            "phase" | "op" | "outcome" | "variant" | "elapsed_ns" | "error_type" | "message"
        ) {
            self.unexpected.push(name.to_owned());
        }
    }
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.check_field(field.name());
        let text = format!("{value:?}");
        match field.name() {
            "phase" => self.phase = text.trim_matches('"').to_owned(),
            "op" => self.op = text.trim_matches('"').to_owned(),
            "outcome" => self.outcome = text.trim_matches('"').to_owned(),
            "variant" => self.variant = text.trim_matches('"').to_owned(),
            _ => {}
        }
    }

    fn record_u64(&mut self, field: &Field, _: u64) {
        self.check_field(field.name());
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.check_field(field.name());
        match field.name() {
            "phase" => self.phase = value.to_owned(),
            "op" => self.op = value.to_owned(),
            "outcome" => self.outcome = value.to_owned(),
            "variant" => self.variant = value.to_owned(),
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
            target: event.metadata().target().to_owned(),
            phase: fields.phase,
            op: fields.op,
            outcome: fields.outcome,
            variant: fields.variant,
            unexpected: fields.unexpected,
        };
        drop(self.0.lock().map(|mut list| list.push(entry)));
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn capture_run<F: FnOnce()>(run: F) -> Vec<Entry> {
    let capture = Capture::default();
    let dispatch = Dispatch::new(capture.clone());
    with_default(&dispatch, run);
    capture
        .0
        .lock()
        .map_or_else(|_| Vec::new(), |list| list.clone())
}

#[test]
fn public_and_internal_targets_emit_enter_exit_pairs_with_allowlisted_fields() {
    let entries = capture_run(|| {
        let _parsed = ObjectPath::parse("dir/file.bin");
    });
    assert_eq!(entries.len(), 4);
    assert!(entries.iter().any(|e| e.target == "auy-storage"));
    assert!(entries.iter().any(|e| e.target == "auy-storage.internal"));
    assert!(entries.iter().all(|e| e.unexpected.is_empty()));
    for op in ["storage.object_path.parse", "storage.object_path.validate"] {
        let phases: Vec<_> = entries
            .iter()
            .filter(|e| e.op == op)
            .map(|e| e.phase.as_str())
            .collect();
        assert_eq!(phases, ["enter", "exit"]);
    }
    let exits: Vec<_> = entries.iter().filter(|e| e.phase == "exit").collect();
    assert_eq!(exits.len(), 2);
    assert!(exits.iter().all(|e| e.outcome == "ok"));
    assert!(exits.iter().all(|e| e.variant == "none"));
}

#[test]
fn error_outcome_is_recorded_without_echoing_rejected_value() {
    let secret = "../segredo-nao-logar";
    let entries = capture_run(|| {
        let _result = ObjectPath::parse(secret);
    });
    let exits: Vec<_> = entries.iter().filter(|e| e.phase == "exit").collect();
    assert_eq!(exits.len(), 2);
    assert!(exits.iter().all(|e| e.outcome == "err"));
    let rendered = format!("{entries:?}");
    assert!(!rendered.contains("segredo-nao-logar"));
    assert!(!rendered.contains(secret));
    assert!(entries.iter().all(|e| e.unexpected.is_empty()));
}

#[test]
fn core_value_validation_uses_internal_target_only() {
    let entries = capture_run(|| {
        let _media = MediaType::try_new("image/png");
    });
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().all(|e| e.target == "auy-storage"));
    assert!(entries.iter().all(|e| e.unexpected.is_empty()));
    assert!(entries.iter().all(|e| e.op == "storage.media_type.try_new"));
}
