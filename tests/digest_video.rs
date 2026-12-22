//! Testes de orquestração de `digest-video` com `ffprobe`/`ffmpeg` falsos no sandbox real.
#![cfg(all(feature = "digest-video", feature = "memory"))]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "testes de integração com fixtures determinísticas e scripts falsos no sandbox"
)]

#[path = "digest_video/helpers.rs"]
mod helpers;
#[path = "digest_video/support.rs"]
mod support;

use std::fs;
use std::time::Duration;

use helpers::{
    args_line, assert_mp4_args, assert_runner_args, assert_webm_args, execute, has_extension,
    output, output_text,
};
use storage_auy::ObjectState;
use storage_auy::digest::{
    CaptionFormat, DigestError, DigestJob, DigestRecipe, TrackKind, ValidationStatus,
    VideoContainer, VideoProfile,
};

use support::{
    FakeFfmpeg, LimitsCfg, ProbeConfig, ProbeMode, RecipeArgs, Setup, assert_handling_and_variants,
    base_limits, base_recipe, base_setup, put_source, setup, setup_missing_wrapper, setup_with,
    video_fixture, video_set,
};

#[tokio::test]
async fn video_outputs_selected_profiles_and_no_upscale() {
    let harness = setup(ProbeConfig::valid_640x360());
    let outcome = execute(&harness, base_recipe()).await.expect("webm");
    let set = video_set(&outcome);
    assert_eq!((set.source_width, set.source_height), (640, 360));
    assert_handling_and_variants(set, "stripped", 1);
    let video = &set.variants[0];
    assert_eq!(video.variant.as_ref(), "webm-av1-opus");
    assert_eq!(video.container, VideoContainer::WebmAv1Opus);
    assert_eq!((video.width, video.height), (640, 360));
    assert!(video.bytes > 0 && video.duration_ms == 2_500);
    let text = output_text(&harness, &outcome, "webm-av1-opus").await;
    let args = args_line(&text);
    assert_webm_args(args, "640:360", "32", "96k", "-1");

    let mut probe = ProbeConfig::valid_640x360();
    probe.width = 1_280;
    probe.height = 720;
    let downscale = setup(probe);
    let recipe = RecipeArgs {
        profiles: vec![VideoProfile::WebmAv1Opus, VideoProfile::Mp4H264Aac],
        max_width: 640,
        max_height: 360,
        crf: 28,
        audio_bitrate_kbps: 128,
        strip_metadata: false,
        ..RecipeArgs::base()
    }
    .build()
    .expect("receita");
    let outcome = execute(&downscale, recipe).await.expect("dois perfis");
    let set = video_set(&outcome);
    assert_handling_and_variants(set, "preserved", 2);
    assert!(
        set.variants
            .iter()
            .any(|v| v.container == VideoContainer::WebmAv1Opus)
    );
    assert!(
        set.variants
            .iter()
            .any(|v| v.container == VideoContainer::Mp4H264Aac)
    );
    for variant in &set.variants {
        assert_eq!((variant.width, variant.height), (640, 360));
        assert!(variant.width <= set.source_width && variant.height <= set.source_height);
    }
    let webm = output_text(&downscale, &outcome, "webm-av1-opus").await;
    assert_webm_args(args_line(&webm), "640:360", "28", "128k", "0");
    let mp4 = output_text(&downscale, &outcome, "mp4-h264-aac").await;
    assert_mp4_args(args_line(&mp4), "640:360", "28", "128k", "0");
}

#[tokio::test]
async fn video_rejects_over_duration_resolution_and_malformed() {
    let mut probe = ProbeConfig::valid_640x360();
    probe.duration = "10.500000".into();
    let error = execute(&setup(probe), base_recipe())
        .await
        .expect_err("duração acima do limite");
    assert!(matches!(error, DigestError::LimitExceeded));

    let mut probe = ProbeConfig::valid_640x360();
    probe.width = 1_000;
    probe.height = 1_000;
    let recipe = RecipeArgs {
        max_pixels: 999_999,
        ..RecipeArgs::base()
    }
    .build()
    .expect("receita");
    let error = execute(&setup(probe), recipe)
        .await
        .expect_err("resolução acima do limite");
    assert!(matches!(error, DigestError::LimitExceeded));

    let recipe = RecipeArgs {
        max_bytes: 100,
        ..RecipeArgs::base()
    }
    .build()
    .expect("receita");
    let error = execute(&setup(ProbeConfig::valid_640x360()), recipe)
        .await
        .expect_err("bytes acima do limite");
    assert!(matches!(error, DigestError::LimitExceeded));

    for mode in [ProbeMode::Malformed, ProbeMode::Fail] {
        let mut probe = ProbeConfig::valid_640x360();
        probe.mode = mode;
        let error = execute(&setup(probe), base_recipe())
            .await
            .expect_err("probe inválido");
        assert!(matches!(error, DigestError::InputInvalid));
    }
    let mut probe = ProbeConfig::valid_640x360();
    probe.codec = "png".into();
    let error = execute(&setup(probe), base_recipe())
        .await
        .expect_err("codec fora da allowlist");
    assert!(matches!(error, DigestError::InputInvalid));
}

