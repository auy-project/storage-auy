//! Teste real (ignorado por padrão) de conversão com `LibreOffice` do ambiente.
#![cfg(all(feature = "digest-docs", feature = "memory"))]
#![allow(
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::unwrap_used,
    reason = "teste real condicional com ferramenta instalada no ambiente"
)]

#[path = "digest_docs/support.rs"]
mod support;

use std::time::Duration;

use storage_auy::{DocumentInputFormat, DocumentOutput, PdfProfile};
use support::{Env, recipe};

#[tokio::test]
#[ignore = "ferramenta real varia por instalação; verapdf ausente no ambiente"]
async fn docs_real_libreoffice_txt_to_pdf() {
    let env = Env::new();
    let tool = env.tool(
        "libreoffice",
        "real-lo",
        "#!/bin/sh\nexec /usr/bin/libreoffice \"$@\"\n",
        "LibreOffice",
        "--version",
        Duration::from_secs(30),
    );
    let limits = storage_auy::DigestLimits::new(storage_auy::DigestLimitsInput {
        max_input_bytes: 1_048_576,
        max_output_bytes: 1_048_576,
        max_total_output_bytes: 1_048_576,
        max_outputs: 8,
        max_workspace_bytes: 1_048_576,
        max_depth: 2,
        max_timeout: Duration::from_secs(60),
    })
    .expect("limites");
    let worker = env.worker(limits, vec![tool]);
    let outcome = env
        .run(
            &worker,
            recipe(
                DocumentInputFormat::Txt,
                vec![DocumentOutput::Pdf(PdfProfile::PdfA2b)],
            ),
            "src/real.txt",
            b"Texto real",
        )
        .await
        .expect("libreoffice real");
    let pdf = env.read_output(&outcome, "pdf").await;
    assert!(pdf.starts_with(b"%PDF"));
}
