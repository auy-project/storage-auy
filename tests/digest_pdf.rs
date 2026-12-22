//! Testes de integração de `digest-pdf` com `gs`/`verapdf` falsos no sandbox real.
#![cfg(all(feature = "digest-pdf", feature = "memory"))]
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    clippy::unwrap_used,
    reason = "testes de integração de digest-pdf com fixtures determinísticos e sandbox real"
)]

#[path = "digest_pdf/support.rs"]
mod support;

use std::collections::BTreeSet;
use std::fs;
use std::iter::Iterator;
use std::path::Path;
use std::time::Duration;

use storage_auy::{
    DigestConfig, DigestError, DigestJob, DigestRecipe, DigestWorker, DocumentFormat,
    NetworkPolicy, ObjectState, PdfProfile, PdfRecipe, SandboxConfig, SandboxConfigInput, Sha256,
    ToolConfig, ToolConfigInput, ValidationStatus,
};
use support::{
    FAKE_GS, FAKE_GS_SLOW, GS_VERSION, VERAPDF_VERSION, base_pdf, contains, custom_worker,
    digest_limits, document_set, fetch, fixture, fixture_worker, recipe, recorded_args, run_recipe,
    sha256_file, storage_for_test,
};
use tokio::time::timeout;

#[tokio::test]
async fn pdf_profiles_require_explicit_choice() {
    let fx = fixture(&base_pdf(""), FAKE_GS, None).await;
    let worker = fixture_worker(&fx, Duration::from_secs(5), false);
    let mut fingerprints = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for profile in [
        PdfProfile::PdfA2b,
        PdfProfile::PdfA3b,
        PdfProfile::PdfUa1,
        PdfProfile::PdfUa2,
    ] {
        let recipe = recipe(profile);
        assert_eq!(recipe.profile(), profile);
        assert!(recipe.remove_active_content());
        assert_eq!(recipe.max_pages(), 4);
        assert!(seen.insert(profile.as_str()));
        assert_eq!(
            profile.is_archival(),
            matches!(profile, PdfProfile::PdfA2b | PdfProfile::PdfA3b)
        );
        assert_eq!(
            profile.is_accessible(),
            matches!(profile, PdfProfile::PdfUa1 | PdfProfile::PdfUa2)
        );
        let plan = worker
            .plan(&fx.source, &DigestRecipe::from(recipe))
            .unwrap();
        assert_eq!(plan.planned().len(), 1);
        let variant = &plan.planned()[0];
        assert_eq!(variant.variant.as_ref(), profile.as_str());
        assert_eq!(variant.extension.as_ref(), "pdf");
        assert_eq!(variant.media_type.as_str(), "application/pdf");
        assert!(fingerprints.insert(*plan.fingerprint()));
    }
    assert_eq!(seen.len(), 4);
    assert_eq!(fingerprints.len(), 4);
    let labels: Vec<&str> = [
        PdfProfile::PdfA2b,
        PdfProfile::PdfA3b,
        PdfProfile::PdfUa1,
        PdfProfile::PdfUa2,
    ]
    .iter()
    .map(|profile| profile.as_str())
    .collect();
    assert_eq!(labels, ["pdfa-2b", "pdfa-3b", "pdf-ua-1", "pdf-ua-2"]);
    let invalid_sanitize = PdfRecipe::new(
        PdfProfile::PdfA2b,
        false,
        PdfRecipe::ENCRYPTED_INPUT_REJECT,
        false,
        4,
    );
    assert!(matches!(invalid_sanitize, Err(DigestError::ConfigInvalid)));
    let invalid_pages = PdfRecipe::new(
        PdfProfile::PdfA2b,
        false,
        PdfRecipe::ENCRYPTED_INPUT_REJECT,
        true,
        0,
    );
    assert!(matches!(invalid_pages, Err(DigestError::ConfigInvalid)));
    let reject = recipe(PdfProfile::PdfA2b);
    let allow = PdfRecipe::new(
        PdfProfile::PdfA2b,
        false,
        PdfRecipe::ENCRYPTED_INPUT_ALLOW,
        true,
        4,
    )
    .unwrap();
    let ocr = PdfRecipe::new(
        PdfProfile::PdfA2b,
        true,
        PdfRecipe::ENCRYPTED_INPUT_REJECT,
        true,
        4,
    )
    .unwrap();
    let more_pages = PdfRecipe::new(
        PdfProfile::PdfA2b,
        false,
        PdfRecipe::ENCRYPTED_INPUT_REJECT,
        true,
        8,
    )
    .unwrap();
    let mut variants = BTreeSet::new();
    for recipe in [reject, allow, ocr, more_pages] {
        let plan = worker
            .plan(&fx.source, &DigestRecipe::from(recipe))
            .unwrap();
        assert!(variants.insert(*plan.fingerprint()));
    }
    assert_eq!(variants.len(), 4);
}