#[tokio::test]
async fn video_metadata_has_dimensions_duration_poster_and_tracks() {
    let mut probe = ProbeConfig::valid_640x360();
    probe.width = 800;
    probe.height = 600;
    let harness = setup(probe);
    let vtt = "WEBVTT\n\n00:00:00.000 --> 00:00:02.000\nOlá\n";
    let recipe = RecipeArgs {
        max_width: 400,
        max_height: 400,
        poster: true,
        poster_max_pixels: 250_000,
        ..RecipeArgs::base()
    }
    .build()
    .expect("receita")
    .with_normalized_vtt("pt-BR", "Português", vtt)
    .expect("vtt");
    let outcome = execute(&harness, recipe).await.expect("execute");
    let set = video_set(&outcome);
    assert_eq!(
        (set.source_width, set.source_height, set.duration_ms),
        (800, 600, 2_500)
    );
    assert_eq!(set.variants.len(), 1);
    let video = &set.variants[0];
    assert_eq!(
        (video.width, video.height, video.duration_ms),
        (400, 300, 2_500)
    );
    assert!(video.bytes > 0 && video.digest != storage_auy::Sha256::from_bytes([0; 32]));
    assert_eq!(set.poster.as_deref(), Some("poster"));
    assert_eq!(set.tracks.len(), 1);
    let track = &set.tracks[0];
    assert_eq!(track.variant.as_ref(), "captions");
    assert_eq!(track.kind, TrackKind::Captions);
    assert_eq!(track.language.as_ref(), "pt-BR");
    assert_eq!(track.label.as_ref(), "Português");
    assert_eq!(track.format, CaptionFormat::Vtt);
    assert_eq!(outcome.outputs.len(), 3);
    let poster = output(&outcome, "poster");
    assert_eq!(poster.media_type.as_str(), "image/jpeg");
    assert!(has_extension(poster.path.as_str(), "jpg"));
    let captions = output(&outcome, "captions");
    assert_eq!(captions.media_type.as_str(), "text/vtt");
    assert!(has_extension(captions.path.as_str(), "vtt"));
    assert_eq!(outcome.validation.status, ValidationStatus::Unverified);
    let rendered = format!("{:?}", outcome.presentation);
    for forbidden in ["<video", "<source", "<track", "<"] {
        assert!(
            !rendered.contains(forbidden),
            "presentation contém {forbidden}"
        );
    }
    let poster_text = output_text(&harness, &outcome, "poster").await;
    assert!(poster_text.contains("scale=400:300"));
    assert!(poster_text.contains("-frames:v 1"));
    assert!(poster_text.contains("-q:v 4"));
    assert!(poster_text.contains("-map_metadata -1"));
    assert!(poster_text.contains("poster.jpg"));
    let captions_text = output_text(&harness, &outcome, "captions").await;
    assert_eq!(
        captions_text,
        "WEBVTT\n\n00:00:00.000 --> 00:00:02.000\nOlá\n"
    );
}

#[tokio::test]
async fn video_subtitles_sanitized_webvtt() {
    let harness = setup(ProbeConfig::valid_640x360());
    let raw = "WEBVTT\n\nNOTE comment <script>x</script>\n\n1\n\
               00:00:00.000 --> 00:00:02.500 align:start position:10%\n\
               Hello <b>world</b> <script>alert(1)</script> a < b & c\n\n\
               00:00:02.500 --> 00:00:03.000\n\
               <img src=x onerror=alert(1)>Second<script>evil()</script> line\n";
    let recipe = base_recipe()
        .with_normalized_vtt("pt-BR", "Português", raw)
        .expect("vtt válido");
    let outcome = execute(&harness, recipe).await.expect("execute");
    let text = output_text(&harness, &outcome, "captions").await;
    let expected = "WEBVTT\n\n00:00:00.000 --> 00:00:02.500\nHello world a &lt; b &amp; c\n\n\
                    00:00:02.500 --> 00:00:03.000\nSecond line\n";
    assert_eq!(text, expected);
    for forbidden in [
        "<script",
        "<img",
        "<b>",
        "onerror",
        "alert",
        "NOTE",
        "align=",
        "position=",
    ] {
        assert!(!text.contains(forbidden), "VTT contém {forbidden}");
    }
    let invalid_inputs = [
        "WEBVTT\n\n00:00:05.000 --> 00:00:06.000\nA\n\n00:00:01.000 --> 00:00:02.000\nB\n",
        "WEBVTT\n\n00:00:02.000 --> 00:00:01.000\nA\n",
        "00:00:00.000 --> 00:00:01.000\nA\n",
        "WEBVTT\n\n00:00:0X.000 --> 00:00:01.000\nA\n",
        "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\n<script>alert(1)</script>\n",
    ];
    for invalid in invalid_inputs {
        let error = base_recipe()
            .with_normalized_vtt("pt-BR", "Português", invalid)
            .expect_err("VTT inválido");
        assert!(matches!(error, DigestError::ConfigInvalid));
    }
    let outcome = execute(&harness, base_recipe())
        .await
        .expect("sem legendas");
    let set = video_set(&outcome);
    assert!(set.tracks.is_empty());
    assert!(
        outcome
            .outputs
            .iter()
            .all(|item| item.variant.as_ref() != "captions")
    );
}

