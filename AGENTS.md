# Agent Guide for `fd`

This document provides the essential context AI coding agents need to work effectively in the `fd` repository.

## Project Overview

`fd` is a simple, fast, and user-friendly command-line alternative to the Unix `find` utility. It is written in Rust and prioritizes sensible defaults: recursive search, regex matching, smart case, colored output, and respect for `.gitignore` files.

- **Repository:** https://github.com/sharkdp/fd
- **Crate name:** `fd-find`
- **Version:** 10.4.2
- **License:** MIT OR Apache-2.0
- **Maintainers:** sharkdp, tmccombs, tavianator

## Technology Stack

- **Language:** Rust (Edition 2024)
- **MSRV:** 1.90.0
- **CLI framework:** `clap` v4 with derive macros; optional `clap_complete` for shell completions
- **Regex engine:** `regex`, `regex-syntax`, `aho-corasick`
- **Directory traversal:** `ignore` crate (parallel, gitignore-aware walker)
- **Colors:** `lscolors` + `nu-ansi-term`
- **Channel-based parallelism:** `crossbeam-channel`
- **Time parsing:** `jiff`
- **Memory allocator:** `tikv-jemallocator` (optional, default-enabled on most Unix platforms; explicitly disabled on macOS, Windows, Android, BSDs, illumos, 32-bit musl, and riscv64)
- **Other key crates:** `anyhow`, `globset`, `normpath`, `faccess`, `etcetera`, `ctrlc`, `argmax`

## Project Structure

```
src/
├── main.rs           # Entry point, Opts parsing → Config → walk::scan
├── cli.rs            # Clap derive struct with all CLI arguments (~950 lines)
├── config.rs         # Resolved Config struct consumed by the walker
├── walk.rs           # Core filesystem scanning (ignore::WalkParallel, channels, batching)
├── dir_entry.rs      # Wrapper around ignore::DirEntry + broken-symlink support
├── output.rs         # Printing results: plain, LS_COLORS, hyperlinks, format templates
├── filetypes.rs      # File type filtering (files, dirs, symlinks, devices, etc.)
├── filesystem.rs     # Filesystem helper utilities
├── regex_helper.rs   # Regex analysis for smart case and hidden-file hints
├── exit_codes.rs     # Exit code definitions and merging logic
├── error.rs          # Error printing helpers
├── hyperlink.rs      # Terminal hyperlink (OSC 8) generation
├── exec/             # Command execution subsystem (-x / -X)
│   ├── mod.rs        # CommandSet, CommandTemplate, CommandBuilder
│   ├── command.rs    # Spawning commands and buffering output
│   └── job.rs        # Parallel job dispatch
├── filter/           # Result filtering
│   ├── mod.rs
│   ├── size.rs       # --size filters
│   ├── time.rs       # --changed-within / --changed-before filters
│   └── owner.rs      # Unix --owner filters
├── fmt/              # Format template parsing (--format, placeholders)
│   ├── mod.rs        # FormatTemplate, Token enum
│   └── input.rs      # Path manipulation helpers for templates

tests/
├── tests.rs          # Integration tests (~2800 lines, uses test_case macro)
└── testenv/mod.rs    # TestEnv harness: temp dirs, fixtures, binary execution, diff output
```

## Build, Test, and Development Commands

```bash
# Debug build
cargo build

# Release build (Makefile default)
cargo build --profile release --locked

# Run all tests (unit + integration)
cargo test

# Formatting check
cargo fmt -- --check

# Linting (warnings are errors in CI)
cargo clippy --all-targets --all-features -- -Dwarnings

# Build completions via Makefile
make completions

# Install binary, completions, and man page
make install
```

## Testing Strategy

- **Unit tests:** Embedded `#[cfg(test)]` modules in `exit_codes.rs`, `exec/mod.rs`, `fmt/mod.rs`, and `hyperlink.rs`.
- **Integration tests:** `tests/tests.rs` runs the compiled `fd` binary against a temporary fixture tree created by `TestEnv` (`tests/testenv/mod.rs`).
- **TestEnv features:**
  - Creates temp directories with `.gitignore`, `.fdignore`, nested dirs, files, and symlinks.
  - Runs `fd` via `CARGO_BIN_EXE_fd`.
  - Normalizes output (path separators, line sorting) before comparing expected vs actual using the `diff` crate.
  - Supports asserting success, failure, and stderr error messages.
- **Default test fixtures** include hidden files, gitignored files, case-mixed filenames, and paths with spaces.
- When adding new behavior, prefer adding an integration test in `tests/tests.rs` using `TestEnv::new(...)` and `assert_output`.

## Code Style and Conventions

- `rustfmt` uses default settings (`rustfmt.toml` explicitly says `# Defaults are used`).
- Clippy warnings are treated as errors in CI.
- English is used for all comments, documentation, and user-facing strings.
- Error messages should be helpful and suggest alternatives (e.g., suggest `--full-path` or `--hidden`).
- Platform-specific code uses `cfg(unix)`, `cfg(windows)`, and targeted `cfg(target_os = ...)` blocks.
- If a change affects user-visible behavior, add an entry to `CHANGELOG.md` under the "Upcoming release" section.

## CI/CD and Deployment

- **Workflow:** `.github/workflows/CICD.yml`
- **Triggers:** pull requests, pushes to `master`, and tags (`v*`).
- **Jobs:**
  1. `ensure_cargo_fmt` — formatting gate.
  2. `lint_check` — clippy gate.
  3. `min_version` — build and test on MSRV.
  4. `build` — matrix of 14 targets (Linux glibc/musl, Windows MSVC/GNU, macOS Intel/ARM). Uses `cross` for Linux cross-compilation. On tags, creates tarballs/zip, `.deb` packages, and publishes GitHub releases.
  5. `winget` — publishes Windows packages to Winget on tags.
- **Packaging:** Release archives include the binary, `README.md`, licenses, `CHANGELOG.md`, man page (`doc/fd.1`), and shell completions (`autocomplete/`).

## Security and Platform Notes

- `fd` runs user-supplied regex patterns and spawns subprocesses via `-x`/`-X`. It uses `std::process::Command` directly (not a shell), which mitigates shell injection, but still executes arbitrary binaries.
- On Windows MSVC, the C runtime is statically linked (`.cargo/config.toml`) to avoid `vcruntime` DLL dependencies.
- `jemalloc` is disabled on platforms with known compatibility issues; any change to allocator gating must stay in sync between `Cargo.toml` and `src/main.rs`.
- Respect `.gitignore` and hidden-file semantics by default; do not break ignore-file handling without explicit tests.