#[tokio::test]
async fn pdf_removes_active_content_and_embeds() {
    let active = base_pdf(
        "4 0 obj << /JavaScript (app.alert(1)) /JS (x) /Launch (run) /EmbeddedFile (x) /AcroForm (x) >> endobj",
    );
    let fx = fixture(&active, FAKE_GS, None).await;
    let outcome = run_recipe(&fx, recipe(PdfProfile::PdfA2b), false)
        .await
        .unwrap();
    assert_eq!(outcome.outputs.len(), 1);
    let output = fetch(&fx.storage, &outcome.outputs[0].path).await;
    for marker in [
        b"/JavaScript".as_slice(),
        b"/JS".as_slice(),
        b"/Launch".as_slice(),
        b"/EmbeddedFile".as_slice(),
        b"/AcroForm".as_slice(),
    ] {
        assert!(!contains(&output, marker), "marcador ativo presente");
    }
    let args = recorded_args(&output);
    for expected in [
        "-dSAFER",
        "-dPreserveMarkedContent=true",
        "-dPreserveEmbeddedFiles=false",
        "-dPreserveAnnots=false",
        "-dShowAcroForm=false",
        "-dShowAnnots=false",
    ] {
        assert!(args.iter().any(|arg| arg == expected), "falta {expected}");
    }
    let leaky = r#"#!/bin/sh
if [ "$1" = "--version" ]; then printf '%s\n' 'GPL Ghostscript 10.07.1'; exit 0; fi
cp input.bin out.pdf
"#;
    let leaky_fx = fixture(&active, leaky, None).await;
    let error = run_recipe(&leaky_fx, recipe(PdfProfile::PdfA2b), false)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "digest.validation_failed");
}

#[tokio::test]
async fn pdf_encrypted_input_policy_explicit() {
    let encrypted = base_pdf("9 0 obj << /Encrypt 4 0 R >> endobj");
    let fx = fixture(&encrypted, FAKE_GS, None).await;
    let reject = recipe(PdfProfile::PdfA2b);
    assert_eq!(
        reject.encrypted_input_policy(),
        PdfRecipe::ENCRYPTED_INPUT_REJECT
    );
    let error = run_recipe(&fx, reject.clone(), false).await.unwrap_err();
    assert_eq!(error.code(), "digest.input_invalid");
    let allow = PdfRecipe::new(
        PdfProfile::PdfA2b,
        false,
        PdfRecipe::ENCRYPTED_INPUT_ALLOW,
        true,
        4,
    )
    .unwrap();
    assert_eq!(
        allow.encrypted_input_policy(),
        PdfRecipe::ENCRYPTED_INPUT_ALLOW
    );
    assert_ne!(allow, reject);
    let outcome = run_recipe(&fx, allow.clone(), false).await.unwrap();
    assert_eq!(outcome.validation.status, ValidationStatus::Unverified);
    assert!(!outcome.validation.is_certified());
    assert!(
        outcome
            .validation
            .limitations
            .iter()
            .any(|text| text.contains("criptograf"))
    );
    let output = fetch(&fx.storage, &outcome.outputs[0].path).await;
    let args = recorded_args(&output);
    assert!(!args.iter().any(|arg| arg.contains("password")));
    let worker = fixture_worker(&fx, Duration::from_secs(5), false);
    let reject_plan = worker
        .plan(&fx.source, &DigestRecipe::from(reject))
        .unwrap();
    let allow_plan = worker.plan(&fx.source, &DigestRecipe::from(allow)).unwrap();
    assert_ne!(reject_plan.fingerprint(), allow_plan.fingerprint());
}

