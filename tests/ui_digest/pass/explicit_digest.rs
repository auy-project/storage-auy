use std::path::PathBuf;
use std::time::Duration;
use storage_auy::{
    CopyRecipe, DigestConfig, DigestLimits, DigestLimitsInput, DigestPlan, DigestRecipe,
    Etag, NetworkPolicy, ObjectPath, SandboxConfig, SandboxConfigInput, Sha256, SourceRef,
    ToolConfig, ToolConfigInput,
};

fn main() {
    let limits = DigestLimits::new(DigestLimitsInput {
        max_input_bytes: 1024,
        max_output_bytes: 1024,
        max_total_output_bytes: 2048,
        max_outputs: 4,
        max_workspace_bytes: 4096,
        max_depth: 1,
        max_timeout: Duration::from_secs(10),
    })
    .expect("limites");
    let sandbox = SandboxConfig::new(SandboxConfigInput {
        wrapper: PathBuf::from("/usr/bin/bwrap"),
        wrapper_sha256: Sha256::from_bytes([0; 32]),
        workspace_root: PathBuf::from("/tmp/storage-auy-ui"),
        network: NetworkPolicy::Deny,
        extra_ro_binds: Vec::new(),
    })
    .expect("sandbox");
    let tool = ToolConfig::new(ToolConfigInput {
        role: "ffmpeg".into(),
        program: PathBuf::from("/usr/bin/ffmpeg"),
        version: "ffmpeg".into(),
        sha256: Sha256::from_bytes([1; 32]),
        timeout: Duration::from_secs(5),
        version_arg: "-version".into(),
    })
    .expect("tool");
    let config = DigestConfig::new(limits, sandbox, vec![tool]).expect("config");
    let source = SourceRef::new(
        ObjectPath::parse("doc.bin").expect("path"),
        Etag::try_new("etag".into()).expect("etag"),
        4,
        None,
    );
    let recipe = DigestRecipe::Copy(CopyRecipe::new());
    let plan = DigestPlan::build(source, &recipe, config.limits()).expect("plano");
    assert_eq!(plan.schema_version(), 1);
}
