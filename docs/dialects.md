# Dialects

HLSL changed its rules twice, and the source does not say which ones it needs. Take the
dialect of the compiler that the shader was written for.

| Dialect | Library | The shader was compiled with |
| --- | --- | --- |
| `modern` | `Dialect::modern()`, the default | DXC, for shader model 6 |
| `d3d11` | `Dialect::d3d11()` | FXC (`fxc.exe` or `D3DCompile`), for shader models 4 and 5 |
| `d3d9` | `Dialect::d3d9_legacy()` | FXC or older, for shader models 2 and 3 |

Signs in the source:

- `sampler2D`, `tex2D`, `COLOR0` as an output, or `technique` with `ps_2_0`: `d3d9`.
- `tex2D` together with `SV_Target` or `SV_Position`, as in Unity shaders: `d3d11`.
- `cbuffer`, `Texture2D.Sample`, `SV_Target`: `d3d11` or `modern`.
- `template`, `namespace` with methods, wave functions, `[shader("...")]`, `float16_t`: `modern`.

## `d3d11` or `modern`

Most shaders give the same result in both. These are the main differences that can change one:

| | `d3d11` | `modern` |
| --- | --- | --- |
| `a && f()`, `c ? f() : g()` | every operand runs | only the operands that are needed, as in HLSL 2021 |
| Plain numbers such as `1 << 31` | 32 bits | 64 bits |
| `a[i++] = i` | the index runs first | the value runs first |
| The variable of a `for` | visible after the loop | not visible after the loop |
| The preprocessor | as in FXC | as in C |
| [A few matrices and minimum types](layouts.md#where-fxc-and-dxc-differ) in a `cbuffer` | the offsets of FXC | the offsets of DXC |

<!-- file: effects.hlsl -->
```hlsl
static int calls = 0;

bool count() {
    calls++;
    return true;
}

float4 main(float2 uv : TEXCOORD0) : SV_Target {
    bool both = uv.x > 0.5 && count();
    return float4(calls, both, 0, 1);
}
```

<!-- run: wgslift effects.hlsl --dialect d3d11 --validate -->
<!-- run: wgslift effects.hlsl --dialect modern --validate -->

In `d3d11`, `count` runs for every pixel. In `modern`, it runs only where `uv.x > 0.5`.

DXC with `-HV 2018` or lower runs every operand, too. For such a shader, change one field in
Rust:

<!-- from: crates/wgslift/tests/guides.rs -->
```rust
let mut dialect = wgslift::Dialect::modern();
dialect.short_circuit = false;
```

## `d3d9`

This dialect follows Direct3D 9 where it differs from later versions:

- 0 times infinity or NaN is 0.
- `pow`, `sqrt` and the logarithms use the absolute value of their input.
- A shader may assign to a uniform.
- All uniforms are in one buffer. A matrix lies there by rows. See
  [Direct3D 9 effects](direct3d9.md#uniforms).

Do not use it for newer shaders. `sqrt(-1)` is NaN in Direct3D 11 and 1 in this dialect.

## All fields

[Semantics](semantics.md#options-that-change-results) lists each field of `Dialect` with its
value in the three dialects.