#[tokio::test]
async fn pdf_validation_result_recorded_and_unverified_blocks_claim() {
    let pdf = base_pdf("");
    let unconfigured = fixture(&pdf, FAKE_GS, None).await;
    let outcome = run_recipe(&unconfigured, recipe(PdfProfile::PdfA2b), false)
        .await
        .unwrap();
    assert_eq!(outcome.validation.status, ValidationStatus::Unverified);
    assert_eq!(outcome.validation.validator, None);
    assert!(!outcome.validation.is_certified());
    assert!(!outcome.validation.limitations.is_empty());
    let passing = fixture(&pdf, FAKE_GS, Some("pass")).await;
    let outcome = run_recipe(&passing, recipe(PdfProfile::PdfA2b), true)
        .await
        .unwrap();
    assert_eq!(outcome.validation.status, ValidationStatus::Validated);
    assert_eq!(outcome.validation.validator.as_deref(), Some("verapdf"));
    assert_eq!(
        outcome.validation.validator_version.as_deref(),
        Some(VERAPDF_VERSION)
    );
    assert!(outcome.validation.is_certified());
    assert!(
        outcome
            .validation
            .limitations
            .iter()
            .any(|text| text.contains("PDF/A"))
    );
    for mode in ["fail", "noproof"] {
        let failing = fixture(&pdf, FAKE_GS, Some(mode)).await;
        let error = run_recipe(&failing, recipe(PdfProfile::PdfA2b), true)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "digest.validation_failed");
        assert!(!error.retryable());
    }
}

#[tokio::test]
async fn pdf_missing_alt_or_language_is_unverified_not_conformant() {
    let input = b"%PDF-1.7\n1 0 obj << /Type /Catalog /StructTreeRoot 5 0 R >> endobj\n\
                  2 0 obj << /Type /Page >> endobj\n%%EOF\n"
        .as_slice();
    let fx = fixture(input, FAKE_GS, Some("pass")).await;
    let outcome = run_recipe(&fx, recipe(PdfProfile::PdfUa1), true)
        .await
        .unwrap();
    assert_eq!(outcome.validation.status, ValidationStatus::Unverified);
    assert_eq!(outcome.validation.validator, None);
    assert!(!outcome.validation.is_certified());
    let joined = outcome
        .validation
        .limitations
        .iter()
        .map(Box::as_ref)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(joined.contains("PDF/UA"));
    assert!(joined.contains("Alt"));
    assert!(joined.contains("Lang"));
    let set = document_set(&outcome).expect("DocumentSet");
    assert_eq!(set.formats, vec![DocumentFormat::Pdf]);
    assert_eq!(set.source_format, storage_auy::DocumentSourceFormat::Pdf);
    assert_eq!(set.pdf_profile.as_deref(), Some("pdf-ua-1"));
    assert_eq!(
        set.metadata_handling,
        storage_auy::MetadataHandling::NotControlled
    );
    assert_eq!(set.language, None);
}

