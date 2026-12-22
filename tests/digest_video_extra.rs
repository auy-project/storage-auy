//! Testes extras de validação/limites de plano de `digest-video`.
#![cfg(all(feature = "digest-video", feature = "memory"))]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "testes determinísticos de validação de receita e plano"
)]

#[path = "digest_video/support.rs"]
mod support;

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use storage_auy::digest::{
    DigestConfig, DigestError, DigestJob, DigestLimits, DigestLimitsInput, DigestRecipe,
    DigestWorker, NetworkPolicy, SandboxConfig, SandboxConfigInput, ToolConfig, ToolConfigInput,
    VideoProfile,
};
use storage_auy::{MemoryBackend, Storage};

use support::{
    LimitsCfg, RecipeArgs, Setup, base_limits, base_recipe, base_setup, put_source, setup_with,
    video_fixture,
};

#[tokio::test]
async fn video_recipe_validates_explicit_input() {
    let valid = RecipeArgs {
        profiles: vec![VideoProfile::WebmAv1Opus, VideoProfile::Mp4H264Aac],
        crf: 28,
        poster: true,
        poster_max_pixels: 250_000,
        ..RecipeArgs::base()
    }
    .build()
    .expect("válida");
    assert_eq!(
        valid.profiles(),
        &[VideoProfile::WebmAv1Opus, VideoProfile::Mp4H264Aac]
    );
    assert_eq!((valid.max_width(), valid.max_height()), (640, 360));
    assert_eq!((valid.crf(), valid.audio_bitrate_kbps()), (28, 96));
    assert_eq!(
        (valid.max_duration_ms(), valid.max_frames()),
        (10_000, 100_000)
    );
    assert_eq!(
        (valid.max_pixels(), valid.max_bytes()),
        (1_000_000_000, 1_000_000)
    );
    assert!(valid.strip_metadata() && valid.poster());
    assert_eq!(valid.poster_max_pixels(), 250_000);

    let mut args = RecipeArgs::base();
    args.profiles.clear();
    assert!(matches!(args.build(), Err(DigestError::ConfigInvalid)));
    let mut args = RecipeArgs::base();
    args.profiles.push(VideoProfile::WebmAv1Opus);
    assert!(matches!(args.build(), Err(DigestError::ConfigInvalid)));
    let args = RecipeArgs {
        profiles: vec![VideoProfile::Mp4H264Aac, VideoProfile::Mp4H264Aac],
        ..RecipeArgs::base()
    };
    assert!(matches!(args.build(), Err(DigestError::ConfigInvalid)));
    let mut args = RecipeArgs {
        profiles: vec![VideoProfile::Mp4H264Aac],
        ..RecipeArgs::base()
    };
    args.crf = 52;
    assert!(matches!(args.build(), Err(DigestError::ConfigInvalid)));
    let args = RecipeArgs {
        crf: 64,
        ..RecipeArgs::base()
    };
    assert!(matches!(args.build(), Err(DigestError::ConfigInvalid)));
    assert!(
        RecipeArgs {
            crf: 52,
            ..RecipeArgs::base()
        }
        .build()
        .is_ok()
    );
    let invalid_cases = [
        RecipeArgs {
            max_width: 1,
            ..RecipeArgs::base()
        },
        RecipeArgs {
            max_width: 8_193,
            ..RecipeArgs::base()
        },
        RecipeArgs {
            max_height: 1,
            ..RecipeArgs::base()
        },
        RecipeArgs {
            audio_bitrate_kbps: 31,
            ..RecipeArgs::base()
        },
        RecipeArgs {
            audio_bitrate_kbps: 321,
            ..RecipeArgs::base()
        },
        RecipeArgs {
            max_duration_ms: 0,
            ..RecipeArgs::base()
        },
        RecipeArgs {
            max_frames: 0,
            ..RecipeArgs::base()
        },
        RecipeArgs {
            max_pixels: 0,
            ..RecipeArgs::base()
        },
        RecipeArgs {
            max_bytes: 0,
            ..RecipeArgs::base()
        },
        RecipeArgs {
            poster_max_pixels: 0,
            ..RecipeArgs::base()
        },
    ];
    for args in invalid_cases {
        assert!(matches!(args.build(), Err(DigestError::ConfigInvalid)));
    }
    let vtt = "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nOi\n";
    assert!(matches!(
        base_recipe().with_normalized_vtt("pt_BR", "Legenda", vtt),
        Err(DigestError::ConfigInvalid)
    ));
    assert!(matches!(
        base_recipe().with_normalized_vtt("pt-BR", "", vtt),
        Err(DigestError::ConfigInvalid)
    ));
    assert!(matches!(
        base_recipe().with_required_transcription("pt_BR", "Legenda"),
        Err(DigestError::ConfigInvalid)
    ));
    let recipe = base_recipe()
        .with_normalized_vtt("pt-BR", "Português", vtt)
        .expect("vtt válido");
    assert!(format!("{:?}", recipe.subtitle_policy()).contains("NormalizeVtt"));
}

