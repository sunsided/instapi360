---
applyTo: "**/*.rs"
---

# Rust code

- Every module (`//!`), type, field, variant, function, constant and macro has a doc
  comment. This includes private and `pub(crate)` items. Docs give the intent, invariants,
  units and error/panic conditions (`# Errors`, `# Panics`, `# Safety`). Docs do not repeat
  the name.
- Do not use `mod.rs` files. A module with children is `foo.rs` plus `foo/`. Put
  integration tests under `tests/it/`.
- Do not use separator comments (`// -----`, `// =====`). If a file needs sections, split
  it into submodules.
- Put a blank line after the closing `}` of a block statement if another statement follows.
  Also put a blank line between the logical phases of a function. Do not lump code together.
- Each function has one level of abstraction. Long loops (simulations, game ticks, solvers)
  are short drivers. They call documented step functions. If a block needs a "what" comment,
  extract the block into a function. Name the function after that comment.
- `clippy::pedantic` gives no warnings. Suppress a lint only with a scoped
  `#[expect(lint, reason = "...")]`. Never use `#[allow]`. Never suppress a lint at crate
  level.
- Do not use `unsafe` unless the crate opts out of `#![forbid(unsafe_code)]` with a
  documented reason. Each unsafe block has one operation and a `// SAFETY:` comment.
- Do not use lossy `as` casts. Use `From` to widen. Use `TryFrom` plus an error to narrow.
  Choose the overflow semantics for each operation (`checked_`, `saturating_`, `wrapping_`).
  Do not leave them to the build profile. Do not use float `==` except for exact values.
  Document the NaN behavior and the tolerances.
- On paths that external input can reach, do not use `unwrap`, `panic!`, `todo!` or
  unchecked indexing. At the boundary, change untrusted input into `Result` and into types
  that carry invariants. `expect` messages and `#[expect]` reasons give the invariant that
  makes them safe.
- If work or memory grows with the input, a documented limit bounds it. The code checks the
  limit before it allocates. Recursion has a documented maximum depth that the code
  enforces. If not, replace the recursion with iteration.
- Mermaid diagrams in doc comments must match the code that they describe. If the structure
  changes, update the diagrams.
- Write doc comments, code comments, `// SAFETY:` comments, `#[expect]` reasons and
  `expect`/`assert!` messages in ASD-STE100 Simplified Technical English (STE). Flag text
  that breaks STE: long sentences, passive voice, -ing forms, or two ideas in one sentence.
- Signed CDN URLs and session tokens must not reach logs, errors or terminal output. Errors
  that can hold a URL go through `redact_urls`. `reqwest` errors lose their URL in
  `From<reqwest::Error>`. Flag new output paths that skip this.
- API requests that carry the session token use the `api` client and its redirect policy.
  Only CDN downloads use the plain `http` client.
- The JSON parsers in `instapi360-cloud` read untrusted API data. They return `Option` or
  empty values for unknown shapes. They never panic. The `fuzz/` targets call them through
  the `fuzzing` feature. If a parser changes, keep its fuzz target working.
- Files that hold secrets (`session.json`) are written with `write_private`: owner-only
  and atomic.
