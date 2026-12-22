//! Provas do runner sandbox: wrapper obrigatório, hash/versão, argv fixo, env limpo e timeout.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::indexing_slicing,
    reason = "testes de sandbox com executáveis falsos determinísticos"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256 as Sha256Hasher};

use crate::contract::Sha256;
use crate::digest_config::{
    DigestConfig, DigestLimits, DigestLimitsInput, NetworkPolicy, SandboxConfig,
    SandboxConfigInput, ToolConfig, ToolConfigInput,
};
use crate::digest_error::DigestError;
use crate::digest_runner::ToolRunner;
use crate::digest_workspace::Workspace;
use tempfile::TempDir;

fn sha256_file(path: &Path) -> Sha256 {
    let bytes = fs::read(path).expect("ler binário");
    let value: [u8; 32] = Sha256Hasher::digest(&bytes).into();
    Sha256::from_bytes(value)
}

fn limits() -> DigestLimits {
    DigestLimits::new(DigestLimitsInput {
        max_input_bytes: 1024,
        max_output_bytes: 1024,
        max_total_output_bytes: 2048,
        max_outputs: 4,
        max_workspace_bytes: 4096,
        max_depth: 1,
        max_timeout: Duration::from_secs(10),
    })
    .expect("limites")
}

fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).expect("escrever script");
    let mut perms = fs::metadata(&path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).expect("perm");
    path
}

fn sandbox(workspace_root: &Path, wrapper: &Path, extra: Vec<PathBuf>) -> SandboxConfig {
    SandboxConfig::new(SandboxConfigInput {
        wrapper: wrapper.to_path_buf(),
        wrapper_sha256: sha256_file(wrapper),
        workspace_root: workspace_root.to_path_buf(),
        network: NetworkPolicy::Deny,
        extra_ro_binds: extra,
    })
    .expect("sandbox")
}

fn tool(role: &str, script: &Path, version: &str) -> ToolConfig {
    ToolConfig::new(ToolConfigInput {
        role: role.into(),
        program: script.to_path_buf(),
        version: version.into(),
        sha256: sha256_file(script),
        timeout: Duration::from_secs(5),
        version_arg: "--version".into(),
    })
    .expect("tool")
}

fn config(sandbox_cfg: SandboxConfig, tools: Vec<ToolConfig>) -> DigestConfig {
    DigestConfig::new(limits(), sandbox_cfg, tools).expect("config")
}

#[tokio::test]
async fn sandbox_missing_is_error_not_unsandboxed_execution() {
    let temp = TempDir::new().expect("temp");
    let bin = temp.path().join("bin");
    fs::create_dir_all(&bin).expect("bin");
    let script = write_script(&bin, "marker-tool", "#!/bin/sh\necho ran > marker\n");
    let workspace = Workspace::create(temp.path(), &Sha256::from_bytes([1; 32])).expect("ws");
    let missing_wrapper = temp.path().join("missing-bwrap");
    fs::write(&missing_wrapper, b"not-exec").expect("arquivo");
    let sandbox_cfg = SandboxConfig::new(SandboxConfigInput {
        wrapper: missing_wrapper,
        wrapper_sha256: Sha256::from_bytes([9; 32]),
        workspace_root: temp.path().to_path_buf(),
        network: NetworkPolicy::Deny,
        extra_ro_binds: vec![bin.clone()],
    })
    .expect("config");
    let tool_cfg = tool("probe", &script, "fake 1");
    let cfg = config(sandbox_cfg, vec![tool_cfg]);
    let error = ToolRunner::new(&cfg)
        .run(&workspace, "probe", &["fixed"])
        .await
        .expect_err("sem sandbox deve falhar");
    assert!(matches!(error, DigestError::SandboxUnavailable));
    assert!(!workspace.path().join("marker").exists());
}

#[tokio::test]
async fn tool_runner_never_uses_shell_or_user_args() {
    let temp = TempDir::new().expect("temp");
    let bin = temp.path().join("bin");
    let root = temp.path().join("workspaces");
    fs::create_dir_all(&bin).expect("bin");
    fs::create_dir_all(&root).expect("root");
    let script = write_script(
        &bin,
        "record-tool",
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'fake 1.0'; exit 0; fi\nprintf '%s\\n' \"$@\" > argv.log\nprintf '%s\\n' \"$HOME\" > env.log\npwd > cwd.log\nprintf '%s\\n' \"$PATH\" > path.log\necho 'stdout-ok'\n",
    );
    let wrapper = PathBuf::from("/usr/bin/bwrap");
    let sandbox_cfg = sandbox(&root, &wrapper, vec![bin.clone()]);
    let tool_cfg = tool("record", &script, "fake 1.0");
    let cfg = config(sandbox_cfg, vec![tool_cfg]);
    let workspace = Workspace::create(&root, &Sha256::from_bytes([2; 32])).expect("ws");
    let output = ToolRunner::new(&cfg)
        .run(&workspace, "record", &["fixed-one", "fixed-two"])
        .await
        .expect("execução");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "stdout-ok\n");
    let argv = String::from_utf8(workspace.read_output("argv.log").expect("argv")).expect("utf8");
    assert_eq!(argv, "fixed-one\nfixed-two\n");
    let env_home = String::from_utf8(workspace.read_output("env.log").expect("env")).expect("utf8");
    assert_eq!(env_home.trim_end(), workspace.path().to_string_lossy());
    let cwd = String::from_utf8(workspace.read_output("cwd.log").expect("cwd")).expect("utf8");
    assert_eq!(cwd.trim_end(), workspace.path().to_string_lossy());
    let path = String::from_utf8(workspace.read_output("path.log").expect("path")).expect("utf8");
    assert_eq!(path.trim_end(), "/usr/bin:/bin");
    assert!(!argv.contains('/'));
}