#[tokio::test]
async fn video_plan_respects_max_outputs_limit() {
    let harness = setup_with(Setup {
        limits: LimitsCfg {
            max_outputs: 2,
            ..base_limits()
        },
        ..base_setup()
    });
    let source = put_source(&harness.storage, "src/clip.webm", video_fixture()).await;
    let vtt = "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nOi\n";
    let recipe = RecipeArgs {
        profiles: vec![VideoProfile::WebmAv1Opus, VideoProfile::Mp4H264Aac],
        poster: true,
        poster_max_pixels: 250_000,
        ..RecipeArgs::base()
    }
    .build()
    .expect("receita")
    .with_normalized_vtt("pt-BR", "Português", vtt)
    .expect("vtt");
    let error = harness
        .worker
        .plan(&source, &DigestRecipe::from(recipe))
        .expect_err("4 variantes > 2");
    assert!(matches!(error, DigestError::LimitExceeded));
}

#[tokio::test]
#[ignore = "requer ffmpeg/ffprobe reais com libsvtav1/libopus/libx264/aac e bwrap"]
async fn video_real_ffmpeg_smoke() {
    let root = support::test_root();
    let workspace_root = root.path().join("workspaces");
    fs::create_dir_all(&workspace_root).expect("workspace root");
    let bwrap = PathBuf::from("/usr/bin/bwrap");
    let sandbox = SandboxConfig::new(SandboxConfigInput {
        wrapper: bwrap.clone(),
        wrapper_sha256: support::file_sha256(&bwrap),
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
        version: "9.0.3".into(),
        sha256: support::file_sha256(&ffprobe),
        timeout: Duration::from_secs(20),
        version_arg: "-version".into(),
    })
    .expect("ffprobe real");
    let encode_tool = ToolConfig::new(ToolConfigInput {
        role: "ffmpeg".into(),
        program: ffmpeg.clone(),
        version: "9.0.3".into(),
        sha256: support::file_sha256(&ffmpeg),
        timeout: Duration::from_secs(20),
        version_arg: "-version".into(),
    })
    .expect("ffmpeg real");
    let limits = DigestLimits::new(DigestLimitsInput {
        max_input_bytes: 10_000_000,
        max_output_bytes: 10_000_000,
        max_total_output_bytes: 30_000_000,
        max_outputs: 4,
        max_workspace_bytes: 50_000_000,
        max_depth: 1,
        max_timeout: Duration::from_secs(30),
    })
    .expect("limites");
    let config = DigestConfig::new(limits, sandbox, vec![probe_tool, encode_tool]).expect("config");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), support::storage_limits());
    let worker = DigestWorker::new(storage.clone(), config).expect("worker");
    let fixture = root.path().join("src.mp4");
    let status = Command::new(&ffmpeg)
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x120:rate=10:duration=1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(&fixture)
        .status()
        .expect("gerar fixture");
    assert!(status.success());
    let source = put_source(
        &storage,
        "src/clip.mp4",
        fs::read(&fixture).expect("ler fixture"),
    )
    .await;
    let recipe = RecipeArgs {
        profiles: vec![VideoProfile::WebmAv1Opus, VideoProfile::Mp4H264Aac],
        max_width: 160,
        max_height: 120,
        poster: true,
        poster_max_pixels: 1_000_000,
        ..RecipeArgs::base()
    }
    .build()
    .expect("receita");
    let outcome = worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe)))
        .await
        .expect("smoke real");
    let set = support::video_set(&outcome);
    assert_eq!(set.variants.len(), 2);
    for variant in &set.variants {
        assert_eq!((variant.width, variant.height), (160, 120));
    }
    assert!(set.poster.is_some());
    assert_eq!(outcome.outputs.len(), 3);
}
