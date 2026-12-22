//! Testes de transcrição acessível (`digest-ai-transcribe`): política, VTT, privacidade e rede.
#![cfg(all(
    feature = "digest-audio",
    feature = "digest-ai-transcribe",
    feature = "memory"
))]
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

use storage_auy::{
    AudioContainer, CaptionFormat, DigestError, NetworkPolicy, TrackKind, TranscriptionPolicy,
};

mod audio_support;
use audio_support::{
    audio_set, fixture, harness, harness_with_transcribe, read_object, recipe, run, source,
    transcription,
};

#[tokio::test]
async fn audio_track_metadata_has_language_label_and_kind() {
    let h = harness_with_transcribe();
    let src = source(
        &h.worker,
        "uploads/track.bin",
        &fixture("2.500", "transcribe=vtt\n"),
    )
    .await;
    let chosen = recipe(&[AudioContainer::OggOpus])
        .with_transcription(transcription(TranscriptionPolicy::Require, "Português"))
        .with_transcript_formats(&[
            CaptionFormat::Srt,
            CaptionFormat::Text,
            CaptionFormat::Markdown,
        ]);
    let outcome = run(&h.worker, &src, chosen).await.expect("executar");
    let audio = audio_set(&outcome);
    assert_eq!(audio.tracks.len(), 4);
    let expected = [
        ("transcript-vtt", TrackKind::Captions, CaptionFormat::Vtt),
        ("transcript-srt", TrackKind::Subtitles, CaptionFormat::Srt),
        (
            "transcript-text",
            TrackKind::Transcript,
            CaptionFormat::Text,
        ),
        (
            "transcript-markdown",
            TrackKind::Transcript,
            CaptionFormat::Markdown,
        ),
    ];
    for (track, (variant, kind, format)) in audio.tracks.iter().zip(expected) {
        assert_eq!(track.variant.as_ref(), variant);
        assert_eq!(track.kind, kind);
        assert_eq!(track.language.as_ref(), "pt-BR");
        assert_eq!(track.label.as_ref(), "Português");
        assert_eq!(track.format, format);
        assert!(
            outcome
                .outputs
                .iter()
                .any(|output| output.variant.as_ref() == variant)
        );
    }
}

#[tokio::test]
async fn transcription_require_fails_on_provider_error() {
    let h = harness_with_transcribe();
    let src = source(
        &h.worker,
        "uploads/require.bin",
        &fixture("2.500", "transcribe=fail\n"),
    )
    .await;
    let chosen = recipe(&[AudioContainer::OggOpus])
        .with_transcription(transcription(TranscriptionPolicy::Require, "Português"));
    let plan = h.worker.plan(&src, &chosen.clone().into()).expect("plano");
    let error = run(&h.worker, &src, chosen)
        .await
        .expect_err("provider falhou");
    assert!(matches!(error, DigestError::TranscriptionFailed));
    assert_eq!(error.code(), "digest.transcription_failed");
    for variant in plan.planned() {
        let path = plan.planned_output_path(variant).expect("path planejado");
        assert!(matches!(
            h.worker.storage().head(&path).await,
            Err(storage_auy::Error::NotFound)
        ));
    }
    assert_eq!(
        std::fs::read_dir(&h.work_root).expect("work root").count(),
        0
    );

    let unordered = source(
        &h.worker,
        "uploads/unordered.bin",
        &fixture("2.500", "transcribe=unordered\n"),
    )
    .await;
    let chosen = recipe(&[AudioContainer::OggOpus])
        .with_transcription(transcription(TranscriptionPolicy::Require, "Português"));
    let error = run(&h.worker, &unordered, chosen)
        .await
        .expect_err("timestamps fora de ordem");
    assert!(matches!(error, DigestError::TranscriptionFailed));
}

#[tokio::test]
async fn transcription_best_effort_records_failure() {
    let h = harness_with_transcribe();
    let src = source(
        &h.worker,
        "uploads/best.bin",
        &fixture("2.500", "transcribe=fail\n"),
    )
    .await;
    let chosen = recipe(&[AudioContainer::OggOpus])
        .with_transcription(transcription(TranscriptionPolicy::BestEffort, "Português"));
    let outcome = run(&h.worker, &src, chosen).await.expect("best effort");
    assert_eq!(outcome.outputs.len(), 1);
    assert_eq!(outcome.outputs[0].variant.as_ref(), "ogg-opus");
    assert!(
        outcome
            .warnings
            .iter()
            .any(|warning| warning.code == "digest.transcription_failed")
    );
    assert!(audio_set(&outcome).tracks.is_empty());
}

