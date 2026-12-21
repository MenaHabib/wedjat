# Contributing to Wedjat

Thanks for helping. This page covers what you need before your first pull request.

## License of contributions

What you contribute is licensed like the project itself, under the [AGPL-3.0-only](LICENSE), and you keep the copyright
in your work. There is no agreement to sign. By opening a pull request you confirm that you wrote the change yourself or
have the right to submit it under this license.

## Clean-room rule

Wedjat is an original implementation. **Do not copy code, text, icons, images, file formats, syntax, terminology,
examples or other material from other products, and do not decompile or disassemble them.** Base your work on public
documentation and your own observations of behavior. Write all user-facing text and documentation in your own words.

## Development setup

```bash
cargo build --workspace
```

```bash
cargo test --workspace
```

Before you push, run the same checks as CI:

```bash
cargo fmt --all -- --check
```

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

```bash
cargo deny check
```

## Dependencies

All third-party crates must use a license listed in [deny.toml](deny.toml), which all go together with the AGPL. If you
need one with another license, ask first. CI checks this with `cargo deny`.

## Source file headers

Start every new Rust source file with:

```rust
// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
```

followed by the short license notice used in the existing files.

## Pull requests

- Keep each pull request focused on one change, and include tests.
- Describe the user-visible behavior and how you verified it.
- Reference the related item in [docs/FEATURES.md](docs/FEATURES.md) or [docs/ROADMAP.md](docs/ROADMAP.md) when there is one.
