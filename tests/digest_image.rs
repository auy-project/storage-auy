//! Testes de orquestração de `digest-image` com `ffprobe`/`ffmpeg` falsos no sandbox real.
#![cfg(all(feature = "digest-image", feature = "memory"))]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "testes de integração com fixtures determinísticas e scripts falsos no sandbox"
)]

#[path = "digest_image/support.rs"]
mod support;

use std::path::Path;

use storage_auy::ObjectState;
use storage_auy::digest::{
    DigestError, DigestJob, DigestRecipe, ImageFormat, ImageRecipe, QualityMetric, ValidationStatus,
};

use support::{base_input, image_set, png_fixture, put_source, read_object, recipe, setup};

fn has_extension(path: &str, wanted: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(wanted))
}

#[tokio::test]
async fn image_preset_produces_five_widths_per_format() {
    let harness = setup(3_000, 2_000, "0.95", 20);
    let source = put_source(&harness.storage, "src/foto.png", png_fixture()).await;
    let preset = ImageRecipe::mobile_to_2k();
    assert_eq!(preset.widths(), &[360, 640, 1_024, 1_600, 2_048]);
    assert_eq!(preset.formats(), &[ImageFormat::Avif, ImageFormat::WebP]);
    let plan = harness
        .worker
        .plan(&source, &DigestRecipe::from(preset.clone()))
        .expect("plano");
    assert_eq!(plan.planned().len(), 10);
    let outcome = harness
        .worker
        .execute(DigestJob::new(source, DigestRecipe::from(preset)))
        .await
        .expect("execute");
    assert_eq!(outcome.outputs.len(), 10);
    let set = image_set(&outcome);
    assert_eq!((set.source_width, set.source_height), (3_000, 2_000));
    assert_eq!(set.source_format, storage_auy::ImageSourceFormat::Png);
    assert_eq!(
        set.metadata_handling,
        storage_auy::MetadataHandling::Stripped
    );
    assert_eq!(set.variants.len(), 10);
    assert_eq!(set.quality_reports.len(), 10);
    assert_eq!(
        set.variants
            .iter()
            .filter(|v| v.format == ImageFormat::Avif)
            .count(),
        5
    );
    assert_eq!(
        set.variants
            .iter()
            .filter(|v| v.format == ImageFormat::WebP)
            .count(),
        5
    );
    for width in [360, 640, 1_024, 1_600, 2_048] {
        let count = set.variants.iter().filter(|v| v.width == width).count();
        assert_eq!(count, 2);
    }
    assert!(set.variants.iter().all(|v| v.height > 0 && v.bytes > 0));
}

#[tokio::test]
async fn image_never_upscales() {
    let harness = setup(1_000, 500, "0.95", 20);
    let source = put_source(&harness.storage, "src/foto.png", png_fixture()).await;
    let mut input = base_input();
    input.formats = vec![ImageFormat::Avif];
    input.widths = vec![360, 640, 1_024, 1_600, 2_048];
    let outcome = harness
        .worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe(input))))
        .await
        .expect("execute");
    let set = image_set(&outcome);
    assert_eq!(set.variants.len(), 2);
    assert!(set.variants.iter().all(|v| v.width <= 1_000));
    assert!(set.variants.iter().any(|v| v.width == 360));
    assert!(set.variants.iter().any(|v| v.width == 640));
}

#[tokio::test]
async fn image_2048_means_pixels_and_small_source_emits_fewer_variants() {
    let harness = setup(800, 600, "0.95", 20);
    let source = put_source(&harness.storage, "src/foto.png", png_fixture()).await;
    let preset = ImageRecipe::mobile_to_2k();
    assert!(preset.widths().contains(&2_048));
    let plan = harness
        .worker
        .plan(&source, &DigestRecipe::from(preset.clone()))
        .expect("plano");
    assert_eq!(plan.planned().len(), 10);
    let outcome = harness
        .worker
        .execute(DigestJob::new(source, DigestRecipe::from(preset)))
        .await
        .expect("execute");
    assert_eq!(outcome.outputs.len(), 4);
    let set = image_set(&outcome);
    assert_eq!(set.variants.len(), 4);
    assert!(
        set.variants
            .iter()
            .all(|v| v.width == 360 || v.width == 640)
    );
    let small = set.variants.iter().find(|v| v.width == 360).expect("360");
    let large = set.variants.iter().find(|v| v.width == 640).expect("640");
    assert_eq!((small.height, large.height), (270, 480));
}

