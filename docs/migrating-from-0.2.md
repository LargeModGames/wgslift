# Migrating from 0.2

What to change in a host that uses wgslift 0.2.0.

**Set the dialect first.** The default was Direct3D 9, and is now `Dialect::modern()`. A host that
only reads `Output::wgsl` compiles without changes, but its Direct3D 9 shaders give other results
until it sets `dialect: Dialect::d3d9_legacy()`, or `--dialect d3d9` on the command line.

The reflection has a new shape, and some results differ.

The code after "0.2" compiles with 0.2.0, the other code with this version.

- [The reflection](#the-reflection)
- [Options and dialects](#options-and-dialects)
- [Results that differ](#results-that-differ)
- [HLSL that is an error now](#hlsl-that-is-an-error-now)
- [The command line](#the-command-line)
- [The syntax tree](#the-syntax-tree)

## The reflection

`Reflection` has one list, `bindings`, in place of `group`, `uniform_buffer` and
`textures`.

| 0.2 | Now |
| --- | --- |
| `reflection.group` | `binding.group`, for each binding |
| `reflection.uniform_buffer` | a `Binding` with `BindingKind::UniformBuffer { size, members }`. Its name is `$Globals` for the uniforms outside of a `cbuffer` |
| `reflection.textures` | two bindings with the same `name`: a `BindingKind::Texture` and a `BindingKind::Sampler` |
| `texture.texture_binding`, `texture.sampler_binding` | `binding.binding` |
| `texture.dim`, a `SamplerDim` | `dimension`, a `reflection::TextureDimension` |
| `register: Option<String>` | `register: Option<Register>`. `register.to_string()` gives `s1` as before, and `register.index` the number |
| `UniformMember` | `Member` |
| `member.size` | `member.layout.size` |
| `member.wgsl_type`, `member.stride`, `member.members` | `member.layout.ty`, a `LayoutType` |

All types are in `wgslift::reflection`.

### Create a bind group layout

0.2:

<!-- unchecked: it needs wgslift 0.2.0 -->
```rust
fn entries(reflection: &wgslift::Reflection) -> Vec<String> {
    let mut entries = Vec::new();
    if let Some(buffer) = &reflection.uniform_buffer {
        entries.push(format!("{}: uniform buffer, {} bytes", buffer.binding, buffer.size));
    }
    for texture in &reflection.textures {
        entries.push(format!("{}: texture {:?}", texture.texture_binding, texture.dim));
        entries.push(format!("{}: sampler", texture.sampler_binding));
    }
    entries
}
```

Now:

<!-- from: crates/wgslift/tests/guides.rs -->
```rust
use wgslift::reflection::BindingKind;

pub fn entries(reflection: &wgslift::Reflection) -> Vec<String> {
    let mut entries = Vec::new();
    for binding in &reflection.bindings {
        let kind = match &binding.kind {
            BindingKind::UniformBuffer { size, .. } => {
                format!("uniform buffer, {size} bytes")
            }
            BindingKind::Texture { dimension, .. } => format!("texture {dimension:?}"),
            BindingKind::Sampler { .. } => "sampler".to_string(),
            other => panic!("the host does not support {other:?}"),
        };
        entries.push(format!("{}: {kind}", binding.binding));
    }
    entries
}
```

A shader of the Direct3D 9 dialect gives only these three kinds. The other kinds belong to
the resources of Direct3D 10 and later. The numbers of the bindings are the same as in 0.2:
the uniform buffer is 0, and each texture and its sampler take the next two.

### Find the texture and the sampler of an HLSL sampler

0.2:

<!-- unchecked: it needs wgslift 0.2.0 -->
```rust
fn slots(reflection: &wgslift::Reflection, name: &str) -> Option<(u32, u32)> {
    let texture = reflection.textures.iter().find(|t| t.name == name)?;
    Some((texture.texture_binding, texture.sampler_binding))
}
```

Now:

<!-- from: crates/wgslift/tests/guides.rs -->
```rust
use wgslift::reflection::{Binding, BindingKind};

pub fn slots(reflection: &wgslift::Reflection, name: &str) -> Option<(u32, u32)> {
    let find = |kind: fn(&BindingKind) -> bool| {
        let mut bindings = reflection.bindings.iter();
        bindings.find(|b: &&Binding| b.name == name && kind(&b.kind))
    };
    let texture = find(|k| matches!(k, BindingKind::Texture { .. }))?;
    let sampler = find(|k| matches!(k, BindingKind::Sampler { .. }))?;
    Some((texture.binding, sampler.binding))
}
```

An array of samplers gives a pair for each element, and `Binding::array_index` tells them
apart.

### Write the uniforms

`LayoutType` replaces the WGSL type names, so there is no text to parse.

0.2:

<!-- unchecked: it needs wgslift 0.2.0 -->
```rust
use wgslift::reflection::UniformMember;

fn write(member: &UniformMember, values: &[f32], buffer: &mut [u8]) {
    let count = match member.wgsl_type.as_str() {
        "f32" => 1,
        "vec2<f32>" => 2,
        "vec3<f32>" => 3,
        "vec4<f32>" => 4,
        other => panic!("the host does not support {other}"),
    };
    for (i, value) in values[..count].iter().enumerate() {
        let start = member.offset as usize + i * 4;
        buffer[start..start + 4].copy_from_slice(&value.to_le_bytes());
    }
}
```

Now:

<!-- from: crates/wgslift/tests/guides.rs -->
```rust
use wgslift::reflection::{LayoutType, Member, ScalarType};

pub fn write(member: &Member, values: &[f32], buffer: &mut [u8]) {
    let count = match &member.layout.ty {
        LayoutType::Vector {
            scalar: ScalarType::Float,
            components,
        } => *components as usize,
        other => panic!("the host does not support {other:?}"),
    };
    for (i, value) in values[..count].iter().enumerate() {
        let start = member.offset as usize + i * 4;
        buffer[start..start + 4].copy_from_slice(&value.to_le_bytes());
    }
}
```

`LayoutType::Matrix` has the `stride` from one row or column to the next, and
`column_major` says which of the two it is. `LayoutType::Array` has the `stride` and the
`element`, and `LayoutType::Struct` has `members` with offsets from the start of the
struct. In 0.2 these were `stride` and `members` of the `UniformMember`.

## Options and dialects

`Options` has new fields. A host that ends its `Options` with `..Default::default()` needs
no change for them. `Options::default()` now has the dialect `Dialect::modern()`.

`Dialect::modern()` is now HLSL 2021 as DXC reads it. Four things in it differ from 0.2:

- `&&`, `||` and `?:` skip the operands that they do not need.
- Each `cbuffer` is a uniform buffer of its own, with the offsets of Direct3D 10. In 0.2
  all uniforms shared one buffer.
- A buffer holds a matrix by columns, as FXC and DXC do. In 0.2 it held the rows.
- A global variable with a value, such as `float a = 3;`, is a uniform that the host sets.
  In 0.2 it kept the value. `static const float a = 3;` keeps it in both versions, and
  `Member::default` in the reflection has the value of the source.

In `Dialect::d3d9_legacy()`, a global variable with a value and without `uniform` stays a
constant. This now gives the warning "the host cannot set this value; `uniform` makes it a
parameter".

For shader models 4 and 5 there is `Dialect::d3d11()`. To keep the rules of 0.2, switch
these off:

<!-- from: crates/wgslift/tests/guides.rs -->
```rust
pub fn dialect_of_0_2() -> wgslift::Dialect {
    let mut dialect = wgslift::Dialect::modern();
    dialect.short_circuit = false;
    dialect.constant_buffers = false;
    dialect.column_major = false;
    dialect
}
```

`Dialect::d3d9_legacy()` keeps the one buffer and the rows.

A function that takes `Options` and sets `includes` needs one lifetime for both, because
`Options` holds mutable references in two fields now:

<!-- from: crates/wgslift/tests/guides.rs -->
```rust
use wgslift::syntax::IncludeResolver;
use wgslift::{Failed, Options, Output};

pub fn compile<'a>(
    text: &str,
    includes: &'a mut dyn IncludeResolver,
    options: Options<'a>,
) -> Result<Output, Failed> {
    let includes = Some(includes);
    wgslift::translate(
        "main.hlsl",
        text,
        Options {
            includes,
            ..options
        },
    )
}
```

With `options: Options<'_>` the compiler reports "lifetime may not live long enough".

## Results that differ

Compare images before you update a baseline. Most of these make the result equal to
Direct3D; [semantics.md](semantics.md) has the details.

| What | Dialect | 0.2 | Now |
| --- | --- | --- | --- |
| `round(0.5)` | Direct3D 9 | 0, the even number | 1 |
| `isnan(x)`, `isfinite(x)` | Direct3D 9 | tests of `x` | `false` and `true`, as FXC compiles them |
| `ddx`, `ddy`, `fwidth` | all | `dpdx`, `dpdy`, `fwidth` | the `Coarse` functions |
| A uniform that the shader reads and then writes | Direct3D 9 | starts at 0 | starts with the value of the host, so it is in the uniform buffer |
| A pixel output with fewer than 4 components | all | an output of the same size | 4 components; the missing ones are 0, 0 and 1 |
| `x != y` with a NaN | `modern` | can be false on Vulkan | true |
| `1.0 / 0.0`, `1e40` | `modern` | the largest float | infinity |
| `1 << 31` as a float | `modern` | -2147483648 | 2147483648, because DXC computes plain numbers with 64 bits |
| `pow(x, 5)` and other constant integer exponents, with a negative `x` | all | positive in Direct3D 9, a NaN in `modern` | the sign of the product |
| The exponent of `frexp(1.0, e)` | Direct3D 9 | 1 | 0 |
| The mantissa of `frexp` for a negative number | `modern` | negative | positive |
| `smoothstep(1, 1, x)` | all | `smoothstep`, which divides by 0 | a step at 1 |
| `SV_Position.w` in a pixel shader | all | `1 / w`, as in WebGPU | `w` |
| `a / b`, `a % b` on uints with `b == 0` | `modern` | `a` and 0 | 0xffffffff |
| `x % 0.0` | Direct3D 9 | the WGSL operator, a NaN | 0 |
| A read outside of a texture with `tex.Load` or `[]` | | not supported | 0, see `Options::bounds_checks` |

The `@location` of a vertex output or a pixel input did not change in the `d3d9` dialect:
`TEXCOORDn` has n, `COLORn` has n + 8. In `d3d11` and `modern` they take 0, 1, 2 and so on, in the
order of the source. `Options::locations` can set each one.

## HLSL that is an error now

0.2 translated these. FXC and DXC reject them too, except where the table says so:

| HLSL | Message |
| --- | --- |
| `for (;;) { }` without a way out | this loop never ends |
| `float a = 1; float a = 2;` | `a` is declared twice |
| `const float a = 1; a = 2;` | `a` is `const` |
| `if (v.xy > 0)` | a condition must be a scalar, found bool2 |
| `b += 1` on a `bool` | a bool cannot be the target of this operator |
| `a[2]` on a `float a[2]` | the index 2 is out of bounds for float[2] |
| `float f(float x) { if (x > 0) return 1; }`. FXC accepts it when a constant argument decides the condition | not every path through `f` returns a value |
| a call of a function that comes later in the file | unknown function `f` with 0 arguments, which is declared after this place |
| `Texture2D t : register(u0);` | this needs a register of the type `t` or `s` |
| `c ? s1 : s2` on structs | the two values of `?:` have the types a struct and a struct |
| a vertex shader with `POSITION` and no `SV_Position`, in `modern`. DXC accepts it, for a hull or geometry shader that follows | a vertex shader must write a float4 with the semantic SV_Position |
| `cbuffer C { double a; };` and members with 16 bits, in `modern`. DXC accepts them; 0.2 gave them 32 bits | 16-bit and 64-bit values in buffers are not supported |

In the other direction, code for other stages no longer stops the translation. A file can
hold a geometry shader, and functions that the entry point does not call can use features
without a WGSL form. A type or a function that wgslift does not know is still an error
everywhere.

## The command line

- The default dialect is `modern`. Give `--dialect d3d9` for Direct3D 9 shaders.
- The stage comes from the source, and the entry point is `main` or the only one in the file.
  In 0.2 the stage was `pixel` without `--stage`.
- The exit code 1 now means an error in the shader. A file that cannot be read or written is 3,
  and WGSL that naga rejects is 4.
- `--reflect` writes other JSON, with a `version`. `"dim"` is now
  `"kind": { "type": "texture", "dimension": "2d" }`. [The JSON](reflection.md#the-json) has an
  example.

## The syntax tree

This matters only for a tool that reads `wgslift::syntax::parse(...).unit`. The tree has
new variants for interfaces, templates, `using`, `sizeof`, bit fields and techniques, and
some old ones changed:

- `StructDef::base: Option<TypeRef>` is `bases: Vec<TypeRef>`.
- A cast has the sizes of an array type as its second field.
- More than 16 binary operators in a row are one `Chain`, and a long `else if` list is one
  `IfChain`, so that deep trees do not overflow the stack.
- `Namespace::name` is an `Ident`, and `BufferBlock::nested` holds the declarations inside of a
  buffer.
- `syntax::Options` has the new field `fxc`. Set it to `true` for the preprocessor of FXC.
  `pp::preprocess_files` and `parser::parse_tokens` have a new parameter for it.
- Some structs have new fields, which code that builds them has to set: `template` and
  `specialization` of `Function` and `StructDef`, `Typedef::template`, `Declarator::bits`,
  `Bindings::access`, `StateAssignment::index` and `Token::row_major`.
- `Parsed` is `#[non_exhaustive]`, and the constant `MAX_TREE_DEPTH` is gone.
- `Diagnostic` is `#[non_exhaustive]`. Make one with `Diagnostic::error` or `Diagnostic::warning`.
