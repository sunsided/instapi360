//! Fuzzes the JWT payload decoder that reads tokens from the browser and the user.
#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|token: &str| {
    instapi360_cloud::fuzzing::jwt(token);
});
