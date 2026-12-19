# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.0](https://github.com/sunsided/instapi360/compare/v0.1.0...v0.2.0) - 2026-12-19

### Added

- Add the unsafe-forbidden badge to the README
- Add contributing guide
- Add prek hooks and a README table of contents
- Add badges, install instructions and the MSRV to the README
- Add property tests for URL redaction and file name sanitizing
- Add fuzz targets for the API parsers, JWT decoding and URL redaction

### Changed

- Raise the MSRVs to versions the dependencies support
- Clear the pedantic clippy findings in the cloud library
- Document every item, private ones included
- Split the cloud client into modules by concern
- Enable the workspace lint table and forbid unsafe code
- Adopt REUSE licensing and ship license texts with the crates
- [**breaking**] harden downloads, session storage and login; drop unused signing
- classify auth errors before redacting the message
- add unit tests for config, error, model, session and store
- add MIT and Apache-2.0 license texts
- redact URLs in API errors and ignore coverMd5 as file hash
- add US region, read-only parts command and safe fallback file name
