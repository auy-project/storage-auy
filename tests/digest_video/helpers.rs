//! Helpers de execução/asserção comuns aos casos de `digest-video`.
#![allow(
    clippy::redundant_pub_crate,
    reason = "módulo de teste compartilhado pelo binário de integração"
)]

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::support::{Harness, put_source, read_object, video_fixture};
use storage_auy::digest::{
    DigestError, DigestJob, DigestOutcome, DigestOutput, DigestRecipe, VideoRecipe,
};

static SOURCE_SEQUENCE: AtomicUsize = AtomicUsize::new(0);

pub(super) async fn execute(
    harness: &Harness,
    recipe: VideoRecipe,
) -> Result<DigestOutcome, DigestError> {
    let sequence = SOURCE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let path = format!("src/clip-{sequence}.webm");
    let source = put_source(&harness.storage, &path, video_fixture()).await;
    harness
        .worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe)))
        .await
}

pub(super) fn output<'a>(outcome: &'a DigestOutcome, variant: &str) -> &'a DigestOutput {
    outcome
        .outputs
        .iter()
        .find(|item| item.variant.as_ref() == variant)
        .expect("variante publicada")
}

pub(super) async fn output_text(
    harness: &Harness,
    outcome: &DigestOutcome,
    variant: &str,
) -> String {
    let item = output(outcome, variant);
    let bytes = read_object(&harness.storage, &item.path).await;
    String::from_utf8(bytes).expect("saída utf-8")
}

pub(super) fn args_line(text: &str) -> &str {
    text.lines()
        .find(|line| line.starts_with("ARGS"))
        .expect("linha ARGS")
}

pub(super) fn has_extension(path: &str, wanted: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(wanted))
}

pub(super) fn assert_minimal_env(env_text: &str) {
    let allowed = [
        "PATH=",
        "HOME=",
        "TMPDIR=",
        "XDG_CONFIG_HOME=",
        "XDG_CACHE_HOME=",
        "LANG=",
        "LC_ALL=",
        "TZ=",
        "SOURCE_DATE_EPOCH=",
        "PWD=",
        "SHLVL=",
        "_=",
    ];
    for line in env_text.lines().filter(|line| !line.is_empty()) {
        assert!(
            allowed.iter().any(|prefix| line.starts_with(prefix)),
            "env inesperado: {line}"
        );
    }
    assert!(env_text.contains("SOURCE_DATE_EPOCH=0"));
    assert!(env_text.contains("PATH=/usr/bin:/bin"));
    assert!(env_text.contains("LANG=C.UTF-8"));
    assert!(env_text.contains("LC_ALL=C.UTF-8"));
    assert!(env_text.contains("TZ=UTC"));
    assert!(!env_text.contains("segredo"));
    assert!(
        env_text
            .lines()
            .any(|line| line.starts_with("HOME=") && line.contains("/workspaces/digest-"))
    );
}

pub(super) fn assert_no_network(net_text: &str) {
    assert!(
        !net_text.contains("00000000"),
        "rota default visível: {net_text}"
    );
    assert!(!net_text.lines().any(|line| {
        line.starts_with("eth") || line.starts_with("enp") || line.starts_with("wlan")
    }));
}

pub(super) fn assert_webm_args(args: &str, scale: &str, crf: &str, audio: &str, metadata: &str) {
    assert!(args.contains(" -i input.bin"));
    assert!(args.contains(&format!("scale={scale}")));
    assert!(args.contains("-c:v libsvtav1"));
    assert!(args.contains("-c:a libopus"));
    assert!(args.contains(&format!("-crf {crf}")));
    assert!(args.contains(&format!("-b:a {audio}")));
    assert!(args.contains("-f webm"));
    assert!(args.contains(&format!("-map_metadata {metadata}")));
    assert!(!args.contains("libx264"));
    assert!(!args.contains("movflags"));
}

pub(super) fn assert_mp4_args(args: &str, scale: &str, crf: &str, audio: &str, metadata: &str) {
    assert!(args.contains(" -i input.bin"));
    assert!(args.contains(&format!("scale={scale}")));
    assert!(args.contains("-c:v libx264"));
    assert!(args.contains("-c:a aac"));
    assert!(args.contains(&format!("-crf {crf}")));
    assert!(args.contains(&format!("-b:a {audio}")));
    assert!(args.contains(&format!("-map_metadata {metadata}")));
    assert!(args.contains("-movflags +faststart"));
    assert!(args.contains("-f mp4"));
    assert!(!args.contains("libsvtav1"));
}

pub(super) fn assert_runner_args(args: &str) {
    assert!(args.contains(" -i input.bin"));
    assert!(args.contains("-c:v libsvtav1"));
    assert!(args.contains("-c:a libopus"));
    assert!(!args.contains("segredo-original"));
    assert!(!args.contains("privado"));
    assert!(!args.contains("/bin/sh"));
    assert!(!args.contains(" -c "));
    assert!(!args.contains(';') && !args.contains('|'));
}
