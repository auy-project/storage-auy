//! Testes adicionais de `digest-image`: validação, limite de plano, sandbox e smoke real.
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

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use storage_auy::digest::{
    DigestConfig, DigestError, DigestJob, DigestRecipe, DigestWorker, ImageFormat, ImageRecipe,
    NetworkPolicy, SandboxConfig, SandboxConfigInput, ToolConfig, ToolConfigInput,
};
use storage_auy::{MemoryBackend, Storage};

use support::{
    base_input, digest_limits, file_sha256, png_fixture, put_source, recipe, setup, sha256_bytes,
    storage_limits, test_root,
};

#[tokio::test]
async fn image_recipe_validates_explicit_input() {
    let mut invalid = base_input();
    invalid.formats.clear();
    assert!(matches!(
        ImageRecipe::try_new(invalid),
        Err(DigestError::ConfigInvalid)
    ));
    let mut invalid = base_input();
    invalid.formats = vec![ImageFormat::Jpeg];
    assert!(matches!(
        ImageRecipe::try_new(invalid),
        Err(DigestError::ConfigInvalid)
    ));
    let mut invalid = base_input();
    invalid.formats = vec![ImageFormat::Avif, ImageFormat::Avif];
    assert!(matches!(
        ImageRecipe::try_new(invalid),
        Err(DigestError::ConfigInvalid)
    ));
    let mut invalid = base_input();
    invalid.widths = vec![0];
    assert!(matches!(
        ImageRecipe::try_new(invalid),
        Err(DigestError::ConfigInvalid)
    ));
    let mut invalid = base_input();
    invalid.widths = vec![2_049];
    assert!(matches!(
        ImageRecipe::try_new(invalid),
        Err(DigestError::ConfigInvalid)
    ));
    let mut invalid = base_input();
    invalid.avif_quality = 101;
    assert!(matches!(
        ImageRecipe::try_new(invalid),
        Err(DigestError::ConfigInvalid)
    ));
    let mut invalid = base_input();
    invalid.quality_threshold_millis = 0;
    assert!(matches!(
        ImageRecipe::try_new(invalid),
        Err(DigestError::ConfigInvalid)
    ));
    let mut invalid = base_input();
    invalid.max_frames = 0;
    assert!(matches!(
        ImageRecipe::try_new(invalid),
        Err(DigestError::ConfigInvalid)
    ));
    let mut normalized = base_input();
    normalized.formats = vec![ImageFormat::WebP, ImageFormat::Avif];
    normalized.widths = vec![640, 360, 640];
    let valid = ImageRecipe::try_new(normalized).expect("normaliza ordem");
    assert_eq!(valid.formats(), &[ImageFormat::Avif, ImageFormat::WebP]);
    assert_eq!(valid.widths(), &[360, 640]);
}

#[tokio::test]
async fn image_plan_respects_max_outputs_limit() {
    let harness = setup(3_000, 2_000, "0.95", 3);
    let source = put_source(&harness.storage, "src/foto.png", png_fixture()).await;
    let error = harness
        .worker
        .plan(&source, &DigestRecipe::from(ImageRecipe::mobile_to_2k()))
        .expect_err("10 variantes > 3");
    assert!(matches!(error, DigestError::LimitExceeded));
}

#[tokio::test]
async fn image_sandbox_fail_closed_when_wrapper_missing() {
    let root = test_root();
    let workspace_root = root.path().join("workspaces");
    fs::create_dir_all(&workspace_root).expect("workspace root");
    let missing = PathBuf::from("/var/tmp/storage-image-wrapper-ausente");
    let sandbox = SandboxConfig::new(SandboxConfigInput {
        wrapper: missing,
        wrapper_sha256: sha256_bytes(b"missing"),
        workspace_root,
        network: NetworkPolicy::Deny,
        extra_ro_binds: Vec::new(),
    })
    .expect("sandbox");
    let tool = ToolConfig::new(ToolConfigInput {
        role: "ffprobe".into(),
        program: PathBuf::from("/usr/bin/true"),
        version: "true".into(),
        sha256: sha256_bytes(b"true"),
        timeout: Duration::from_secs(5),
        version_arg: "-version".into(),
    })
    .expect("tool");
    let config = DigestConfig::new(digest_limits(10), sandbox, vec![tool]).expect("config");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let worker = DigestWorker::new(storage.clone(), config).expect("worker");
    let source = put_source(&storage, "src/foto.png", png_fixture()).await;
    let mut input = base_input();
    input.formats = vec![ImageFormat::Avif];
    input.widths = vec![360];
    let error = worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe(input))))
        .await
        .expect_err("wrapper ausente");
    assert!(matches!(error, DigestError::SandboxUnavailable));
}

#[tokio::test]
#[ignore = "requer ffmpeg/ffprobe reais com libaom/libwebp e bwrap"]
async fn image_real_ffmpeg_smoke() {
    let root = test_root();
    let workspace_root = root.path().join("workspaces");
    fs::create_dir_all(&workspace_root).expect("workspace root");
    let bwrap = PathBuf::from("/usr/bin/bwrap");
    let sandbox = SandboxConfig::new(SandboxConfigInput {
        wrapper: bwrap.clone(),
        wrapper_sha256: file_sha256(&bwrap),
        workspace_root,
        network: NetworkPolicy::Deny,
        extra_ro_binds: Vec::new(),
    })
    .expect("sandbox");
    let ffprobe = PathBuf::from("/usr/bin/ffprobe");
    let ffmpeg = PathBuf::from("/usr/bin/ffmpeg");
    let probe_tool = ToolConfig::new(ToolConfigInput {
        role: "ffprobe".into(),
        program: ffprobe.clone(),
        version: "version".into(),
        sha256: file_sha256(&ffprobe),
        timeout: Duration::from_secs(10),
        version_arg: "-version".into(),
    })
    .expect("ffprobe");
    let encode_tool = ToolConfig::new(ToolConfigInput {
        role: "ffmpeg".into(),
        program: ffmpeg.clone(),
        version: "version".into(),
        sha256: file_sha256(&ffmpeg),
        timeout: Duration::from_secs(10),
        version_arg: "-version".into(),
    })
    .expect("ffmpeg");
    let config = DigestConfig::new(digest_limits(20), sandbox, vec![probe_tool, encode_tool])
        .expect("config");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let worker = DigestWorker::new(storage.clone(), config).expect("worker");
    let fixture = root.path().join("src.png");
    let status = std::process::Command::new("/usr/bin/ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=640x480:rate=1",
            "-frames:v",
            "1",
        ])
        .arg(&fixture)
        .status()
        .expect("gerar fixture");
    assert!(status.success());
    let source = put_source(
        &storage,
        "src/foto.png",
        fs::read(&fixture).expect("ler fixture"),
    )
    .await;
    let mut input = base_input();
    input.quality_threshold_millis = 500;
    let outcome = worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe(input))))
        .await
        .expect("smoke real");
    assert_eq!(outcome.outputs.len(), 4);
}