#[tokio::test]
async fn image_quality_report_has_metric_threshold_and_approval() {
    let harness = setup(800, 600, "0.95", 10);
    let source = put_source(&harness.storage, "src/foto.png", png_fixture()).await;
    let mut input = base_input();
    input.formats = vec![ImageFormat::Avif];
    input.widths = vec![360];
    let outcome = harness
        .worker
        .execute(DigestJob::new(
            source.clone(),
            DigestRecipe::from(recipe(input.clone())),
        ))
        .await
        .expect("execute");
    let set = image_set(&outcome);
    assert_eq!(set.quality_reports.len(), 1);
    let report = &set.quality_reports[0];
    assert_eq!(report.metric, QualityMetric::Ssim);
    assert_eq!(report.value_millis, 950);
    assert_eq!(report.threshold_millis, 900);
    assert!(report.approved);
    assert_eq!(report.variant, set.variants[0].variant);
    input.quality_threshold_millis = 960;
    let error = harness
        .worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe(input))))
        .await
        .expect_err("SSIM abaixo do limite");
    assert!(matches!(error, DigestError::ValidationFailed));
}

#[tokio::test]
async fn image_metadata_is_presentation_only_without_html() {
    let harness = setup(800, 600, "0.95", 10);
    let source = put_source(&harness.storage, "src/foto.png", png_fixture()).await;
    let mut input = base_input();
    input.formats = vec![ImageFormat::Avif];
    input.widths = vec![360];
    let outcome = harness
        .worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe(input))))
        .await
        .expect("execute");
    let rendered = format!("{:?}", outcome.presentation);
    for forbidden in ["<", "srcset", "sizes", "alt=", "http"] {
        assert!(
            !rendered.contains(forbidden),
            "presentation contém {forbidden}"
        );
    }
    let set = image_set(&outcome);
    assert_eq!(set.source_width, 800);
    assert_eq!(set.source_height, 600);
    assert_eq!(outcome.validation.status, ValidationStatus::Unverified);
}

#[tokio::test]
async fn image_jpeg_fallback_only_when_explicit() {
    let harness = setup(800, 600, "0.95", 20);
    let source = put_source(&harness.storage, "src/foto.png", png_fixture()).await;
    let preset = ImageRecipe::mobile_to_2k();
    let plan = harness
        .worker
        .plan(&source, &DigestRecipe::from(preset.clone()))
        .expect("plano");
    assert!(plan.planned().iter().all(|v| v.extension.as_ref() != "jpg"));
    let outcome = harness
        .worker
        .execute(DigestJob::new(source.clone(), DigestRecipe::from(preset)))
        .await
        .expect("execute sem jpeg");
    let set = image_set(&outcome);
    assert!(set.variants.iter().all(|v| v.format != ImageFormat::Jpeg));
    assert!(
        outcome
            .outputs
            .iter()
            .all(|o| !has_extension(o.path.as_str(), "jpg"))
    );
    let mut input = base_input();
    input.widths = vec![360];
    input.jpeg_fallback = true;
    let outcome = harness
        .worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe(input))))
        .await
        .expect("execute com jpeg");
    let jpeg = outcome
        .outputs
        .iter()
        .find(|o| o.variant.as_ref() == "jpeg-360w")
        .expect("fallback jpeg");
    assert!(has_extension(jpeg.path.as_str(), "jpg"));
    assert_eq!(jpeg.media_type.as_str(), "image/jpeg");
    assert_eq!(outcome.outputs.len(), 3);
    assert!(outcome.outputs.iter().all(|o| {
        [".avif", ".webp", ".jpg"]
            .iter()
            .any(|ext| o.path.as_str().ends_with(ext))
    }));
    let mut invalid = base_input();
    invalid.formats = vec![ImageFormat::Jpeg];
    assert!(matches!(
        ImageRecipe::try_new(invalid),
        Err(DigestError::ConfigInvalid)
    ));
}

