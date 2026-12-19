//! Fuzzes the parsers for list, detail and download responses of the cloud API.
#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    instapi360_cloud::fuzzing::api_json(data);
});