#[tokio::test]
async fn tool_version_or_hash_mismatch_fails() {
    let temp = TempDir::new().expect("temp");
    let bin = temp.path().join("bin");
    let root = temp.path().join("workspaces");
    fs::create_dir_all(&bin).expect("bin");
    fs::create_dir_all(&root).expect("root");
    let script = write_script(
        &bin,
        "ver-tool",
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'fake 1.0'; exit 0; fi\necho ran > marker\n",
    );
    let wrapper = PathBuf::from("/usr/bin/bwrap");
    let sandbox_cfg = sandbox(&root, &wrapper, vec![bin.clone()]);
    let good_tool = tool("ver", &script, "fake 1.0");
    let cfg = config(sandbox_cfg.clone(), vec![good_tool.clone()]);
    let workspace = Workspace::create(&root, &Sha256::from_bytes([3; 32])).expect("ws");
    let bad_version = ToolConfig::new(ToolConfigInput {
        role: "ver".into(),
        program: script.clone(),
        version: "fake 9.0".into(),
        sha256: sha256_file(&script),
        timeout: Duration::from_secs(5),
        version_arg: "--version".into(),
    })
    .expect("tool");
    let cfg_bad_version = config(sandbox_cfg, vec![bad_version]);
    let error = ToolRunner::new(&cfg_bad_version)
        .run(&workspace, "ver", &["x"])
        .await
        .expect_err("versão diverge");
    assert!(matches!(error, DigestError::ToolVersionMismatch));
    assert!(!workspace.path().join("marker").exists());

    let bad_hash = ToolConfig::new(ToolConfigInput {
        role: "ver".into(),
        program: script,
        version: "fake 1.0".into(),
        sha256: Sha256::from_bytes([0; 32]),
        timeout: Duration::from_secs(5),
        version_arg: "--version".into(),
    })
    .expect("tool");
    let cfg_bad_hash = config(cfg.sandbox().clone(), vec![bad_hash]);
    let error = ToolRunner::new(&cfg_bad_hash)
        .run(&workspace, "ver", &["x"])
        .await
        .expect_err("hash diverge");
    assert!(matches!(error, DigestError::ToolVersionMismatch));
    assert!(!workspace.path().join("marker").exists());
}

#[tokio::test]
async fn tool_timeout_and_stderr_are_sanitized() {
    let temp = TempDir::new().expect("temp");
    let bin = temp.path().join("bin");
    let root = temp.path().join("workspaces");
    fs::create_dir_all(&bin).expect("bin");
    fs::create_dir_all(&root).expect("root");
    let script = write_script(
        &bin,
        "slow-tool",
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'fake 1.0'; exit 0; fi\nsleep 5\n",
    );
    let wrapper = PathBuf::from("/usr/bin/bwrap");
    let sandbox_cfg = sandbox(&root, &wrapper, vec![bin.clone()]);
    let slow = ToolConfig::new(ToolConfigInput {
        role: "slow".into(),
        program: script.clone(),
        version: "fake 1.0".into(),
        sha256: sha256_file(&script),
        timeout: Duration::from_millis(100),
        version_arg: "--version".into(),
    })
    .expect("tool");
    let cfg = config(sandbox_cfg, vec![slow]);
    let workspace = Workspace::create(&root, &Sha256::from_bytes([4; 32])).expect("ws");
    let error = ToolRunner::new(&cfg)
        .run(&workspace, "slow", &["x"])
        .await
        .expect_err("timeout");
    assert!(matches!(error, DigestError::ToolTimeout));

    let failing = write_script(
        &bin,
        "fail-tool",
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'fake 1.0'; exit 0; fi\necho 'SEGREDO-BRUTO' >&2\nexit 7\n",
    );
    let tool_cfg = tool("fail", &failing, "fake 1.0");
    let cfg2 = config(cfg.sandbox().clone(), vec![tool_cfg]);
    let workspace2 = Workspace::create(&root, &Sha256::from_bytes([5; 32])).expect("ws");
    let error = ToolRunner::new(&cfg2)
        .run(&workspace2, "fail", &["x"])
        .await
        .expect_err("falha");
    let text = format!("{error} {error:?}");
    assert!(!text.contains("SEGREDO-BRUTO"));
    assert!(matches!(error, DigestError::ToolFailed));
}
