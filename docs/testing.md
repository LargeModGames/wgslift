# How it is tested

A translator can print valid WGSL that computes the wrong thing. So there are several tests, and
each one can fail for another reason.

| Test | What it checks | Needs | In CI |
| --- | --- | --- | --- |
| `cargo test --workspace` | messages, the text of the WGSL, the reflection. naga validates the output | nothing | yes |
| [The feature list](features.md) | a minimal shader for each row, against its state | nothing | yes |
| [The guides](#how-the-guides-are-checked) | the code blocks | nothing | yes |
| [Conformance](../conformance/README.md) | the values that a shader computes, against Direct3D | Windows, a GPU | no |
| [Corpus](../corpus/README.md) | how many shaders of open-source projects translate | a download | no |
| [Demos](../demos/README.md) | a renderer, against the same formulas on the CPU | a GPU | it builds |
| [Fuzzing](../fuzz) | changed copies of the conformance shaders, for five minutes: no panic, and each translation is valid WGSL | nightly Rust | each week |

## Compared with Direct3D

The conformance tool takes one HLSL file and runs it two times with the same inputs: compiled
with FXC or DXC on Direct3D, and translated by wgslift on wgpu. It compares every value of the
outputs: render targets, buffers, and textures that a compute shader writes. A case that is not
exact names its tolerance.

The tool also makes [random programs](../conformance/README.md#find-new-differences) and compares
them in the same way.

175 cases run wgslift. In December 2026, with wgpu 30, this many gave the values of Direct3D, or
stayed inside of their tolerance:

| Direct3D | wgslift, wgpu on Vulkan | wgslift, wgpu on Direct3D 12 |
| --- | --- | --- |
| Direct3D 9, FXC | 37 of 37 | 37 of 37 |
| Direct3D 11, FXC | 113 of 115 | 109 of 115 |
| Direct3D 12, DXC | 120 of 123 | 116 of 123 |

FXC and DXC agree with each other in 99 of the 100 cases that both compile. Together, 7 cases
differ or fail somewhere. They show a defect of naga, wgpu, DXC or a driver, or a result that HLSL
leaves open. [`cases.rs`](../conformance/tests/cases.rs) lists them, and a test fails when another
case differs. Five more cases test the tool itself, with WGSL that is written by hand.

In about one of 2,000 random programs, one GPU driver gives another value. Examples are the seeds
20102 and 72189 of `d3d9`, 32067 and 100745 of `modern` and 767 of `compute`. They differ on Vulkan
with an NVIDIA GPU only. The same WGSL gives the right values on Direct3D 12 and on an AMD GPU. This
runs the first one, until a change of the generator gives the seed another program:

<!-- unchecked: needs a GPU -->
```sh
cd conformance
cargo run -- fuzz --dialect d3d9 --seed 20102 --count 1
```

What this does not show:

- The cases are small, and somebody chose them. The random programs use only a part of HLSL.
- So far they ran on one computer with Windows and an NVIDIA GPU.
- They run in wgpu, not in a browser. The playground was tried in Chrome 159 on that computer.
  Firefox and Safari were not tried.
- Most cases use the dialects `d3d9` and `modern`. Few use `d3d11`.

## Shaders of other projects

The corpus tool downloads shaders of open-source projects at fixed commits and translates each
entry point. Shaders that FXC and DXC also reject do not count. About a quarter of the shaders
are held out: nobody looks at their errors, so they show what happens with a shader that wgslift
has not seen.

| Part | Shaders that FXC or DXC accepts | Translated, and naga accepts the WGSL |
| --- | --- | --- |
| Used for the development | 3,335 | 3,025 (90.7 %) |
| Held out | 1,123 | 773 (68.8 %) |

wgslift was improved with the shaders of the first row, so that rate is a training score. The second
one says more about a new project. Both rows also count shaders for Direct3D 9 and for shader models 4
and 5, which translate more often. The [benchmark page](benchmarks.md#held-out-part) has the lower
rate for the shaders that DXC accepts. Both runs were on 23 December 2026. The rest of the first row
needs a feature that WebGPU does not have, or one that [features](features.md) lists as not
supported. Nobody looked at the shaders of the second row that fail. A shader that translates here
is valid WGSL. Nobody compared its picture.

MilkDrop presets hold shaders for Direct3D 9. The collection
[Cream of the Crop](https://github.com/projectM-visualizer/presets-cream-of-the-crop) has 9,795
presets with 15,895 shaders. 15,892 translate and naga accepts the WGSL. In the other three wgslift
finds a syntax error. To repeat it, download the collection and run:

<!-- unchecked: needs a download -->
```sh
cargo run --release -p wgslift --example milkdrop_translate -- <preset folder>
```

## Run it yourself

```sh
cargo test --workspace
cd conformance
cargo run -- run cases
```

To check a shader of your own, add the inputs as comments. This case is
[`round_half.hlsl`](../conformance/cases/d3d9/round_half.hlsl):

<!-- from: conformance/cases/d3d9/round_half.hlsl -->
```hlsl
//! dialect d3d9
//! # FXC compiles round for shader model 3 to floor(x + 0.5), not to the even
//! # number: 0.5 gives 1 and 2.5 gives 3.
//! pixel 32x1
//! input TEXCOORD0: u(-7.75,8.25)
//! tolerance ulp=0
float4 main(float p : TEXCOORD0) : COLOR0 {
    return round(p);
}
```

`cargo run -- show cases/d3d9/round_half.hlsl` prints the WGSL and both results.

## How the guides are checked

`crates/wgslift-cli/tests/docs.rs` reads the README files and every page in `docs/`. It writes the
shaders on a page into a folder, runs the commands that start with `wgslift`, and compares what
they print with the page. Code in Rust, CMake, C++, C# and JavaScript is compared with a file in
the repository that CI builds or runs. A comment in the Markdown says where a block comes from,
and a block without one fails the test. The test also follows the links between the pages.

A few blocks cannot be checked, such as code for an older version. Their comment says
`unchecked`, with the reason.
