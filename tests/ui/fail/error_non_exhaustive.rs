// invariant: storage.error.non_exhaustive
// expected: E0004: Error não exaustivo exige braço _
use storage_auy::Error;

fn classify(error: Error) -> u8 {
    match error {
        Error::InvalidPath => 1,
    }
}

fn main() {}
