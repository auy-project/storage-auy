//! Testes de digestão de áudio (`Ogg/Opus`, `WebM/Opus`) e orquestração sem rede.
#![cfg(all(feature = "digest-audio", feature = "memory"))]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::panic,
    reason = "testes com tempdir isolado, scripts falsos determinísticos e fixtures pequenas"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use storage_auy::{
    AudioContainer, AudioRecipe, DigestConfig, DigestError, DigestLimits, DigestLimitsInput,
    DigestWorker, MemoryBackend, NetworkPolicy, ObjectState, SandboxConfig, SandboxConfigInput,
    Storage, StorageLimits, StorageLimitsInput,
};

mod audio_support;
use audio_support::{
    audio_set, fixture, harness, read_object, recipe, run, source, tiny_wav, tool,
};

#[tokio::test]
async fn audio_opus_recipe_outputs_selected_containers() {
    let h = harness();
    let src = source(&h.worker, "uploads/audio-a.bin", &fixture("2.500", "")).await;
    let selected = AudioRecipe::new(
        &[AudioContainer::OggOpus, AudioContainer::WebmOpus],
        48_000,
        1,
        96,
        true,
        60_000,
        AudioRecipe::METADATA_STRIP,
    )
    .expect("receita");
    let outcome = run(&h.worker, &src, selected).await.expect("executar");
    let variants: Vec<&str> = outcome
        .outputs
        .iter()
        .map(|output| output.variant.as_ref())
        .collect();
    assert_eq!(variants, vec!["ogg-opus", "webm-opus"]);
    assert_eq!(outcome.outputs[0].media_type.as_str(), "audio/ogg");
    assert_eq!(outcome.outputs[1].media_type.as_str(), "audio/webm");
    assert!(outcome.outputs[0].path.as_str().contains("ogg-opus.opus"));
    assert!(outcome.outputs[1].path.as_str().contains("webm-opus.webm"));
    let audio = audio_set(&outcome);
    assert_eq!(audio.duration_ms, 2_500);
    assert_eq!(
        audio.metadata_handling,
        storage_auy::MetadataHandling::Stripped
    );
    assert_eq!(audio.variants.len(), 2);
    assert_eq!(audio.variants[0].container, AudioContainer::OggOpus);
    assert_eq!(audio.variants[1].container, AudioContainer::WebmOpus);
    assert_eq!(audio.variants[0].sample_rate, 48_000);
    assert_eq!(audio.variants[0].channels, 1);
    assert_eq!(audio.variants[0].bitrate_kbps, 96);
    let first =
        String::from_utf8(read_object(&h.worker, &outcome.outputs[0].path).await).expect("utf8");
    assert!(first.contains("FAKEAUDIO"));
    assert!(first.contains("libopus"));
    assert!(first.contains("-ar 48000"));
    assert!(first.contains("-ac 1"));
    assert!(first.contains("-b:a 96k"));
    assert!(first.contains("-vbr on"));
    assert!(first.contains("input.bin"));
    assert!(!first.contains("uploads/audio-a.bin"));

    let src2 = source(&h.worker, "uploads/audio-b.bin", &fixture("1.000", "")).await;
    let webm_only = AudioRecipe::new(
        &[AudioContainer::WebmOpus],
        24_000,
        2,
        64,
        false,
        60_000,
        AudioRecipe::METADATA_STRIP,
    )
    .expect("receita webm");
    let outcome2 = run(&h.worker, &src2, webm_only)
        .await
        .expect("executar webm");
    assert_eq!(outcome2.outputs.len(), 1);
    assert_eq!(outcome2.outputs[0].variant.as_ref(), "webm-opus");
    assert_eq!(outcome2.outputs[0].media_type.as_str(), "audio/webm");
    let second =
        String::from_utf8(read_object(&h.worker, &outcome2.outputs[0].path).await).expect("utf8");
    assert!(second.contains("-ar 24000"));
    assert!(second.contains("-ac 2"));
    assert!(second.contains("-b:a 64k"));
    assert!(second.contains("-vbr off"));
    assert!(second.contains("-f webm"));
}

