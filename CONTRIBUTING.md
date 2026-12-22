# Contributing to wgslift

You do not need to write code to help. A shader that fails is the most useful report.

- [Ways to help](#ways-to-help)
- [Set up](#set-up)
- [Where things live](#where-things-live)
- [Fix a shader that fails](#fix-a-shader-that-fails)
- [Before you open a PR](#before-you-open-a-pr)
- [Sources that you must not use](#sources-that-you-must-not-use)
- [After you open a PR](#after-you-open-a-pr)
- [Using AI tools](#using-ai-tools)
- [Questions](#questions)

## Ways to help

- **Send a shader that fails**, with the [issue form](https://github.com/LargeModGames/wgslift/issues/new?template=shader-fails.yml).
  Make it as small as you can, and paste only code that you may share.
- **Test on your setup.** Try the output in your wgpu program or browser and say what breaks.
- **Improve a guide** in `docs/`. A test runs the code blocks, see [How the guides are checked](docs/testing.md#how-the-guides-are-checked).
- **Write code.** Open an issue first for a new feature or a large refactor.

## Set up

1. Install Rust with [rustup](https://rustup.rs). The minimum version is the `rust-version` in `Cargo.toml`.
2. Fork the repository, clone your fork, and make a branch from `main`.

## Where things live

| Path | What it is |
| --- | --- |
| `crates/wgslift-syntax/` | The front end: preprocessor, lexer, parser and syntax tree |
| `crates/wgslift/src/sema/` | The types, the HLSL intrinsics, and the typed IR (`ir.rs`) |
| `crates/wgslift/src/lower/` | The IR becomes a form that WGSL can print: resources, layouts, bounds checks |
| `crates/wgslift/src/wgsl/` | The WGSL writer |
| `crates/wgslift/src/reflection.rs` | The reflection, and its JSON |
| `crates/wgslift-cli/` | The `wgslift` command, and the test of the guides |
| `docs/`, `examples/` | The guides, and the programs that they show |

These are crates of their own, outside of the workspace:

| Path | What it is | Needs |
| --- | --- | --- |
| `conformance/` | Runs shaders with Direct3D and with wgslift, and compares the values | Windows and a GPU |
| `corpus/` | Translates the shaders of open-source projects and counts what fails | a download of about 120 MB |
| `demos/` | Two wgpu programs that translate HLSL while they run | a GPU |
| `playground/` | The page in the browser, with wgslift as WebAssembly | wasm-bindgen |
| `fuzz/` | Fuzz targets for `cargo fuzz` | a nightly toolchain |

## Fix a shader that fails

1. Make the shader small, and add it as a test: to `crates/wgslift/tests/` for a message or
   the text of the WGSL, to `conformance/cases/` for a wrong value.
2. Find out what FXC or DXC does with it. The reference is what Direct3D computes, not what
   the documentation says.
3. Fix the cause. When Direct3D and WGSL cannot agree, write it in
   [docs/semantics.md](docs/semantics.md).

## Before you open a PR

Run the local gate:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
```

- Run any cargo command after you edit a `Cargo.toml`, so that `Cargo.lock` is updated. CI
  builds with `--locked`.
- Add or update tests when you change behavior, and add a line under `Unreleased` in
  [CHANGELOG.md](CHANGELOG.md) for a change that users notice.
- When a test says that a guide or the feature list has old output, set
  `WGSLIFT_WRITE_DOCS=1`, run the test again, and read the diff.
- To fuzz, `cargo install cargo-fuzz` and run `cargo +nightly fuzz run parse` or
  `cargo +nightly fuzz run translate`. The second also checks the WGSL with naga.

[`ci.yml`](.github/workflows/ci.yml) runs the gate on Linux, Windows and macOS, builds with
the minimum Rust version, builds the API documentation, and compares the public API with the
last release. A `v*` tag publishes the three crates
([`release.yml`](.github/workflows/release.yml)).

## Sources that you must not use

- **Other shader translators.** wgslift is its own implementation. Do not copy code from
  DXC, glslang, Slang, SPIRV-Cross, HLSLcc, hlslparser, MojoShader, vkd3d and
  others. Work from the HLSL documentation, the WGSL specification, and what the compilers
  do when you run them.
- **Shaders without a licence.** Commit only shaders that you wrote, or that have a licence
  which permits it, with that licence noted. Never a shader from a preset pack or a game
  without one.

## After you open a PR

- **Title:** `type(scope): subject`, with a type in use here (`feat`, `fix`, `perf`, `refactor`, `docs`, `chore`, `ci`, `test`), for example `fix(parser): accept a trailing comma in an initializer`.
- **Description:** what changed and why, and the commands that you ran.
- **`Fixes #N`** only when the PR fixes the whole issue, because the issue closes on merge. Otherwise `Part of #N`.
- A maintainer reviews and squash-merges the PR.

## Using AI tools

AI tools are welcome. You are the author of your PR, whatever wrote the first draft:

- Read your whole diff before you open the PR, and be ready to explain any line of it.
- Run the checks yourself and paste their output. Do not claim a check that you did not run.
- Change only what the issue is about.
- Write the description yourself: what changed and why.

PRs that ignore the issue, delete unrelated content, or claim checks that were never run are
closed without a detailed review.

## Questions

Ask in [Discussions](https://github.com/LargeModGames/wgslift/discussions), or open an
[issue](https://github.com/LargeModGames/wgslift/issues) for a bug.