#[tokio::test]
async fn transcription_never_uses_network_unless_configured() {
    let h = harness();
    assert_eq!(h.worker.config().sandbox().network(), NetworkPolicy::Deny);
    let src = source(&h.worker, "uploads/net.bin", &fixture("2.500", "")).await;
    let plain = run(&h.worker, &src, recipe(&[AudioContainer::OggOpus]))
        .await
        .expect("sem transcrição");
    assert!(plain.warnings.is_empty());
    assert!(audio_set(&plain).tracks.is_empty());

    let required = recipe(&[AudioContainer::OggOpus])
        .with_transcription(transcription(TranscriptionPolicy::Require, "Português"));
    let error = run(&h.worker, &src, required)
        .await
        .expect_err("provider ausente");
    assert!(matches!(error, DigestError::TranscriptionFailed));

    let best = recipe(&[AudioContainer::OggOpus])
        .with_transcription(transcription(TranscriptionPolicy::BestEffort, "Português"));
    let outcome = run(&h.worker, &src, best).await.expect("best effort");
    assert!(
        outcome
            .warnings
            .iter()
            .any(|warning| warning.code == "digest.transcription_failed")
    );
    assert_eq!(outcome.outputs.len(), 1);

    let configured = harness_with_transcribe();
    assert_eq!(
        configured.worker.config().sandbox().network(),
        NetworkPolicy::Deny
    );
    let src2 = source(
        &configured.worker,
        "uploads/net2.bin",
        &fixture("2.500", "transcribe=plain\n"),
    )
    .await;
    let local = recipe(&[AudioContainer::OggOpus])
        .with_transcription(transcription(TranscriptionPolicy::Require, "Português"));
    let outcome = run(&configured.worker, &src2, local)
        .await
        .expect("provider local");
    assert_eq!(audio_set(&outcome).tracks.len(), 1);
}

#[tokio::test]
async fn transcription_vtt_is_escaped_and_valid() {
    let h = harness_with_transcribe();
    let src = source(
        &h.worker,
        "uploads/vtt.bin",
        &fixture("2.500", "transcribe=vtt\n"),
    )
    .await;
    let chosen = recipe(&[AudioContainer::OggOpus])
        .with_transcription(transcription(TranscriptionPolicy::Require, "Português"));
    let outcome = run(&h.worker, &src, chosen).await.expect("vtt");
    let vtt_output = outcome
        .outputs
        .iter()
        .find(|output| output.variant.as_ref() == "transcript-vtt")
        .expect("vtt publicado");
    assert_eq!(vtt_output.media_type.as_str(), "text/vtt");
    let vtt = String::from_utf8(read_object(&h.worker, &vtt_output.path).await).expect("utf8");
    assert!(vtt.starts_with("WEBVTT\n\n"));
    assert!(!vtt.contains("<script>"));
    assert!(!vtt.contains("<b>"));
    assert!(vtt.contains("&lt;script&gt;"));
    assert!(vtt.contains("&lt;b&gt;"));
    assert!(vtt.contains("&amp;"));
    assert!(vtt.contains("segunda fala --&gt; fim"));
    let timing_lines: Vec<&str> = vtt.lines().filter(|line| line.contains("-->")).collect();
    assert_eq!(timing_lines.len(), 2);
    assert_eq!(timing_lines[0], "00:00:00.000 --> 00:00:01.000");
    assert_eq!(timing_lines[1], "00:00:01.000 --> 00:00:02.000");
    assert!(vtt.chars().all(|ch| ch == '\n' || !ch.is_control()));
}

#[tokio::test]
async fn transcription_sends_no_pii_to_logs() {
    let h = harness_with_transcribe();
    let src = source(
        &h.worker,
        "uploads/pii.bin",
        &fixture("2.500", "transcribe=fail\n"),
    )
    .await;
    let chosen = recipe(&[AudioContainer::OggOpus])
        .with_transcription(transcription(TranscriptionPolicy::Require, "Português"));
    let error = run(&h.worker, &src, chosen).await.expect_err("falha");
    let rendered = format!(
        "{error} {error:?} {} {:?} {:?}",
        error.code(),
        error.hint(),
        error.reproduce()
    );
    assert!(!rendered.contains("123.456.789-00"));
    assert!(!rendered.contains("secret"));
    assert!(!rendered.contains("duration="));
    assert!(!rendered.contains("input.bin"));
    assert!(std::error::Error::source(&error).is_none());

    let src2 = source(
        &h.worker,
        "uploads/pii2.bin",
        &fixture("2.500", "transcribe=plain\n"),
    )
    .await;
    let chosen2 = recipe(&[AudioContainer::OggOpus])
        .with_transcription(transcription(TranscriptionPolicy::Require, "Português"));
    let outcome = run(&h.worker, &src2, chosen2).await.expect("ok");
    let debug = format!("{outcome:?}");
    assert!(!debug.contains("123.456.789-00"));
    assert!(!debug.contains("transcricao simples"));
    assert!(outcome.warnings.is_empty());
}
