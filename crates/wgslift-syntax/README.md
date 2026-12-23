# wgslift-syntax

The front end of [wgslift](https://github.com/LargeModGames/wgslift): a preprocessor, a
lexer and a parser for HLSL, in Rust without dependencies. It reads the HLSL of FXC and of
DXC, up to HLSL 2021, and gives a syntax tree with the place of each node in the source.

<!-- from: crates/wgslift-syntax/examples/parse.rs -->
```rust
use wgslift_syntax::ast::Item;

fn main() {
    let source = "#define SCALE 2
        float4 main(float2 uv : TEXCOORD0) : SV_Target { return uv.xyxy * SCALE; }";
    let parsed = wgslift_syntax::parse("main.hlsl", source, Default::default());
    for diagnostic in &parsed.diagnostics {
        eprintln!("{}", diagnostic.display(&parsed.files));
    }
    for item in &parsed.unit.items {
        if let Item::Function(f) = item {
            println!("{}: {}", parsed.files.location(f.name.span), f.name.name);
        }
    }
}
```

To translate HLSL to WGSL, use the crate [`wgslift`](https://crates.io/crates/wgslift). It
has this crate as `wgslift::syntax`. The tree grows with the HLSL that wgslift reads, so expect
changes to it in each `0.x` release.

Licensed under the MIT license or the Apache License, Version 2.0, at your option.