#[tokio::test]
async fn audio_rejects_over_duration_and_invalid_input() {
    let h = harness();
    let over = source(&h.worker, "uploads/over.bin", &fixture("5.000", "")).await;
    let short_limit = AudioRecipe::new(
        &[AudioContainer::OggOpus],
        48_000,
        1,
        96,
        true,
        2_000,
        AudioRecipe::METADATA_STRIP,
    )
    .expect("receita");
    let error = run(&h.worker, &over, short_limit)
        .await
        .expect_err("duração excedida");
    assert!(matches!(error, DigestError::LimitExceeded));
    assert_eq!(error.code(), "digest.limit_exceeded");

    let invalid = source(&h.worker, "uploads/invalid.bin", b"not-audio\n").await;
    let error = run(&h.worker, &invalid, recipe(&[AudioContainer::OggOpus]))
        .await
        .expect_err("entrada inválida");
    assert!(matches!(error, DigestError::InputInvalid));
    assert_eq!(error.code(), "digest.input_invalid");

    let zero = source(&h.worker, "uploads/zero.bin", &fixture("0.000", "")).await;
    let error = run(&h.worker, &zero, recipe(&[AudioContainer::OggOpus]))
        .await
        .expect_err("duração zero");
    assert!(matches!(error, DigestError::InputInvalid));

    assert!(
        AudioRecipe::new(&[], 48_000, 1, 96, true, 1_000, AudioRecipe::METADATA_STRIP).is_err()
    );
    assert!(
        AudioRecipe::new(
            &[AudioContainer::OggOpus, AudioContainer::OggOpus],
            48_000,
            1,
            96,
            true,
            1_000,
            AudioRecipe::METADATA_STRIP
        )
        .is_err()
    );
    assert!(
        AudioRecipe::new(
            &[AudioContainer::OggOpus],
            44_100,
            3,
            96,
            true,
            1_000,
            AudioRecipe::METADATA_STRIP
        )
        .is_err()
    );
}

#[tokio::test]
async fn audio_metadata_policy_explicit() {
    let h = harness();
    let src = source(&h.worker, "uploads/meta.bin", &fixture("1.000", "")).await;
    let strip = recipe(&[AudioContainer::OggOpus]);
    let keep = AudioRecipe::new(
        &[AudioContainer::OggOpus],
        48_000,
        1,
        96,
        true,
        60_000,
        AudioRecipe::METADATA_PRESERVE,
    )
    .expect("receita preserve");
    assert_ne!(AudioRecipe::METADATA_STRIP, AudioRecipe::METADATA_PRESERVE);
    let plan_strip = h
        .worker
        .plan(&src, &strip.clone().into())
        .expect("plano strip");
    let plan_keep = h
        .worker
        .plan(&src, &keep.clone().into())
        .expect("plano keep");
    assert_ne!(plan_strip.recipe_spec(), plan_keep.recipe_spec());
    assert_ne!(plan_strip.fingerprint(), plan_keep.fingerprint());

    let out_strip = run(&h.worker, &src, strip).await.expect("strip");
    assert_eq!(
        audio_set(&out_strip).metadata_handling,
        storage_auy::MetadataHandling::Stripped
    );
    let text =
        String::from_utf8(read_object(&h.worker, &out_strip.outputs[0].path).await).expect("utf8");
    assert!(text.contains("meta=stripped"));
    assert!(text.contains("-map_metadata -1"));

    let src_keep = source(&h.worker, "uploads/meta2.bin", &fixture("1.000", "")).await;
    let out_keep = run(&h.worker, &src_keep, keep).await.expect("preserve");
    assert_eq!(
        audio_set(&out_keep).metadata_handling,
        storage_auy::MetadataHandling::Preserved
    );
    let text_keep =
        String::from_utf8(read_object(&h.worker, &out_keep.outputs[0].path).await).expect("utf8");
    assert!(text_keep.contains("meta=kept"));
    assert!(text_keep.contains("-map_metadata 0"));
}

