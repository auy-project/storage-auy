//! Sem subscriber, a instrumentação não lê o relógio nem emite eventos.
#![allow(
    clippy::expect_used,
    clippy::missing_panics_doc,
    clippy::unwrap_used,
    reason = "teste observa o relógio instalado para provar custo zero sem subscriber"
)]

use std::sync::atomic::{AtomicBool, Ordering};

use commons_auy::telemetry::{Clock, set_clock};
use storage_auy::{Error, MediaType, ObjectPath};

struct FlagClock;

static CLOCK_CALLED: AtomicBool = AtomicBool::new(false);

impl Clock for FlagClock {
    fn now_ns(&self) -> u64 {
        CLOCK_CALLED.store(true, Ordering::SeqCst);
        0
    }
}

static CLOCK: FlagClock = FlagClock;

#[test]
fn disabled_instrumentation_does_not_query_clock() {
    set_clock(&CLOCK);
    let parsed = ObjectPath::parse("dir/file.bin").expect("path válido");
    assert_eq!(parsed.as_str(), "dir/file.bin");
    assert!(matches!(ObjectPath::parse("../x"), Err(Error::InvalidPath)));
    let media = MediaType::try_new("image/png").expect("media válida");
    assert_eq!(media.as_str(), "image/png");
    assert!(!CLOCK_CALLED.load(Ordering::SeqCst));
}
