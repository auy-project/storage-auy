//! Fronteira de telemetria: a biblioteca não instala subscriber nem fala OTLP.
#![allow(
    clippy::excessive_nesting,
    clippy::expect_used,
    clippy::missing_panics_doc,
    clippy::unwrap_used,
    reason = "teste varre o próprio fonte; aninhamento de varredura é local e legível"
)]

use std::fs;
use std::path::{Path, PathBuf};

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).expect("ler diretório");
    for entry in entries {
        let entry = entry.expect("entrada de diretório");
        let path = entry.path();
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn library_does_not_install_global_subscriber_or_link_otlp() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    collect_rs(&root.join("src"), &mut files);
    files.push(root.join("Cargo.toml"));
    assert!(!files.is_empty());
    for needle in [
        "tracing_subscriber",
        "opentelemetry",
        "telemetry_otel",
        "set_global_default",
        "otlp",
    ] {
        for file in &files {
            let text = fs::read_to_string(file).expect("ler arquivo");
            assert!(
                !text.contains(needle),
                "{} contém referência proibida `{needle}`",
                file.display()
            );
        }
    }
}

#[test]
fn every_trace_macro_call_uses_storage_module() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    collect_rs(&root.join("src"), &mut files);
    for file in &files {
        if file
            .file_name()
            .is_some_and(|name| name == "trace_macros.rs")
        {
            continue;
        }
        let text = fs::read_to_string(file).expect("ler arquivo");
        for needle in [
            "auy_trace!(",
            "auy_trace_result!(",
            "traced_sync!(",
            "traced_async!(",
            "traced_value_sync!(",
        ] {
            let mut rest = text.as_str();
            while let Some(index) = rest.find(needle) {
                let tail = &rest[index..];
                let window = tail.get(..tail.len().min(160)).unwrap_or(tail);
                assert!(
                    window.contains("\"storage\""),
                    "{} tem macro de trace sem módulo \"storage\": {window:.80}",
                    file.display()
                );
                let Some(next) = rest.get(index + needle.len()..) else {
                    break;
                };
                rest = next;
            }
        }
    }
}