#[tokio::test]
async fn audio_outputs_are_quarantined() {
    let h = harness();
    let src = source(&h.worker, "uploads/secret-name.wav", &fixture("1.000", "")).await;
    let chosen = recipe(&[AudioContainer::OggOpus, AudioContainer::WebmOpus]);
    let outcome = run(&h.worker, &src, chosen.clone())
        .await
        .expect("executar");
    assert_eq!(outcome.outputs.len(), 2);
    for output in &outcome.outputs {
        assert_eq!(output.state, ObjectState::Quarantined);
        assert!(output.path.as_str().starts_with("digest/"));
        assert!(!output.path.as_str().contains("secret-name"));
        assert!(!output.path.as_str().contains("uploads"));
        assert!(output.path.as_str().contains("/audio/"));
        let info = h.worker.storage().head(&output.path).await.expect("head");
        assert_eq!(info.state, ObjectState::Quarantined);
        assert_eq!(info.size, output.size);
        assert_eq!(info.digest, Some(output.digest));
    }
    let again = run(&h.worker, &src, chosen).await.expect("reexecutar");
    assert!(again.idempotent);
    assert_eq!(again.outputs, outcome.outputs);
}

#[tokio::test]
#[ignore = "depende de /usr/bin/ffmpeg e /usr/bin/ffprobe reais com libopus"]
async fn audio_real_ffmpeg_roundtrip_ignored() {
    let temp = tempfile::tempdir().expect("tempdir real");
    let work_root = temp.path().join("work");
    let wrapper = PathBuf::from("/usr/bin/bwrap");
    let sandbox = SandboxConfig::new(SandboxConfigInput {
        wrapper: wrapper.clone(),
        wrapper_sha256: audio_support::sha256_file(&wrapper),
        workspace_root: work_root,
        network: NetworkPolicy::Deny,
        extra_ro_binds: Vec::new(),
    })
    .expect("sandbox real");
    let tools = vec![
        tool("ffprobe", Path::new("/usr/bin/ffprobe"), "ffprobe version"),
        tool("ffmpeg", Path::new("/usr/bin/ffmpeg"), "ffmpeg version"),
    ];
    let limits = DigestLimits::new(DigestLimitsInput {
        max_input_bytes: 1_048_576,
        max_output_bytes: 1_048_576,
        max_total_output_bytes: 4_194_304,
        max_outputs: 4,
        max_workspace_bytes: 8_388_608,
        max_depth: 1,
        max_timeout: Duration::from_secs(30),
    })
    .expect("limites reais");
    let config = DigestConfig::new(limits, sandbox, tools).expect("config real");
    let storage = Storage::new(
        Arc::new(MemoryBackend::new()),
        StorageLimits::new(StorageLimitsInput {
            max_object_size: 1_048_576,
            max_path_bytes: 512,
            max_metadata_entries: 8,
            max_metadata_key_bytes: 64,
            max_metadata_value_bytes: 256,
            max_metadata_total_bytes: 2048,
            max_list_limit: 1000,
            max_token_bytes: 8192,
            max_ttl_seconds: 31_536_000,
        })
        .expect("limites de storage"),
    );
    let worker = DigestWorker::new(storage, config).expect("worker real");
    let src = source(&worker, "uploads/tiny.wav", &tiny_wav()).await;
    let outcome = run(&worker, &src, recipe(&[AudioContainer::OggOpus]))
        .await
        .expect("ffmpeg real");
    let audio = audio_set(&outcome);
    assert_eq!(audio.variants.len(), 1);
    assert!(audio.variants[0].bytes > 0);
    assert!((450..=550).contains(&audio.duration_ms));
}