#[tokio::test]
async fn pdf_does_not_silently_rasterize() {
    let fx = fixture(&base_pdf(""), FAKE_GS, None).await;
    let outcome = run_recipe(&fx, recipe(PdfProfile::PdfA2b), false)
        .await
        .unwrap();
    let output = fetch(&fx.storage, &outcome.outputs[0].path).await;
    assert!(output.starts_with(b"%PDF-"));
    let args = recorded_args(&output);
    assert!(args.iter().any(|arg| arg == "-sDEVICE=pdfwrite"));
    for forbidden in [
        "png16m",
        "jpeg",
        "tiff",
        "ocrmypdf",
        "tesseract",
        "-dUseOCR",
    ] {
        assert!(
            !args.iter().any(|arg| arg.contains(forbidden)),
            "argumento proibido: {forbidden}"
        );
    }
    let ocr_recipe = PdfRecipe::new(
        PdfProfile::PdfA2b,
        true,
        PdfRecipe::ENCRYPTED_INPUT_REJECT,
        true,
        4,
    )
    .unwrap();
    assert!(ocr_recipe.ocr());
    let error = run_recipe(&fx, ocr_recipe, false).await.unwrap_err();
    assert_eq!(error.code(), "digest.unsupported");
}

#[tokio::test]
async fn pdf_tool_timeout_cleans_temp() {
    let fx = fixture(&base_pdf(""), FAKE_GS_SLOW, None).await;
    let worker = fixture_worker(&fx, Duration::from_millis(300), false);
    let result = timeout(
        Duration::from_secs(5),
        worker.execute(DigestJob::new(
            fx.source.clone(),
            DigestRecipe::from(recipe(PdfProfile::PdfA2b)),
        )),
    )
    .await
    .expect("timeout do runner excedeu o prazo do teste");
    let error = result.unwrap_err();
    assert_eq!(error.code(), "digest.tool_timeout");
    assert!(error.retryable());
    let root = fx.temp.path().join("workspaces");
    let remaining = fs::read_dir(root).map_or(0, Iterator::count);
    assert_eq!(remaining, 0);
}

#[tokio::test]
async fn pdf_output_quarantined() {
    let fx = fixture(&base_pdf(""), FAKE_GS, None).await;
    let outcome = run_recipe(&fx, recipe(PdfProfile::PdfA2b), false)
        .await
        .unwrap();
    assert_eq!(outcome.outputs.len(), 1);
    let output = &outcome.outputs[0];
    assert_eq!(output.variant.as_ref(), "pdfa-2b");
    assert_eq!(output.media_type.as_str(), "application/pdf");
    assert!(output.path.as_str().starts_with("digest/"));
    assert!(output.path.as_str().ends_with("/pdf/pdfa-2b.pdf"));
    assert_eq!(output.state, ObjectState::Quarantined);
    assert_eq!(
        fx.storage.head(&output.path).await.unwrap().state,
        ObjectState::Quarantined
    );
    let set = document_set(&outcome).expect("DocumentSet");
    assert_eq!(set.title.as_deref(), Some("Doc PDF"));
    assert_eq!(set.language.as_deref(), Some("pt-BR"));
    assert_eq!(set.page_count, Some(1));
    assert_eq!(set.formats, vec![DocumentFormat::Pdf]);
    assert_eq!(set.source_format, storage_auy::DocumentSourceFormat::Pdf);
    assert_eq!(set.pdf_profile.as_deref(), Some("pdfa-2b"));
    assert_eq!(
        set.metadata_handling,
        storage_auy::MetadataHandling::NotControlled
    );
    assert_eq!(outcome.validation.status, ValidationStatus::Unverified);
}

