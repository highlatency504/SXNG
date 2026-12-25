# Engine language decision

SXNG uses Rust 2024 for the engine and runner, Rust with Tauri and a Svelte interface in TypeScript for the launcher, and C or C++ at native boundaries when platform interfaces or a justified third-party component require them.

Rust provides checked arithmetic, ownership and type-safe state for parsing, resource lifecycle and concurrency. The Windows x64 system ABI remains explicit at each exported function. Unsafe code is limited to the boundary requiring it and is documented with concrete pointer, ownership and lifetime invariants. Native dependencies must have recorded provenance and compatible terms.

Use the pinned toolchain in `Engine/rust-toolchain.toml`, Cargo lockfile, formatter and Clippy. Maintain separate UI, engine and interoperability interfaces. A language change requires a documented design decision and measurable evidence against the current implementation.