#[tokio::test]
async fn image_strips_exif_orientation_normalized() {
    let harness = setup(800, 600, "0.95", 20);
    let source = put_source(&harness.storage, "src/foto.png", png_fixture()).await;
    let mut stripped = base_input();
    stripped.formats = vec![ImageFormat::Avif];
    stripped.widths = vec![360];
    let outcome = harness
        .worker
        .execute(DigestJob::new(
            source.clone(),
            DigestRecipe::from(recipe(stripped)),
        ))
        .await
        .expect("execute strip");
    let bytes = read_object(&harness.storage, &outcome.outputs[0].path).await;
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("-map_metadata -1"));
    assert!(text.contains("-autorotate"));
    assert!(!text.contains("-noautorotate"));
    let mut kept = base_input();
    kept.formats = vec![ImageFormat::Avif];
    kept.widths = vec![360];
    kept.strip_metadata = false;
    kept.normalize_orientation = false;
    let outcome = harness
        .worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe(kept))))
        .await
        .expect("execute keep");
    assert_eq!(
        image_set(&outcome).metadata_handling,
        storage_auy::MetadataHandling::Preserved
    );
    let bytes = read_object(&harness.storage, &outcome.outputs[0].path).await;
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("-map_metadata"));
    assert!(text.contains("-noautorotate"));
    assert!(!text.contains("-autorotate "));
}

#[tokio::test]
async fn image_rejects_svg_html_js() {
    let harness = setup(800, 600, "0.95", 10);
    let mut input = base_input();
    input.formats = vec![ImageFormat::Avif];
    input.widths = vec![360];
    let payloads: [&[u8]; 3] = [
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
        b"<!doctype html><script>alert(1)</script>",
        b"alert(1);",
    ];
    for (index, payload) in payloads.iter().enumerate() {
        let path = format!("src/bad-{index}.bin");
        let source = put_source(&harness.storage, &path, payload.to_vec()).await;
        let error = harness
            .worker
            .execute(DigestJob::new(
                source,
                DigestRecipe::from(recipe(input.clone())),
            ))
            .await
            .expect_err("entrada não raster");
        assert!(matches!(error, DigestError::InputInvalid));
    }
}

#[tokio::test]
async fn image_rejects_over_pixel_limit_and_truncated() {
    let harness = setup(4_000, 4_000, "0.95", 10);
    let source = put_source(&harness.storage, "src/grande.png", png_fixture()).await;
    let mut input = base_input();
    input.formats = vec![ImageFormat::Avif];
    input.widths = vec![360];
    input.max_pixels = 1_000_000;
    let error = harness
        .worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe(input))))
        .await
        .expect_err("pixels acima do limite");
    assert!(matches!(error, DigestError::LimitExceeded));
    let small = setup(800, 600, "0.95", 10);
    let truncated = put_source(
        &small.storage,
        "src/truncado.png",
        b"\x89PNG\r\n\x1a\n".to_vec(),
    )
    .await;
    let mut input = base_input();
    input.formats = vec![ImageFormat::Avif];
    input.widths = vec![360];
    let error = small
        .worker
        .execute(DigestJob::new(truncated, DigestRecipe::from(recipe(input))))
        .await
        .expect_err("imagem truncada");
    assert!(matches!(
        error,
        DigestError::ToolFailed | DigestError::LimitExceeded
    ));
}

#[tokio::test]
async fn image_output_paths_are_server_generated() {
    let harness = setup(800, 600, "0.95", 10);
    let source = put_source(
        &harness.storage,
        "privado/nome-original-secreto.png",
        png_fixture(),
    )
    .await;
    let mut input = base_input();
    input.widths = vec![360];
    let plan = harness
        .worker
        .plan(&source, &DigestRecipe::from(recipe(input.clone())))
        .expect("plano");
    let fingerprint = plan.fingerprint().to_hex();
    let outcome = harness
        .worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe(input))))
        .await
        .expect("execute");
    assert_eq!(outcome.outputs.len(), 2);
    for output in &outcome.outputs {
        let path = output.path.as_str();
        assert!(path.starts_with("digest/"));
        assert!(path.contains(&fingerprint));
        assert!(path.contains("/image/"));
        assert!(!path.contains("nome-original-secreto"));
        assert!(!path.contains("privado"));
        let bytes = read_object(&harness.storage, &output.path).await;
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("-i input.bin"));
        assert!(!text.contains("nome-original-secreto"));
        assert!(!text.contains("/var/tmp"));
    }
}

#[tokio::test]
async fn image_put_derivatives_are_quarantined() {
    let harness = setup(800, 600, "0.95", 10);
    let source = put_source(&harness.storage, "src/foto.png", png_fixture()).await;
    let mut input = base_input();
    input.widths = vec![360];
    let outcome = harness
        .worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe(input))))
        .await
        .expect("execute");
    assert!(!outcome.outputs.is_empty());
    for output in &outcome.outputs {
        assert_eq!(output.state, ObjectState::Quarantined);
        let info = harness.storage.head(&output.path).await.expect("head");
        assert_eq!(info.state, ObjectState::Quarantined);
    }
}
