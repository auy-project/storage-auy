#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "testes com variantes determinísticas do erro"
)]

use std::error::Error as StdError;
use std::mem::size_of;

use commons_auy::diagnostic::Code;

use super::Error;

fn all_errors() -> Vec<Error> {
    vec![
        Error::InvalidPath,
        Error::NotFound,
        Error::StateConflict,
        Error::PreconditionFailed,
        Error::InvalidRange,
        Error::TooLarge,
        Error::IntegrityMismatch,
        Error::UnsupportedCapability,
        Error::ConfigInvalid,
        Error::Io {
            source: Box::new(std::io::Error::other("secret-path /tmp/token-abc")),
        },
        Error::Timeout,
        Error::TokenInvalid,
        Error::TokenExpired,
        Error::WrongOperation,
    ]
}

#[test]
fn error_codes_are_valid_diagnostic_codes() {
    for error in all_errors() {
        let code = error.code();
        assert!(code.starts_with("storage."));
        assert!(Code::try_new(code).is_ok(), "código inválido: {code}");
    }
}

#[test]
fn error_exit_codes_are_canonical() {
    let expected = [
        (Error::InvalidPath, 2),
        (Error::NotFound, 3),
        (Error::StateConflict, 4),
        (Error::PreconditionFailed, 4),
        (Error::InvalidRange, 2),
        (Error::TooLarge, 2),
        (Error::IntegrityMismatch, 4),
        (Error::UnsupportedCapability, 7),
        (Error::ConfigInvalid, 7),
        (Error::Timeout, 6),
        (Error::TokenInvalid, 2),
        (Error::TokenExpired, 2),
        (Error::WrongOperation, 2),
    ];
    for (error, code) in expected {
        assert_eq!(error.exit_code(), code);
    }
    assert_eq!(Error::io(std::io::Error::other("io")).exit_code(), 5);
}

#[test]
fn error_only_timeout_is_retryable() {
    for error in all_errors() {
        assert_eq!(error.retryable(), matches!(error, Error::Timeout));
    }
}

#[test]
fn error_display_debug_hide_seed_values() {
    let error = Error::Io {
        source: Box::new(std::io::Error::other("secret-path /tmp/token-abc")),
    };
    let display = error.to_string();
    let debug = format!("{error:?}");
    assert!(!display.contains("secret-path"));
    assert!(!display.contains("token-abc"));
    assert!(!debug.contains("secret-path"));
    assert!(!debug.contains("token-abc"));
    assert!(display.contains("storage I/O failure"));
    assert!(debug.contains("Io"));
    assert!(error.source().is_some());
    assert!(Error::NotFound.source().is_none());
}

#[test]
fn error_reproduce_commands_exist() {
    for error in all_errors() {
        let command = error.reproduce();
        assert!(command.starts_with("cargo test -p storage-auy"));
        assert!(!command.contains('/'));
        if let Some(hint) = error.hint() {
            assert!(!hint.is_empty());
        }
    }
}

#[test]
fn error_size_budget_holds() {
    assert!(size_of::<Error>() <= 128);
}
