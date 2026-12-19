//! Fuzzes URL redaction: no input may panic, and no http(s) URL may survive.
#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    instapi360_cloud::fuzzing::redact(text);
});
