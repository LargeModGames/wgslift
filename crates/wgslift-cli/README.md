# wgslift-cli

The `wgslift` command translates HLSL shaders to WGSL.

<!-- unchecked: docs/cli.md runs these options -->
```sh
cargo install wgslift-cli
wgslift blur.hlsl -o blur.wgsl --reflect blur.json --validate
```

The [guide](https://github.com/LargeModGames/wgslift/blob/main/docs/cli.md) has every option,
the exit codes and the JSON, and the
[build scripts](https://github.com/LargeModGames/wgslift/blob/main/docs/build-scripts.md) for
CMake, C++ and C#. The library is the crate [`wgslift`](https://crates.io/crates/wgslift).

Licensed under the MIT license or the Apache License, Version 2.0, at your option.
