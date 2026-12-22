//! Workspace temporário 0700 por job, com nomes fixos, abertura confinada e limpeza em `Drop`.
//!
//! Toda leitura/escrita do host entra pelo descritor da raiz do workspace com `openat`,
//! `O_NOFOLLOW` por componente e sem travessia; uma ferramenta sandboxed não consegue induzir o
//! host a seguir symlink criado dentro do workspace para fora dele.

#![allow(
    clippy::redundant_pub_crate,
    reason = "workspace interno compartilhado por adaptadores privados"
)]

use std::fs::{self, DirBuilder, File};
use std::io::{Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{AtFlags, Mode, OFlags, mkdirat, open, openat, unlinkat};
use rustix::io::Errno;

use crate::contract::Sha256;
use crate::digest_error::DigestError;

static WORKSPACE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Workspace isolado do job; nunca aceita nome original de arquivo.
pub(crate) struct Workspace {
    dir: PathBuf,
    dir_file: File,
}

impl Workspace {
    /// Cria `workspace_root/digest-<fingerprint>-<pid>-<seq>` com modo 0700 e abre um fd seguro.
    pub(crate) fn create(workspace_root: &Path, fingerprint: &Sha256) -> Result<Self, DigestError> {
        commons_auy::auy_trace_result!(internal, "storage", "storage.digest.workspace.create", {
            Self::create_inner(workspace_root, fingerprint)
        })
    }

    fn create_inner(workspace_root: &Path, fingerprint: &Sha256) -> Result<Self, DigestError> {
        ensure_root(workspace_root)?;
        let sequence = WORKSPACE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let hex = fingerprint.to_hex();
        let short = hex.get(..16).ok_or(DigestError::ConfigInvalid)?;
        let name = format!("digest-{short}-{pid}-{sequence}");
        let dir = workspace_root.join(name);
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(DigestError::io)?;
        let fd = open(
            &dir,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(map_open_errno)?;
        Ok(Self {
            dir,
            dir_file: File::from(fd),
        })
    }

    /// Diretório absoluto do workspace (para argv de ferramenta e sandbox).
    pub(crate) fn path(&self) -> &Path {
        &self.dir
    }

    /// Abre a entrada fixa para leitura sem seguir symlink.
    pub(crate) fn open_input(&self) -> Result<File, DigestError> {
        self.open_file("input.bin")
    }

    /// Cria/trunca a entrada fixa com modo 0600 sem seguir symlink.
    pub(crate) fn create_input(&self) -> Result<File, DigestError> {
        commons_auy::auy_trace_result!(
            internal,
            "storage",
            "storage.digest.workspace.create_input",
            {
                self.open_beneath(
                    "input.bin",
                    OFlags::WRONLY | OFlags::CREATE | OFlags::TRUNC,
                    Mode::from_raw_mode(0o600),
                )
            }
        )
    }

    /// Tamanho regular da entrada fixa.
    pub(crate) fn input_size(&self) -> Result<u64, DigestError> {
        self.relative_size("input.bin")
    }

    /// Lê a entrada fixa com teto explícito antes de alocar.
    pub(crate) fn read_input_limited(&self, max: u64) -> Result<Vec<u8>, DigestError> {
        commons_auy::auy_trace_result!(
            internal,
            "storage",
            "storage.digest.workspace.read_input",
            { self.read_relative_limited("input.bin", max) }
        )
    }

    /// Abre um arquivo de saída fixo para leitura sem seguir symlink.
    pub(crate) fn open_output(&self, file_name: &str) -> Result<File, DigestError> {
        if !valid_file_name(file_name) {
            return Err(DigestError::ConfigInvalid);
        }
        self.open_file(file_name)
    }

    /// Grava bytes em arquivo 0600 com nome fixo interno e `O_NOFOLLOW`.
    pub(crate) fn write_output(&self, file_name: &str, bytes: &[u8]) -> Result<(), DigestError> {
        traced_sync!(
            internal,
            "storage",
            "storage.digest.workspace.write_output",
            {
                if !valid_file_name(file_name) {
                    return Err(DigestError::ConfigInvalid);
                }
                self.write_relative(file_name, bytes)
            }
        )
    }

    /// Cria/trunca um arquivo de saída fixo para escrita incremental, sem symlink.
    pub(crate) fn create_output(&self, file_name: &str) -> Result<File, DigestError> {
        if !valid_file_name(file_name) {
            return Err(DigestError::ConfigInvalid);
        }
        self.open_beneath(
            file_name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::TRUNC,
            Mode::from_raw_mode(0o600),
        )
    }

    /// Lê um arquivo interno validado sem seguir symlink.
    pub(crate) fn read_output(&self, file_name: &str) -> Result<Vec<u8>, DigestError> {
        if !valid_file_name(file_name) {
            return Err(DigestError::ConfigInvalid);
        }
        self.read_relative_limited(file_name, u64::MAX)
    }

    /// Lê um arquivo interno validado com teto explícito.
    pub(crate) fn read_output_limited(
        &self,
        file_name: &str,
        max: u64,
    ) -> Result<Vec<u8>, DigestError> {
        traced_sync!(
            internal,
            "storage",
            "storage.digest.workspace.read_output",
            {
                if !valid_file_name(file_name) {
                    return Err(DigestError::ConfigInvalid);
                }
                self.read_relative_limited(file_name, max)
            }
        )
    }

    /// Tamanho de arquivo interno validado sem seguir symlink.
    pub(crate) fn output_size(&self, file_name: &str) -> Result<u64, DigestError> {
        if !valid_file_name(file_name) {
            return Err(DigestError::ConfigInvalid);
        }
        self.relative_size(file_name)
    }

    /// Remove um arquivo interno validado; ausente é sucesso.
    pub(crate) fn remove_output(&self, file_name: &str) -> Result<(), DigestError> {
        if !valid_file_name(file_name) {
            return Err(DigestError::ConfigInvalid);
        }
        match unlinkat(&self.dir_file, file_name, AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => Ok(()),
            Err(error) => Err(DigestError::io(std::io::Error::from(error))),
        }
    }

    /// Garante um subdiretório de nome fixo (ex.: `out`) sem symlink.
    pub(crate) fn ensure_dir(&self, name: &str) -> Result<(), DigestError> {
        if !valid_component(name) {
            return Err(DigestError::ConfigInvalid);
        }
        match mkdirat(&self.dir_file, name, Mode::from_raw_mode(0o700)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(error) => return Err(DigestError::io(std::io::Error::from(error))),
        }
        let fd = openat(
            &self.dir_file,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(map_open_errno)?;
        drop(fd);
        Ok(())
    }

    /// Tamanho de um caminho relativo confinado (ex.: `out/input.pdf`).
    pub(crate) fn relative_size(&self, relative: &str) -> Result<u64, DigestError> {
        let file = self.open_beneath(relative, OFlags::RDONLY, Mode::empty())?;
        let metadata = file.metadata().map_err(DigestError::io)?;
        Ok(metadata.len())
    }

    /// Lê um caminho relativo confinado com teto explícito.
    pub(crate) fn read_relative_limited(
        &self,
        relative: &str,
        max: u64,
    ) -> Result<Vec<u8>, DigestError> {
        let mut file = self.open_beneath(relative, OFlags::RDONLY, Mode::empty())?;
        let metadata = file.metadata().map_err(DigestError::io)?;
        if metadata.len() > max {
            return Err(DigestError::LimitExceeded);
        }
        let capacity = usize::try_from(metadata.len()).map_err(|_| DigestError::LimitExceeded)?;
        let mut out = Vec::new();
        out.try_reserve_exact(capacity)
            .map_err(|_| DigestError::LimitExceeded)?;
        file.read_to_end(&mut out).map_err(DigestError::io)?;
        let read_len = u64::try_from(out.len()).map_err(|_| DigestError::LimitExceeded)?;
        if read_len > max {
            return Err(DigestError::LimitExceeded);
        }
        Ok(out)
    }

    /// Grava um caminho relativo confinado (nomes fixos; cria só o arquivo final 0600).
    pub(crate) fn write_relative(&self, relative: &str, bytes: &[u8]) -> Result<(), DigestError> {
        let mut file = self.open_beneath(
            relative,
            OFlags::WRONLY | OFlags::CREATE | OFlags::TRUNC,
            Mode::from_raw_mode(0o600),
        )?;
        file.write_all(bytes).map_err(DigestError::io)?;
        file.sync_all().map_err(DigestError::io)?;
        Ok(())
    }

    fn open_file(&self, file_name: &str) -> Result<File, DigestError> {
        self.open_beneath(file_name, OFlags::RDONLY, Mode::empty())
    }

    fn open_beneath(&self, relative: &str, flags: OFlags, mode: Mode) -> Result<File, DigestError> {
        let mut current = self.dir_file.try_clone().map_err(DigestError::io)?;
        let (dir, file_name) = match relative.rsplit_once('/') {
            Some((dir, name)) => (Some(dir), name),
            None => (None, relative),
        };
        if let Some(dir) = dir {
            current = open_dirs(current, dir)?;
        }
        validate_component(file_name)?;
        let fd = openat(
            &current,
            file_name,
            flags | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            mode,
        )
        .map_err(map_open_errno)?;
        Ok(File::from(fd))
    }
}

fn validate_component(raw: &str) -> Result<(), DigestError> {
    if valid_component(raw) {
        Ok(())
    } else {
        Err(DigestError::InputInvalid)
    }
}

fn open_dirs(mut current: File, dir: &str) -> Result<File, DigestError> {
    for part in dir.split('/') {
        current = open_dir_component(&current, part)?;
    }
    Ok(current)
}

fn open_dir_component(parent: &File, part: &str) -> Result<File, DigestError> {
    validate_component(part)?;
    let fd = openat(
        parent,
        part,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(map_open_errno)?;
    Ok(File::from(fd))
}

impl Drop for Workspace {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.dir).is_err() {
            // Limpeza best-effort no Drop; a varredura de boot cobre crash/SIGKILL.
        }
    }
}

fn map_open_errno(error: Errno) -> DigestError {
    match error {
        Errno::LOOP | Errno::NOTDIR | Errno::ISDIR | Errno::INVAL => DigestError::InputInvalid,
        other => DigestError::io(std::io::Error::from(other)),
    }
}

fn ensure_root(root: &Path) -> Result<(), DigestError> {
    match fs::symlink_metadata(root) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(DigestError::ConfigInvalid);
            }
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(root)
            .map_err(DigestError::io),
        Err(error) => Err(DigestError::io(error)),
    }
}

/// Remove workspaces `digest-*` órfãos na raiz configurada; retorna a quantidade removida.
pub(crate) fn sweep_stale(root: &Path) -> Result<u32, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.workspace.sweep", {
        sweep_stale_inner(root)
    })
}

fn sweep_stale_inner(root: &Path) -> Result<u32, DigestError> {
    if !root.exists() {
        return Ok(0);
    }
    let mut removed = 0_u32;
    let entries = fs::read_dir(root).map_err(DigestError::io)?;
    for entry in entries {
        let entry = entry.map_err(DigestError::io)?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with("digest-") {
            continue;
        }
        let path = entry.path();
        if entry.file_type().map_err(DigestError::io)?.is_dir() {
            fs::remove_dir_all(&path).map_err(DigestError::io)?;
        } else {
            fs::remove_file(&path).map_err(DigestError::io)?;
        }
        removed = removed.saturating_add(1);
    }
    Ok(removed)
}

fn valid_file_name(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw != "."
        && raw != ".."
        && raw
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn valid_component(raw: &str) -> bool {
    !raw.is_empty()
        && raw != "."
        && raw != ".."
        && raw
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}