#[tokio::test]
async fn pdf_fixed_args_and_sandbox_fail_closed() {
    let fx = fixture(&base_pdf(""), FAKE_GS, None).await;
    let outcome = run_recipe(&fx, recipe(PdfProfile::PdfA2b), false)
        .await
        .unwrap();
    let output = fetch(&fx.storage, &outcome.outputs[0].path).await;
    let args = recorded_args(&output);
    let expected = [
        "-dSAFER",
        "-dBATCH",
        "-dNOPAUSE",
        "-sDEVICE=pdfwrite",
        "-dDetectDuplicateImages=true",
        "-dPreserveMarkedContent=true",
        "-dPreserveEmbeddedFiles=false",
        "-dPreserveAnnots=false",
        "-dShowAcroForm=false",
        "-dShowAnnots=false",
        "-dPDFA=2",
        "-dPDFACompatibilityPolicy=1",
        "-dCompatibilityLevel=1.7",
        "-sOutputFile=out.pdf",
        "input.bin",
    ];
    assert_eq!(args, expected);
    assert!(!args.iter().any(|arg| arg.contains("doc.pdf")));
    assert!(!args.iter().any(|arg| arg.contains("src/")));
    let wrapper = Path::new("/usr/bin/bwrap");
    let bad_wrapper = custom_worker(
        &fx,
        Sha256::from_bytes([0_u8; 32]),
        sha256_file(&fx.gs_path),
    );
    let error = bad_wrapper
        .execute(DigestJob::new(
            fx.source.clone(),
            DigestRecipe::from(recipe(PdfProfile::PdfA2b)),
        ))
        .await
        .unwrap_err();
    assert!(matches!(error, DigestError::SandboxUnavailable));
    assert_eq!(error.code(), "digest.sandbox_unavailable");
    let bad_tool = custom_worker(&fx, sha256_file(wrapper), Sha256::from_bytes([1_u8; 32]));
    let error = bad_tool
        .execute(DigestJob::new(
            fx.source.clone(),
            DigestRecipe::from(recipe(PdfProfile::PdfA2b)),
        ))
        .await
        .unwrap_err();
    assert!(matches!(error, DigestError::ToolVersionMismatch));
    assert_eq!(error.code(), "digest.tool_version_mismatch");
}

#[tokio::test]
#[ignore = "usabilidade manual com Ghostscript real; verapdf ausente neste ambiente"]
async fn pdf_real_ghostscript_runs_sandboxed_and_stays_unverified() {
    let gs = Path::new("/usr/bin/gs");
    let wrapper = Path::new("/usr/bin/bwrap");
    if !gs.exists() || !wrapper.exists() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let storage = storage_for_test();
    let path = storage_auy::ObjectPath::parse("real/doc.pdf").unwrap();
    let info = storage
        .put(
            path.clone(),
            storage_auy::Body::from_bytes(bytes::Bytes::copy_from_slice(&base_pdf(""))),
            storage_auy::PutOptions {
                media_type: None,
                metadata: storage_auy::Metadata::empty(),
                max_size: None,
                precondition: storage_auy::WritePrecondition::CreateOnly,
                expected_size: None,
                expected_digest: None,
            },
        )
        .await
        .unwrap();
    let source = storage_auy::SourceRef::new(path, info.etag, info.size, info.digest);
    let sandbox = SandboxConfig::new(SandboxConfigInput {
        wrapper: wrapper.to_path_buf(),
        wrapper_sha256: sha256_file(wrapper),
        workspace_root: temp.path().join("workspaces"),
        network: NetworkPolicy::Deny,
        extra_ro_binds: Vec::new(),
    })
    .unwrap();
    let gs_tool = ToolConfig::new(ToolConfigInput {
        role: "gs".into(),
        program: gs.to_path_buf(),
        version: GS_VERSION.into(),
        sha256: sha256_file(gs),
        timeout: Duration::from_secs(10),
        version_arg: "--version".into(),
    })
    .unwrap();
    let config = DigestConfig::new(digest_limits(4), sandbox, vec![gs_tool]).unwrap();
    let worker = DigestWorker::new(storage, config).unwrap();
    let outcome = worker
        .execute(DigestJob::new(
            source,
            DigestRecipe::from(recipe(PdfProfile::PdfA2b)),
        ))
        .await
        .unwrap();
    assert_eq!(outcome.outputs.len(), 1);
    assert_eq!(outcome.validation.status, ValidationStatus::Unverified);
    assert!(!outcome.validation.is_certified());
}