#[tokio::test]
async fn video_requires_explicit_transcription_policy() {
    let harness = setup(ProbeConfig::valid_640x360());
    let source = put_source(&harness.storage, "src/clip.webm", video_fixture()).await;
    let recipe = base_recipe()
        .with_required_transcription("pt-BR", "Português")
        .expect("receita explícita");
    let error = harness
        .worker
        .plan(&source, &DigestRecipe::from(recipe.clone()))
        .expect_err("plano sem adapter de transcrição");
    assert!(matches!(error, DigestError::UnsupportedInput));
    let error = harness
        .worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe)))
        .await
        .expect_err("execute sem adapter de transcrição");
    assert!(matches!(error, DigestError::UnsupportedInput));

    let outcome = execute(&harness, base_recipe())
        .await
        .expect("sem transcrição implícita");
    let set = video_set(&outcome);
    assert!(set.tracks.is_empty());
    assert_eq!(outcome.outputs.len(), 1);
    let text = output_text(&harness, &outcome, "webm-av1-opus").await;
    assert!(!text.contains("transcrib"));
}

#[tokio::test]
async fn video_frame_limits_and_timeout_cleanup() {
    let mut probe = ProbeConfig::valid_640x360();
    probe.duration = "2.000000".into();
    probe.fps = "30/1".into();
    let recipe = RecipeArgs {
        max_frames: 59,
        ..RecipeArgs::base()
    }
    .build()
    .expect("receita");
    let error = execute(&setup(probe.clone()), recipe)
        .await
        .expect_err("60 quadros > 59");
    assert!(matches!(error, DigestError::LimitExceeded));
    let recipe = RecipeArgs {
        max_frames: 60,
        ..RecipeArgs::base()
    }
    .build()
    .expect("receita");
    let outcome = execute(&setup(probe), recipe).await.expect("60 <= 60");
    assert_eq!(video_set(&outcome).variants.len(), 1);

    let mut fractional = ProbeConfig::valid_640x360();
    fractional.duration = "1.000000".into();
    fractional.fps = "30000/1001".into();
    let recipe = RecipeArgs {
        max_frames: 29,
        ..RecipeArgs::base()
    }
    .build()
    .expect("receita");
    let error = execute(&setup(fractional), recipe)
        .await
        .expect_err("30 quadros estimados > 29");
    assert!(matches!(error, DigestError::LimitExceeded));

    let harness = setup_with(Setup {
        ffmpeg: FakeFfmpeg::Sleep,
        limits: LimitsCfg {
            tool_timeout: Duration::from_millis(300),
            ..base_limits()
        },
        ..base_setup()
    });
    let error = execute(&harness, base_recipe())
        .await
        .expect_err("timeout do encode");
    assert!(matches!(error, DigestError::ToolTimeout));
    assert!(error.retryable());
    let remaining = fs::read_dir(&harness.workspace_root)
        .expect("workspace root")
        .count();
    assert_eq!(remaining, 0, "workspace órfão após timeout");
}

