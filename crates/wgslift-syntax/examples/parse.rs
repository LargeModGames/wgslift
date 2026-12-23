//! Parses a shader and lists its functions.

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