#[tokio::test]
async fn video_tool_runner_no_shell_no_network_by_default() {
    let harness = setup_with(Setup {
        ffmpeg: FakeFfmpeg::EnvDump,
        ..base_setup()
    });
    let source = put_source(
        &harness.storage,
        "privado/segredo-original.webm",
        video_fixture(),
    )
    .await;
    let outcome = harness
        .worker
        .execute(DigestJob::new(source, DigestRecipe::from(base_recipe())))
        .await
        .expect("execute");
    let item = output(&outcome, "webm-av1-opus");
    assert!(!item.path.as_str().contains("segredo-original"));
    assert!(!item.path.as_str().contains("privado"));
    let text = output_text(&harness, &outcome, "webm-av1-opus").await;
    assert_runner_args(args_line(&text));
    let (_, after_env) = text.split_once("ENV\n").expect("seção ENV");
    let (env_text, net_text) = after_env.split_once("NETROUTE\n").expect("seção NETROUTE");
    helpers::assert_minimal_env(env_text);
    helpers::assert_no_network(net_text);
    let missing = setup_missing_wrapper(ProbeConfig::valid_640x360());
    let error = execute(&missing, base_recipe())
        .await
        .expect_err("wrapper ausente");
    assert!(matches!(error, DigestError::SandboxUnavailable));
}

#[tokio::test]
async fn video_outputs_quarantined() {
    let mut probe = ProbeConfig::valid_640x360();
    probe.width = 800;
    probe.height = 600;
    let harness = setup(probe);
    let vtt = "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nOi\n";
    let recipe = RecipeArgs {
        max_width: 400,
        max_height: 400,
        poster: true,
        poster_max_pixels: 250_000,
        ..RecipeArgs::base()
    }
    .build()
    .expect("receita")
    .with_normalized_vtt("pt-BR", "Português", vtt)
    .expect("vtt");
    let source = put_source(
        &harness.storage,
        "privado/nome-original-secreto.webm",
        video_fixture(),
    )
    .await;
    let plan = harness
        .worker
        .plan(&source, &DigestRecipe::from(recipe.clone()))
        .expect("plano");
    assert_eq!(plan.planned().len(), 3);
    let fingerprint = plan.fingerprint().to_hex();
    let outcome = harness
        .worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe)))
        .await
        .expect("execute");
    assert_eq!(outcome.outputs.len(), 3);
    for item in &outcome.outputs {
        assert_eq!(item.state, ObjectState::Quarantined);
        let info = harness.storage.head(&item.path).await.expect("head");
        assert_eq!(info.state, ObjectState::Quarantined);
        let path = item.path.as_str();
        assert!(path.starts_with("digest/"));
        assert!(path.contains(&fingerprint));
        assert!(path.contains("/video/"));
        assert!(!path.contains("nome-original-secreto"));
        assert!(!path.contains("privado"));
        assert!(
            plan.planned()
                .iter()
                .any(|planned| planned.variant == item.variant)
        );
    }
}

#[tokio::test]
async fn video_poster_limits_image_policy() {
    let mut probe = ProbeConfig::valid_640x360();
    probe.width = 800;
    probe.height = 600;
    let harness = setup(probe);
    let too_small = RecipeArgs {
        max_width: 400,
        max_height: 400,
        poster: true,
        poster_max_pixels: 119_999,
        ..RecipeArgs::base()
    }
    .build()
    .expect("receita");
    let error = execute(&harness, too_small)
        .await
        .expect_err("poster 120000 px > 119999");
    assert!(matches!(error, DigestError::LimitExceeded));
    let allowed = RecipeArgs {
        max_width: 400,
        max_height: 400,
        poster: true,
        poster_max_pixels: 120_000,
        ..RecipeArgs::base()
    }
    .build()
    .expect("receita");
    let outcome = execute(&harness, allowed).await.expect("poster");
    let set = video_set(&outcome);
    assert_eq!(set.poster.as_deref(), Some("poster"));
    let poster = output(&outcome, "poster");
    assert_eq!(poster.media_type.as_str(), "image/jpeg");
    assert!(has_extension(poster.path.as_str(), "jpg"));
    let poster_text = output_text(&harness, &outcome, "poster").await;
    assert!(poster_text.contains("scale=400:300"));
    assert!(poster_text.contains("-map_metadata -1"));
    let no_poster = RecipeArgs {
        poster: false,
        ..RecipeArgs::base()
    }
    .build()
    .expect("receita");
    let outcome = execute(&harness, no_poster).await.expect("sem poster");
    assert!(video_set(&outcome).poster.is_none());
    assert!(
        outcome
            .outputs
            .iter()
            .all(|item| item.variant.as_ref() != "poster")
    );

    let byte_harness = setup_with(Setup {
        ffmpeg: FakeFfmpeg::PadPoster { bytes: 2_000 },
        limits: LimitsCfg {
            max_output_bytes: 1_024,
            max_total_output_bytes: 4_096,
            ..base_limits()
        },
        ..base_setup()
    });
    let recipe = base_recipe().with_poster(1_000_000).expect("poster");
    let error = execute(&byte_harness, recipe)
        .await
        .expect_err("poster excede o teto de bytes");
    assert!(matches!(error, DigestError::LimitExceeded));
}
