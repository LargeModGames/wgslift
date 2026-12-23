# Benchmarks

This page compares wgslift with other ways to turn HLSL into WGSL: which shaders each one
translates, how long it takes, and whether the result computes the same values. The program that
measures is [`bench/`](../bench/README.md). It writes the tables and the charts of this page from
its result files.

Read this first:

- wgslift is written for this one task. Slang is a language of its own that accepts most HLSL.
  DXC and glslang make SPIR-V for Vulkan, and Tint or naga then turns that into WGSL.
- The HLSL front end of glslang is
  [deprecated since April 2026](https://github.com/KhronosGroup/glslang/issues/4210). It still got
  bug fixes in 16.7.0, the version here.
- CrossTL and OneShader translate between many shader languages. Both write WGSL without SPIR-V in
  between. CrossTL is a Python package and OneShader is a .NET tool, so a part of their time is the
  start of Python or .NET.
- wgslift was improved with the development part of the corpus. Its rate there is a training
  score. The held-out part is the fair number for coverage.
- No single number says how much faster one program is. It depends on the size of the shader and on
  the work that a program does. See [speed](#speed).
- A shader counts when naga and Tint accept the WGSL. That does not prove that the WGSL is right.
  See [execution](#execution).

## Programs and machine

<!-- bench:run -->
Date 2026-12-23, commit `ac26cd1aa8c3a7beadaf29511609c0a255b2c969`. AMD Ryzen 7 7800X3D 8-Core Processor, 16 threads, 64 GiB of memory, Microsoft Windows [Version 10.0.26300.10253]. Power plan High performance, graphics card NVIDIA GeForce RTX 4070 Ti SUPER 32.0.16.1088, AMD Radeon(TM) Graphics 32.0.13018.6.

| program | version | licence | SHA-256 of the archive |
| --- | --- | --- | --- |
| [wgslift](https://github.com/LargeModGames/wgslift) | this repository | MIT OR Apache-2.0 | `0b6a5c90fca75d048acf31be3292869cb38a52c3048a93afbc5d114cf3f8a907` (program, built here) |
| [slangc](https://github.com/shader-slang/slang/releases/download/v2026.24.2/slang-2026.24.2-windows-x86_64.zip) | 2026.24.2 (2026-12-18) | Apache-2.0 WITH LLVM-exception | `fb138ece3d9d67ecd34006a19cd08e60e089e3bbe2fab6949f6ae7f09bada757` |
| [dxc](https://github.com/microsoft/DirectXShaderCompiler/releases/download/v1.10.2611/dxc_2026_11_26.zip) | 1.10.2611 (2026-12-02) | MIT, LLVM and Microsoft terms | `c3a3a2ae487b80907671eb2b141749a875fe316f50de228d1bf20eb96374f113` |
| [glslang](https://github.com/KhronosGroup/glslang/releases/download/16.7.0/glslang-16.7.0-windows-x86_64-release.zip) | 16.7.0 (2026-12-01) | BSD-3-Clause and others | `33ac52645145fe2f31f4d7bd451d9b5b8843a38d43efb8945aab49cc9fe28ae1` |
| [tint](https://github.com/google/dawn/releases/download/v20261221.172529/Dawn-3cc310ee3f687b57d306d3d855551654abbf1a77-windows-latest-Release.tar.gz) | Dawn v20261221.172529, revision 3cc310ee3f68 | BSD-3-Clause | `cb07459011721180887166f912a82487d837a59b9e52838f5f1c2377cad2b310` |
| [naga](https://crates.io/crates/naga-cli/31.0.1) | naga-cli 31.0.1 (2026-12-05) | MIT OR Apache-2.0 | `9aa3e3c4eced0f7d1490f7cb690dddf7d82d9cf6af08d33185b26b705943d1f1` (program, built here) |
| [crosstl](https://files.pythonhosted.org/packages/f9/5c/f75669ac3a3be8bb2c2a18c07bb64e12fdfee35fe209dcb774a4bd18c698/crosstl-3.9.1-py3-none-any.whl) | 3.9.1 (2026-12-22) | Apache-2.0 | `831100019f31346e108bd3ee01cbc58e82dcd1ddc54614075da70257d34f070e` |
| [oneshader](https://www.nuget.org/packages/RecursiveAI.OneShader.Tool/1.7.3) | 1.7.3 (2026-12-04) | MIT OR Apache-2.0 | `ec3f89fc7f704c44f57270ccacfddeed06c2d0b0966d3dd21089c4e865dce647` |
<!-- /bench:run -->

wgslift 0.3.0 is a later commit than the one above. It gives the same WGSL for all 3,333 shaders of
the development part.

## Coverage

### Held-out part

These projects were not used to improve wgslift or to choose the flags of any program. The run
prints totals only, so that it stays usable.

A held-out shader with the same tokens as one of the development part is not in this part at all.
But projects also change the files that they copy. So there are two results: one for every held-out
shader, and one without the shaders that have the same file name, entry point and stage as a shader
of the development part. Upper and lower case make no difference in the file name. Entry points with
the name `main` are no exception here, so this rule leaves out too many shaders rather than too few.
We wrote the rule before the run.

<!-- bench:holdout -->
- wgslift, Slang, Slang (SPIR-V) + Tint, DXC + Tint, DXC + naga, glslang + Tint, glslang + naga: commit `978f8935c208e0c7525832eb68b56ada38729b63`, 2026-12-23.
- CrossTL, OneShader: commit `ac26cd1aa8c3a7beadaf29511609c0a255b2c969`, 2026-12-23.

#### Every held-out shader

**HLSL that DXC accepts**, 846 shaders

| pipeline | strict, % | naga alone | Tint alone | adapted, % | naga alone | Tint alone | adapted and edited | mean of the projects |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| wgslift | 58.5 (38 to 84) | 58.7 | 59.5 | 58.5 (38 to 84) | 58.7 | 59.5 | 59.1 | 78.9 |
| Slang | 25.7 (15 to 41) | 25.7 | 25.9 | 25.8 (15 to 41) | 25.8 | 26.0 | 25.9 | 32.6 |
| Slang (SPIR-V) + Tint | 23.0 (13 to 37) | 23.0 | 23.3 | 32.3 (20 to 51) | 32.3 | 32.6 | 32.4 | 43.8 |
| DXC + Tint | 40.0 (26 to 58) | 40.0 | 40.4 | 41.4 (27 to 61) | 41.4 | 41.8 | 41.5 | 59.1 |
| DXC + naga | 47.6 (32 to 65) | 50.7 | 48.6 | 52.5 (35 to 70) | 56.1 | 53.7 | 52.8 | 65.1 |
| glslang + Tint | 22.9 (13 to 37) | 22.9 | 23.0 | 24.1 (14 to 39) | 24.1 | 24.3 | 24.2 | 36.6 |
| glslang + naga | 22.7 (13 to 38) | 23.6 | 23.3 | 25.1 (14 to 41) | 26.1 | 25.1 | 25.2 | 38.9 |
| CrossTL | 6.0 (2 to 13) | 6.0 | 6.0 | 6.0 (2 to 13) | 6.0 | 6.0 | 6.0 | 11.9 |
| OneShader | 20.0 (12 to 33) | 20.1 | 20.0 | 22.1 (13 to 36) | 22.2 | 22.1 | 22.1 | 36.8 |

**The part of it that is also valid as HLSL 2018**, 685 shaders

| pipeline | strict, % | naga alone | Tint alone | adapted, % | naga alone | Tint alone | adapted and edited | mean of the projects |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| wgslift | 68.9 (48 to 93) | 69.2 | 69.9 | 68.9 (48 to 93) | 69.2 | 69.9 | 69.6 | 83.9 |
| Slang | 31.7 (19 to 49) | 31.7 | 32.0 | 31.8 (20 to 49) | 31.8 | 32.1 | 32.0 | 35.9 |
| Slang (SPIR-V) + Tint | 28.5 (18 to 44) | 28.5 | 28.8 | 39.9 (25 to 61) | 39.9 | 40.3 | 40.0 | 47.7 |
| DXC + Tint | 48.2 (33 to 66) | 48.2 | 48.6 | 49.5 (34 to 68) | 49.5 | 49.9 | 49.6 | 63.4 |
| DXC + naga | 55.3 (40 to 71) | 58.7 | 56.5 | 60.7 (44 to 76) | 64.4 | 62.2 | 61.2 | 69.0 |
| glslang + Tint | 28.3 (17 to 45) | 28.3 | 28.5 | 29.8 (18 to 47) | 29.8 | 30.1 | 29.9 | 39.8 |
| glslang + naga | 28.0 (16 to 45) | 29.2 | 28.8 | 30.9 (18 to 49) | 32.3 | 30.9 | 31.1 | 42.2 |
| CrossTL | 7.4 (3 to 16) | 7.4 | 7.4 | 7.4 (3 to 16) | 7.4 | 7.4 | 7.4 | 12.6 |
| OneShader (out of its scope) | 24.7 (15 to 39) | 24.8 | 24.7 | 27.3 (17 to 43) | 27.4 | 27.3 | 27.3 | 39.3 |

**Shader models 4 and 5 that only FXC accepts**, 116 shaders

| pipeline | strict, % | naga alone | Tint alone | adapted, % | naga alone | Tint alone | adapted and edited | mean of the projects |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| wgslift | 93.1 (76 to 100) | 93.1 | 93.1 | 93.1 (76 to 100) | 93.1 | 93.1 | 93.1 | 94.7 |
| Slang (out of its scope) | 0.9 (0 to 4) | 0.9 | 0.9 | 0.9 (0 to 4) | 0.9 | 0.9 | 0.9 | 0.8 |
| Slang (SPIR-V) + Tint (out of its scope) | 2.6 (0 to 12) | 2.6 | 2.6 | 2.6 (0 to 12) | 2.6 | 2.6 | 2.6 | 2.3 |
| DXC + Tint (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |
| DXC + naga (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |
| glslang + Tint (out of its scope) | 37.1 (15 to 59) | 37.1 | 37.1 | 37.1 (15 to 59) | 37.1 | 37.1 | 37.1 | 19.4 |
| glslang + naga (out of its scope) | 33.6 (14 to 59) | 33.6 | 33.6 | 33.6 (14 to 59) | 33.6 | 33.6 | 33.6 | 16.3 |
| CrossTL (out of its scope) | 2.6 (0 to 14) | 2.6 | 2.6 | 2.6 (0 to 14) | 2.6 | 2.6 | 2.6 | 9.8 |
| OneShader (out of its scope) | 0.0 | 0.0 | 0.0 | 31.0 (0 to 53) | 31.0 | 31.0 | 31.0 | 13.6 |

**Direct3D 9**, 103 shaders

| pipeline | strict, % | naga alone | Tint alone | adapted, % | naga alone | Tint alone | adapted and edited | mean of the projects |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| wgslift | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 |  |
| Slang (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |  |
| Slang (SPIR-V) + Tint (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |  |
| DXC + Tint (out of its scope) | 2.9 | 2.9 | 2.9 | 2.9 | 2.9 | 2.9 | 2.9 |  |
| DXC + naga (out of its scope) | 1.9 | 1.9 | 1.9 | 1.9 | 1.9 | 1.9 | 1.9 |  |
| glslang + Tint (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |  |
| glslang + naga (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |  |
| CrossTL (out of its scope) | 94.2 | 94.2 | 94.2 | 94.2 | 94.2 | 94.2 | 94.2 |  |
| OneShader (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |  |

#### Without names of the development part

![Share of the held-out shaders that naga and Tint accept, for each pipeline](../bench/charts/held-out.svg)

**HLSL that DXC accepts**, 834 shaders

| pipeline | strict, % | naga alone | Tint alone | adapted, % | naga alone | Tint alone | adapted and edited | mean of the projects |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| wgslift | 58.0 (38 to 84) | 58.3 | 59.0 | 58.0 (38 to 84) | 58.3 | 59.0 | 58.6 | 78.8 |
| Slang | 25.4 (15 to 41) | 25.4 | 25.7 | 25.4 (15 to 41) | 25.4 | 25.7 | 25.5 | 32.4 |
| Slang (SPIR-V) + Tint | 22.7 (13 to 37) | 22.7 | 22.9 | 31.9 (19 to 51) | 31.9 | 32.3 | 32.0 | 43.9 |
| DXC + Tint | 39.4 (25 to 58) | 39.4 | 39.9 | 40.9 (27 to 60) | 40.9 | 41.4 | 41.0 | 59.2 |
| DXC + naga | 47.6 (31 to 65) | 50.6 | 48.4 | 52.4 (35 to 70) | 56.0 | 53.2 | 52.8 | 65.4 |
| glslang + Tint | 22.3 (13 to 37) | 22.3 | 22.4 | 23.4 (13 to 38) | 23.4 | 23.6 | 23.5 | 36.2 |
| glslang + naga | 22.3 (12 to 37) | 23.3 | 22.8 | 24.2 (14 to 40) | 25.3 | 24.2 | 24.3 | 38.4 |
| CrossTL | 6.0 (2 to 13) | 6.0 | 6.0 | 6.0 (2 to 13) | 6.0 | 6.0 | 6.0 | 11.9 |
| OneShader | 19.8 (12 to 33) | 19.9 | 19.8 | 21.7 (13 to 36) | 21.8 | 21.7 | 21.7 | 36.6 |

**The part of it that is also valid as HLSL 2018**, 673 shaders

| pipeline | strict, % | naga alone | Tint alone | adapted, % | naga alone | Tint alone | adapted and edited | mean of the projects |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| wgslift | 68.5 (47 to 93) | 68.8 | 69.5 | 68.5 (47 to 93) | 68.8 | 69.5 | 69.2 | 83.8 |
| Slang | 31.5 (19 to 48) | 31.5 | 31.8 | 31.5 (19 to 48) | 31.5 | 31.8 | 31.6 | 35.7 |
| Slang (SPIR-V) + Tint | 28.1 (18 to 44) | 28.1 | 28.4 | 39.5 (25 to 61) | 39.5 | 40.0 | 39.7 | 47.8 |
| DXC + Tint | 47.7 (32 to 65) | 47.7 | 48.1 | 49.0 (34 to 67) | 49.0 | 49.5 | 49.2 | 63.4 |
| DXC + naga | 55.4 (40 to 71) | 58.7 | 56.5 | 60.8 (43 to 76) | 64.3 | 61.8 | 61.2 | 69.2 |
| glslang + Tint | 27.6 (16 to 44) | 27.6 | 27.8 | 29.0 (17 to 46) | 29.0 | 29.3 | 29.1 | 39.4 |
| glslang + naga | 27.6 (16 to 45) | 28.8 | 28.2 | 30.0 (18 to 48) | 31.4 | 30.0 | 30.2 | 41.6 |
| CrossTL | 7.4 (3 to 16) | 7.4 | 7.4 | 7.4 (3 to 16) | 7.4 | 7.4 | 7.4 | 12.7 |
| OneShader (out of its scope) | 24.5 (15 to 39) | 24.7 | 24.5 | 26.9 (17 to 42) | 27.0 | 26.9 | 26.9 | 39.2 |

**Shader models 4 and 5 that only FXC accepts**, 116 shaders

| pipeline | strict, % | naga alone | Tint alone | adapted, % | naga alone | Tint alone | adapted and edited | mean of the projects |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| wgslift | 93.1 (76 to 100) | 93.1 | 93.1 | 93.1 (76 to 100) | 93.1 | 93.1 | 93.1 | 94.7 |
| Slang (out of its scope) | 0.9 (0 to 4) | 0.9 | 0.9 | 0.9 (0 to 4) | 0.9 | 0.9 | 0.9 | 0.8 |
| Slang (SPIR-V) + Tint (out of its scope) | 2.6 (0 to 12) | 2.6 | 2.6 | 2.6 (0 to 12) | 2.6 | 2.6 | 2.6 | 2.3 |
| DXC + Tint (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |
| DXC + naga (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |
| glslang + Tint (out of its scope) | 37.1 (15 to 59) | 37.1 | 37.1 | 37.1 (15 to 59) | 37.1 | 37.1 | 37.1 | 19.4 |
| glslang + naga (out of its scope) | 33.6 (14 to 59) | 33.6 | 33.6 | 33.6 (14 to 59) | 33.6 | 33.6 | 33.6 | 16.3 |
| CrossTL (out of its scope) | 2.6 (0 to 14) | 2.6 | 2.6 | 2.6 (0 to 14) | 2.6 | 2.6 | 2.6 | 9.8 |
| OneShader (out of its scope) | 0.0 | 0.0 | 0.0 | 31.0 (0 to 53) | 31.0 | 31.0 | 31.0 | 13.6 |

**Direct3D 9**, 36 shaders

| pipeline | strict, % | naga alone | Tint alone | adapted, % | naga alone | Tint alone | adapted and edited | mean of the projects |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| wgslift | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 |  |
| Slang (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |  |
| Slang (SPIR-V) + Tint (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |  |
| DXC + Tint (out of its scope) | 8.3 | 8.3 | 8.3 | 8.3 | 8.3 | 8.3 | 8.3 |  |
| DXC + naga (out of its scope) | 5.6 | 5.6 | 5.6 | 5.6 | 5.6 | 5.6 | 5.6 |  |
| glslang + Tint (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |  |
| glslang + naga (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |  |
| CrossTL (out of its scope) | 86.1 | 86.1 | 86.1 | 86.1 | 86.1 | 86.1 | 86.1 |  |
| OneShader (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |  |
<!-- /bench:holdout -->

The rows of these shaders were not kept, so nobody can say how certain the lead of wgslift over DXC
+ naga is here. With naga alone the two are close. In the development part, where wgslift had its
training, the 95 % interval of the lead is 8 to 22 points with both validators. With naga alone it
goes from just below 0 to 18 points.

wgslift 0.3.0 is newer than this run. Since then wgslift refuses a shift of a 64-bit integer by a
constant of 32 or more, where its WGSL was wrong before. No shader of the development part changed,
but the held-out rate of 0.3.0 can be a little lower.

### Development part

<!-- bench:coverage -->
![Share of the shaders that naga and Tint accept, for each pipeline](../bench/charts/coverage.svg)

**HLSL that DXC accepts**, 2318 shaders

| pipeline | strict, % | naga alone | Tint alone | adapted, % | naga alone | Tint alone | adapted and edited | mean of the projects |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| wgslift | 84.4 (69 to 95) | 84.9 | 87.2 | 84.4 (69 to 95) | 84.9 | 87.2 | 87.1 | 87.8 |
| Slang | 36.7 (20 to 56) | 37.7 | 37.0 | 40.8 (25 to 60) | 41.9 | 41.2 | 42.3 | 41.2 |
| Slang (SPIR-V) + Tint | 34.4 (20 to 52) | 34.4 | 35.7 | 53.3 (35 to 75) | 53.3 | 55.1 | 54.7 | 57.1 |
| DXC + Tint | 71.7 (50 to 89) | 71.7 | 73.3 | 73.5 (51 to 91) | 73.6 | 75.2 | 74.9 | 79.2 |
| DXC + naga | 67.9 (56 to 78) | 74.5 | 68.3 | 69.8 (58 to 80) | 76.5 | 70.7 | 72.0 | 71.0 |
| glslang + Tint | 55.3 (35 to 78) | 55.4 | 55.6 | 60.3 (39 to 83) | 60.4 | 60.8 | 60.6 | 61.2 |
| glslang + naga | 47.9 (31 to 67) | 50.2 | 48.0 | 52.6 (34 to 72) | 55.3 | 52.8 | 53.6 | 54.6 |
| CrossTL | 17.3 (8 to 30) | 17.6 | 17.4 | 17.3 (8 to 30) | 17.6 | 17.4 | 17.7 | 17.2 |
| OneShader | 35.4 (20 to 56) | 35.5 | 36.3 | 43.2 (28 to 62) | 43.3 | 44.1 | 43.9 | 46.0 |

**The part of it that is also valid as HLSL 2018**, 2005 shaders

| pipeline | strict, % | naga alone | Tint alone | adapted, % | naga alone | Tint alone | adapted and edited | mean of the projects |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| wgslift | 91.8 (86 to 96) | 92.3 | 94.7 | 91.8 (86 to 96) | 92.3 | 94.7 | 94.5 | 90.0 |
| Slang | 42.4 (26 to 61) | 43.6 | 42.7 | 47.1 (32 to 64) | 48.4 | 47.6 | 48.9 | 43.2 |
| Slang (SPIR-V) + Tint | 39.8 (24 to 58) | 39.8 | 41.2 | 61.6 (45 to 80) | 61.6 | 63.7 | 63.3 | 59.9 |
| DXC + Tint | 82.6 (73 to 90) | 82.7 | 84.5 | 84.7 (75 to 92) | 84.8 | 86.7 | 86.3 | 82.5 |
| DXC + naga | 73.1 (65 to 80) | 79.6 | 73.5 | 75.4 (67 to 82) | 81.9 | 76.3 | 77.8 | 72.6 |
| glslang + Tint | 64.0 (46 to 82) | 64.1 | 64.3 | 69.7 (52 to 87) | 69.8 | 70.3 | 70.1 | 64.2 |
| glslang + naga | 55.4 (41 to 71) | 58.0 | 55.5 | 60.8 (46 to 75) | 63.9 | 61.0 | 62.0 | 57.3 |
| CrossTL | 20.0 (10 to 32) | 20.4 | 20.1 | 20.0 (10 to 32) | 20.4 | 20.1 | 20.4 | 18.1 |
| OneShader (out of its scope) | 40.7 (25 to 61) | 40.8 | 41.7 | 49.7 (35 to 68) | 49.8 | 50.7 | 50.5 | 47.6 |

**Shader models 4 and 5 that only FXC accepts**, 98 shaders

| pipeline | strict, % | naga alone | Tint alone | adapted, % | naga alone | Tint alone | adapted and edited | mean of the projects |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| wgslift | 77.6 | 77.6 | 77.6 | 77.6 | 77.6 | 77.6 | 77.6 |  |
| Slang (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |  |
| Slang (SPIR-V) + Tint (out of its scope) | 1.0 | 1.0 | 1.0 | 1.0 | 1.0 | 1.0 | 1.0 |  |
| DXC + Tint (out of its scope) | 1.0 | 1.0 | 1.0 | 1.0 | 1.0 | 1.0 | 1.0 |  |
| DXC + naga (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |  |
| glslang + Tint (out of its scope) | 1.0 | 1.0 | 1.0 | 1.0 | 1.0 | 1.0 | 1.0 |  |
| glslang + naga (out of its scope) | 1.0 | 1.0 | 1.0 | 1.0 | 1.0 | 1.0 | 1.0 |  |
| CrossTL (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |  |
| OneShader (out of its scope) | 1.0 | 1.0 | 1.0 | 1.0 | 1.0 | 1.0 | 1.0 |  |

**Direct3D 9**, 296 shaders

| pipeline | strict, % | naga alone | Tint alone | adapted, % | naga alone | Tint alone | adapted and edited | mean of the projects |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| wgslift | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 |
| Slang (out of its scope) | 0.3 (0.0 to 0.5) | 0.3 | 0.3 | 0.3 (0.0 to 0.5) | 0.3 | 0.3 | 0.3 | 0.1 |
| Slang (SPIR-V) + Tint (out of its scope) | 10.1 (0 to 43) | 10.1 | 10.1 | 10.1 (0 to 43) | 10.1 | 10.1 | 10.1 | 9.8 |
| DXC + Tint (out of its scope) | 19.6 (2 to 41) | 19.6 | 20.3 | 20.6 (2 to 41) | 20.6 | 21.3 | 20.6 | 13.3 |
| DXC + naga (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |
| glslang + Tint (out of its scope) | 23.6 (4 to 90) | 23.6 | 23.6 | 23.6 (4 to 90) | 23.6 | 23.6 | 23.6 | 40.8 |
| glslang + naga (out of its scope) | 2.4 (0 to 10) | 2.4 | 2.4 | 2.4 (0 to 10) | 2.4 | 2.4 | 2.4 | 2.2 |
| CrossTL (out of its scope) | 0.3 (0 to 2) | 0.3 | 0.3 | 0.3 (0 to 2) | 0.3 | 0.3 | 0.3 | 0.4 |
| OneShader (out of its scope) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |
<!-- /bench:coverage -->

- **Strict** is one fixed set of flags for each pipeline. Where the program can do it, buffers keep
  the layout of Direct3D, so the host sends the same bytes.
- **Adapted** adds a fixed list of other flags. The first set whose output both validators accept
  counts. wgslift has only its strict step.
- **Edited** may also change directives at the top of the WGSL, the same way for every pipeline:
  it turns off the uniformity checks for derivatives and subgroups, and it adds
  `enable subgroups;` for Tint and removes it for naga. naga 31.0.1 rejects that line, and Tint
  needs it. This is the fairest column, because only some pipelines write such directives
  themselves (see [checks that are off](#checks-that-are-off)).
- **naga alone** and **Tint alone** need only one validator. An application with wgpu needs naga,
  and a page in Chrome needs Tint. DXC + naga loses the most when both have to accept.
- The numbers in brackets are a 95 % interval. It comes from drawing whole projects again, because
  the shaders of one project are alike. It is missing when all projects have the same rate, and for
  fewer than 5 projects.
- The last column is for the adapted flags. In the mean of the projects each project counts the
  same. It is left out for fewer than 5 projects.
- "Out of its scope" means that the documentation of the program does not claim such shaders. Slang
  has generics in place of the templates of HLSL 2021. glslang lists the textures of Direct3D 9 and
  most of shader model 6 as not implemented. OneShader reads HLSL 2021 only. CrossTL compares its
  HLSL with DXC and names no version, so we take HLSL 2021 and 2018 as its scope.

CrossTL translates every entry point of a file. For 16 shaders the asked one is only a plain
function in the WGSL, so they do not count, although the WGSL is valid.

### What happens to the shaders

This table and the next ones are for the shaders that DXC accepts.

<!-- bench:outcomes -->
![Outcomes for each pipeline](../bench/charts/outcomes.svg)

| pipeline | valid | one validator | invalid | refused | refused by the reader | crash | timeout |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| wgslift | 1957 | 74 | 15 | 272 | 0 | 0 | 0 |
| Slang | 945 | 36 | 440 | 897 | 0 | 0 | 0 |
| Slang (SPIR-V) + Tint | 1236 | 41 | 0 | 933 | 108 | 0 | 0 |
| DXC + Tint | 1704 | 41 | 0 | 15 | 553 | 5 | 0 |
| DXC + naga | 1619 | 174 | 1 | 15 | 496 | 13 | 0 |
| glslang + Tint | 1398 | 14 | 0 | 815 | 81 | 10 | 0 |
| glslang + naga | 1219 | 68 | 1 | 807 | 213 | 10 | 0 |
| CrossTL | 401 | 10 | 324 | 1583 | 0 | 0 | 0 |
| OneShader | 1002 | 22 | 31 | 1263 | 0 | 0 | 0 |
<!-- /bench:outcomes -->

"Refused" is an error message of the first program, and "refused by the reader" one of Tint or naga
when it reads the SPIR-V. Many refusals are correct: WebGPU has no counterpart for some features,
for example a vertex shader without a position.

### Which step helps

<!-- bench:steps -->
| pipeline and step | shaders |
| --- | ---: |
| wgslift, Direct3D layout | 1957 |
| Slang, std140 and std430 layout | 850 |
| Slang, std140 and std430 layout, macros | 93 |
| Slang, std140 and std430 layout, macros, unchecked capabilities | 2 |
| Slang (SPIR-V) + Tint, Direct3D layout | 797 |
| Slang (SPIR-V) + Tint, std140 and std430 layout | 13 |
| Slang (SPIR-V) + Tint, Direct3D layout, macros | 81 |
| Slang (SPIR-V) + Tint, Direct3D layout, macros, unchecked capabilities | 13 |
| Slang (SPIR-V) + Tint, Direct3D layout, macros, names | 79 |
| Slang (SPIR-V) + Tint, std140 and std430 layout, macros, names | 3 |
| Slang (SPIR-V) + Tint, std140 and std430 layout, macros, names, through GLSL | 250 |
| DXC + Tint, Direct3D layout | 1661 |
| DXC + Tint, Direct3D layout, flat arrays | 16 |
| DXC + Tint, Vulkan layout | 27 |
| DXC + Tint, Vulkan layout, flat arrays | 0 |
| DXC + naga, Direct3D layout | 1574 |
| DXC + naga, Direct3D layout, flat arrays | 8 |
| DXC + naga, std140 and std430 layout | 37 |
| DXC + naga, std140 and std430 layout, flat arrays | 0 |
| glslang + Tint, Direct3D layout | 1283 |
| glslang + Tint, Direct3D layout, flat arrays | 0 |
| glslang + Tint, std140 and std430 layout | 0 |
| glslang + Tint, std140 and std430 layout, flat arrays | 0 |
| glslang + Tint, Direct3D layout, macro | 74 |
| glslang + Tint, Direct3D layout, macros, optimized for size | 41 |
| glslang + naga, Direct3D layout | 1111 |
| glslang + naga, Direct3D layout, flat arrays | 0 |
| glslang + naga, std140 and std430 layout | 0 |
| glslang + naga, std140 and std430 layout, flat arrays | 0 |
| glslang + naga, Direct3D layout, macro | 72 |
| glslang + naga, Direct3D layout, macros, optimized for size | 36 |
| CrossTL, Direct3D layout, std430 for structured buffers | 401 |
| OneShader, Vulkan layout | 821 |
| OneShader, Vulkan layout, no root signature | 125 |
| OneShader, Vulkan layout, no root signature, no registers | 56 |
<!-- /bench:steps -->

[`bench/tools.toml`](../bench/tools.toml) has the flags of each step. The layout is one of them. A
shader that needs another step than the Direct3D layout can
need other bytes in its buffers. Slang (SPIR-V) + Tint translates 332 shaders only in its last three
steps, and 253 of them are of this kind. A valid shader of the step "Direct3D layout" can need them
too: Tint moves a `float3` from byte 4 of a constant buffer to byte 16 and gives no message (the
case `cbuffer_packing`). The tables do not count how often that happens.

### By project

The adapted rate in percent. `directxtk` is DirectXTK, DirectXTK12 and the copies of both in
`xbox-atg-samples`.

<!-- bench:projects -->
| project | shaders | wgslift | Slang | Slang (SPIR-V) + Tint | DXC + Tint | DXC + naga | glslang + Tint | glslang + naga | CrossTL | OneShader |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| diligent-fx | 84 | 99 | 38 | 95 | 94 | 88 | 94 | 86 | 5 | 90 |
| diligent-samples | 90 | 98 | 10 | 93 | 97 | 94 | 97 | 93 | 19 | 94 |
| directx-graphics-samples | 113 | 95 | 79 | 88 | 95 | 87 | 74 | 63 | 42 | 70 |
| directx-sdk | 321 | 93 | 17 | 18 | 89 | 83 | 24 | 24 | 14 | 16 |
| directxtex | 10 | 100 | 80 | 80 | 70 | 70 | 60 | 60 | 0 | 60 |
| directxtk | 255 | 100 | 33 | 40 | 100 | 69 | 100 | 71 | 55 | 39 |
| donut | 41 | 93 | 22 | 61 | 68 | 71 | 56 | 56 | 27 | 41 |
| fidelityfx-sdk | 160 | 73 | 35 | 45 | 57 | 59 | 32 | 33 | 3 | 20 |
| gpu-prefix-sums | 54 | 41 | 31 | 26 | 26 | 31 | 26 | 17 | 13 | 41 |
| gpu-sorting | 20 | 40 | 15 | 20 | 35 | 20 | 20 | 10 | 0 | 35 |
| khronos-vulkan-samples | 73 | 89 | 77 | 82 | 88 | 82 | 84 | 82 | 1 | 77 |
| miniengine | 175 | 100 | 83 | 90 | 62 | 61 | 88 | 84 | 12 | 41 |
| nvidia-image-scaling | 2 | 100 | 50 | 100 | 100 | 100 | 100 | 100 | 0 | 0 |
| outdoor-light-scattering | 26 | 96 | 4 | 4 | 96 | 69 | 4 | 4 | 4 | 4 |
| physx-flow | 87 | 99 | 99 | 99 | 99 | 95 | 99 | 95 | 0 | 31 |
| saschawillems-vulkan | 226 | 96 | 85 | 94 | 95 | 89 | 95 | 87 | 3 | 92 |
| separable-sss | 17 | 100 | 0 | 0 | 94 | 76 | 0 | 0 | 0 | 0 |
| smaa | 11 | 100 | 0 | 0 | 100 | 55 | 0 | 0 | 0 | 0 |
| tressfx | 37 | 89 | 11 | 11 | 78 | 81 | 78 | 84 | 0 | 62 |
| urho3d | 60 | 100 | 0 | 100 | 100 | 38 | 100 | 43 | 38 | 100 |
| wicked-engine | 308 | 36 | 0 | 0 | 0 | 34 | 0 | 0 | 0 | 0 |
| windows-terminal | 12 | 100 | 92 | 83 | 92 | 92 | 92 | 100 | 75 | 75 |
| windows-universal-samples | 52 | 81 | 67 | 67 | 77 | 75 | 75 | 52 | 67 | 73 |
| xbox-atg-samples | 84 | 92 | 62 | 73 | 89 | 85 | 71 | 65 | 35 | 42 |
<!-- /bench:projects -->

43 of these shaders are valid only by another way than wgslift. 27 of them are vertex shaders
without a position, which feed a hull or geometry shader. wgslift refuses them, because WebGPU has
no such stages. Tint adds a position of zeros, so the WGSL is valid but draws nothing. Two others
only read an `RWStructuredBuffer` in a vertex shader. OneShader declares it as read-only, which is
right, and wgslift refuses it. 62 shaders are valid only with wgslift.

One project and one kind of file decide much of the differences:

<!-- bench:without -->
| pipeline | all | without `wicked-engine` | without `.fx` and `.fxh` files | without both |
| --- | ---: | ---: | ---: | ---: |
| shaders | 2318 | 2010 | 1747 | 1439 |
| wgslift | 84.4 | 91.8 | 80.3 | 89.8 |
| Slang | 40.8 | 47.0 | 47.7 | 58.0 |
| Slang (SPIR-V) + Tint | 53.3 | 61.5 | 61.6 | 74.8 |
| DXC + Tint | 73.5 | 84.8 | 66.0 | 80.1 |
| DXC + naga | 69.8 | 75.4 | 67.4 | 74.6 |
| glslang + Tint | 60.3 | 69.6 | 62.1 | 75.4 |
| glslang + naga | 52.6 | 60.6 | 56.3 | 68.3 |
| CrossTL | 17.3 | 20.0 | 13.7 | 16.7 |
| OneShader | 43.2 | 49.9 | 48.4 | 58.8 |
<!-- /bench:without -->

Wicked Engine uses arrays of resources without a size, and templates. `.fx` files are effect files:
they hold techniques and states next to the shaders.

#### Why the rate of Slang is low

There are five large reasons:

- It reports a cyclic include for Wicked Engine, whose file has an include guard. This is not the
  only reason there: with all includes in one file, 40 of 40 such shaders failed because of the
  syntax.
- It does not read the syntax of effect files.
- It does not accept `SV_Position` as an input of a vertex shader. DirectXTK does this in many of
  its vertex shaders.
- Its WGSL output does not support an `out` parameter of the entry point. For a structure, Slang
  writes a pointer into the signature of the WGSL function. For a single value with `SV_Target` it
  gives the error E55202. The way over SPIR-V and Tint does not have this problem.
- It does not shorten a vector by itself, for example when a `float3` gets a `float4`. HLSL does
  this with a warning.

We repeated all but the second one with files of a few lines.

#### Why the rates of CrossTL and OneShader are low

The first error of each shader that fails in every step, in the largest groups:

| CrossTL | shaders |
| --- | ---: |
| a list of values for a matrix, almost only in Wicked Engine | 325 |
| a type that it does not know, most of them in the DirectX SDK | 189 |
| naga refuses the WGSL: an attribute is there twice, such as a location | 188 |
| a storage texture without a format | 182 |
| `ConstantBuffer<T>` | 166 |
| `SV_VertexID` | 140 |
| two resources get the same binding | 76 |

| OneShader | shaders |
| --- | ---: |
| a number such as `70.0.xxx`, almost only in Wicked Engine | 318 |
| a storage texture without a format | 214 |
| a missing sign after a declaration, most of them in the DirectX SDK | 181 |
| a semantic that it does not take for the input of a vertex shader | 160 |
| the parameter list of a function, most of them in the DirectX SDK | 116 |
| naga refuses the WGSL: it does not know an extension in `enable` | 50 |

An error can hide the next one, so a fix for one group does not add the whole group to the rate.
Wicked Engine alone is 308 of the 2,318 shaders, and one rule stops almost all of it in each of the
two. An error in one entry point also stops CrossTL for all others of the file.

### Checks that are off

HLSL allows a derivative and a subgroup operation in non-uniform control flow, and WGSL does not. A
directive in the WGSL turns such a check off. wgslift writes
`diagnostic(off, derivative_uniformity);` into every module, and
`diagnostic(off, subgroup_uniformity);` into every module with subgroups. Tint writes both lines,
because we give it the two flags for SPIR-V with such code. CrossTL and OneShader write them into
some of their modules, and Slang and naga write none.

<!-- bench:checks -->
| pipeline | strict, Tint accepts it | of these, a directive turns off a check | of these, Tint rejects it without the directive |
| --- | ---: | ---: | ---: |
| wgslift | 2021 | 2021 | 71 |
| Slang | 857 | 0 | 0 |
| Slang (SPIR-V) + Tint | 827 | 827 | 49 |
| DXC + Tint | 1700 | 1700 | 62 |
| DXC + naga | 1583 | 0 | 0 |
| glslang + Tint | 1289 | 1289 | 26 |
| glslang + naga | 1112 | 0 | 0 |
| CrossTL | 403 | 2 | 0 |
| OneShader | 841 | 222 | 39 |
<!-- /bench:checks -->

### Storage textures

In WebGPU a shader can read and write the same storage texture only in the formats `r32float`,
`r32sint` and `r32uint`. The feature `texture-formats-tier2` adds more formats, and some, such as
`rg32float`, are never possible. A browser makes no pipeline from such a shader without the feature,
but naga and Tint accept it here, so it is valid in the tables above. This table shows what the
formats of the used storage textures need in the adapted WGSL. It does not check limits: up to 12
shaders of a pipeline use more than 4 storage textures, the default limit of WebGPU.

<!-- bench:storage -->
| pipeline | valid, uses a storage texture | formats of core WebGPU | formats of an optional feature | not possible in WebGPU |
| --- | ---: | ---: | ---: | ---: |
| wgslift | 351 | 315 | 36 | 0 |
| Slang | 228 | 56 | 149 | 23 |
| Slang (SPIR-V) + Tint | 249 | 61 | 159 | 29 |
| DXC + Tint | 208 | 65 | 112 | 31 |
| DXC + naga | 260 | 73 | 147 | 40 |
| glslang + Tint | 205 | 47 | 141 | 17 |
| glslang + naga | 205 | 46 | 142 | 17 |
| CrossTL | 0 | 0 | 0 | 0 |
| OneShader | 1 | 1 | 0 | 0 |
<!-- /bench:storage -->

More formats are possible for a texture that a shader only writes. wgslift declares it as `write`.
The pipelines with Slang, DXC and glslang declare every storage texture as `read_write`. It is a
small defect: we changed this word where the shader only writes, and then 89 to 95 % of their
shaders that need more than core WebGPU did not need it any more, and both validators still accepted
them.

wgslift has an advantage here. When the HLSL names no format, it takes one that holds a texel
exactly, such as `rgba32float`. It gives a warning only when the format needs an optional feature.
All 351 of its shaders in the table depend on such a choice, and the host has to use that format.
DXC and glslang choose for some types of texels too. CrossTL and OneShader never choose and refuse
the shader. We wrote a format for each type of texel into the HLSL of the shaders that fail for this
reason. Then OneShader translates 51.3 % of "HLSL that DXC accepts" and not 43.2 %, DXC + Tint 75.8
% and not 73.5 %, and DXC + naga 72.4 % and not 69.8 %. CrossTL ignores such a format. The other
tables do not count this, because the shaders are not changed there. For the held-out part we do not
know it.

## Speed

Only shaders that every compared compiler translates with its strict flags are timed. The easy
shaders are over-represented in such a set, so its size is printed. These sets are a part of "HLSL
that DXC accepts".

CrossTL and OneShader came last, and every pipeline makes the common set smaller. They are in the
common sets because all pipelines still share 20 shaders of each stage, as many as the table "from
file to file" takes. For compute shaders it is exactly 20. The set has fewer and easier shaders
because of them.

<!-- bench:common -->
| pipelines | shaders that all of them translate | vertex | pixel | compute |
| --- | ---: | ---: | ---: | ---: |
| all | 128 | 32 | 76 | 20 |
| all without CrossTL and OneShader | 472 | 154 | 259 | 59 |
| wgslift, Slang, DXC + Tint, DXC + naga | 731 | 197 | 290 | 244 |
| wgslift and Slang | 849 | 207 | 315 | 327 |
| wgslift and Slang (SPIR-V) + Tint | 788 | 230 | 440 | 118 |
| wgslift and DXC + Tint | 1634 | 593 | 690 | 351 |
| wgslift and DXC + naga | 1567 | 497 | 658 | 412 |
| wgslift and glslang + Tint | 1269 | 485 | 531 | 253 |
| wgslift and glslang + naga | 1109 | 368 | 509 | 232 |
| wgslift and CrossTL | 401 | 199 | 174 | 28 |
| wgslift and OneShader | 819 | 293 | 409 | 117 |
<!-- /bench:common -->

The three measurements below answer different questions. Do not subtract one from another. The
programs do not do the same work either:

| table | who does more |
| --- | --- |
| warm process, many threads | DXC optimizes with `-O3`, and it validates its SPIR-V without `-Vd`. DXC + naga validates a second time in naga. Slang reads its command line in each call. wgslift does not optimize and does not validate. "wgslift + naga validation" also reads its WGSL with naga and validates it. |
| start of a program | naga and Tint read the SPIR-V of the shader, the others the HLSL. |
| file to file | naga and DXC validate, wgslift does not. The time between two programs is not counted, which favors the pipelines with two programs a little. |

All times were measured twice, with an hour between the two runs and another random order. The tables
below show the first run. This table compares the two:

<!-- bench:windows -->
The largest difference is 3.6 %.

| number | seed 1 | seed 2 | difference, % |
| --- | ---: | ---: | ---: |
| file to file, ms: CrossTL | 809 | 808 | -0.2 |
| file to file, ms: DXC + naga | 18.3 | 18.4 | +1.0 |
| file to file, ms: DXC + Tint | 19.8 | 19.9 | +0.5 |
| file to file, ms: glslang + naga | 27.4 | 27.3 | -0.1 |
| file to file, ms: glslang + Tint | 29.1 | 28.7 | -1.3 |
| file to file, ms: OneShader | 163 | 162 | -0.2 |
| file to file, ms: Slang | 112 | 113 | +1.4 |
| file to file, ms: Slang (SPIR-V) + Tint | 121 | 123 | +1.5 |
| file to file, ms: wgslift | 6.09 | 6.08 | -0.1 |
| shaders per second: DXC + naga, 1 thread | 102 | 102 | -0.1 |
| shaders per second: DXC + naga, 4 threads | 388 | 386 | -0.4 |
| shaders per second: DXC + naga, 8 threads | 686 | 696 | +1.4 |
| shaders per second: DXC -O3 (SPIR-V only), 1 thread | 104 | 104 | -0.2 |
| shaders per second: DXC -O3 (SPIR-V only), 4 threads | 393 | 393 | -0.0 |
| shaders per second: DXC -O3 (SPIR-V only), 8 threads | 683 | 702 | +2.8 |
| shaders per second: Slang, 1 thread | 54.7 | 54.7 | -0.1 |
| shaders per second: Slang, 4 threads | 202 | 200 | -1.3 |
| shaders per second: Slang, 8 threads | 348 | 349 | +0.4 |
| shaders per second: wgslift, 1 thread | 613 | 614 | +0.2 |
| shaders per second: wgslift, 4 threads | 2325 | 2341 | +0.7 |
| shaders per second: wgslift, 8 threads | 4065 | 4066 | +0.0 |
| start, ms: CrossTL | 794 | 790 | -0.4 |
| start, ms: dxc | 11.9 | 11.8 | -1.3 |
| start, ms: glslang | 21.6 | 21.4 | -1.0 |
| start, ms: naga | 5.00 | 5.12 | +2.5 |
| start, ms: OneShader | 125 | 124 | -0.9 |
| start, ms: slangc | 104 | 105 | +0.6 |
| start, ms: tint | 6.33 | 6.10 | -3.6 |
| start, ms: wgslift | 5.59 | 5.45 | -2.4 |
| warm process, ms: DXC + naga | 3.11 | 3.12 | +0.1 |
| warm process, ms: DXC -O3 (SPIR-V only) | 3.03 | 3.03 | -0.3 |
| warm process, ms: DXC -Od (SPIR-V only) | 1.81 | 1.82 | +0.1 |
| warm process, ms: DXC -Od -Vd (SPIR-V only) | 1.61 | 1.62 | +0.3 |
| warm process, ms: Slang | 10.4 | 10.6 | +1.2 |
| warm process, ms: wgslift | 0.512 | 0.510 | -0.4 |
| warm process, ms: wgslift + naga validation | 0.617 | 0.618 | +0.2 |
<!-- /bench:windows -->

### In a warm process

One call reads the HLSL file and gives the output in memory. The compiler is loaded and has run
before. Tint, glslang, CrossTL and OneShader are missing here, because we ran them only as programs.
DXC to SPIR-V is only half of a pipeline.

The time compared with wgslift, which is mostly smaller for larger shaders:

<!-- bench:sizes-of-shaders -->
Half of the timed shaders have less than 1.86 kB after the preprocessor. In the corpus half have less than 9.38 kB, and 17 % are larger than the largest timed one.

| time compared with wgslift | 0.156 to 0.695 kB | 0.751 to 1.81 kB | 1.90 to 10.3 kB | 10.6 to 67.2 kB |
| --- | ---: | ---: | ---: | ---: |
| wgslift | 1.0 | 1.0 | 1.0 | 1.0 |
| DXC + naga | 7.1 | 7.2 | 5.3 | 4.3 |
| DXC -O3 (SPIR-V only) | 6.9 | 7.0 | 5.2 | 4.3 |
| DXC -Od (SPIR-V only) | 4.4 | 4.2 | 3.0 | 3.2 |
| DXC -Od -Vd (SPIR-V only) | 3.9 | 3.7 | 2.7 | 3.0 |
| Slang | 22.5 | 23.5 | 15.3 | 9.9 |
| wgslift + naga validation | 1.3 | 1.4 | 1.2 | 1.1 |
<!-- /bench:sizes-of-shaders -->

Each shader counts once, with its median time. "p90" is the time below which 90 % of the shaders
are. It is not the time of a slow run of one shader. The chart leaves out DXC without optimization.

<!-- bench:process -->
![Shaders done within a time](../bench/charts/process.svg)

200 shaders, chosen by their hash from the 731 that wgslift, Slang, DXC + Tint, DXC + naga translate:

| over the shaders | median, ms | p90 | maximum | sum |
| --- | ---: | ---: | ---: | ---: |
| wgslift | 0.512 | 4.51 | 9.62 | 324 |
| DXC + naga | 3.11 | 25.8 | 121 | 1902 |
| DXC -O3 (SPIR-V only) | 3.03 | 25.8 | 120 | 1881 |
| DXC -Od (SPIR-V only) | 1.81 | 16.3 | 74.2 | 1255 |
| DXC -Od -Vd (SPIR-V only) | 1.61 | 15.2 | 70.8 | 1174 |
| Slang | 10.4 | 44.9 | 77.0 | 3764 |
| wgslift + naga validation | 0.617 | 5.16 | 11.0 | 371 |

200 shaders, chosen by their hash from the 849 that wgslift, Slang translate:

| over the shaders | median, ms | p90 | maximum | sum |
| --- | ---: | ---: | ---: | ---: |
| wgslift | 0.572 | 4.41 | 9.62 | 332 |
| Slang | 11.7 | 43.5 | 77.0 | 3918 |

200 shaders, chosen by their hash from the 1634 that wgslift, DXC + Tint translate:

| over the shaders | median, ms | p90 | maximum | sum |
| --- | ---: | ---: | ---: | ---: |
| wgslift | 1.20 | 4.15 | 10.1 | 365 |
| DXC -O3 (SPIR-V only) | 4.51 | 13.8 | 120 | 1661 |
| DXC -Od (SPIR-V only) | 3.20 | 9.04 | 74.2 | 1130 |
| DXC -Od -Vd (SPIR-V only) | 2.98 | 8.68 | 69.5 | 1054 |

200 shaders, chosen by their hash from the 1567 that wgslift, DXC + naga translate:

| over the shaders | median, ms | p90 | maximum | sum |
| --- | ---: | ---: | ---: | ---: |
| wgslift | 1.02 | 4.63 | 36.2 | 505 |
| wgslift + naga validation | 1.15 | 5.38 | 36.6 | 548 |
| DXC + naga | 4.43 | 17.3 | 122 | 2024 |

To load the library and make a compiler, which is not in the times above. wgslift and naga are a part of the program that measures.

| compiler | first time, ms | median of the others, ms |
| --- | ---: | ---: |
| DXC | 3.09 | 0.023 |
| Slang | 78.9 | 63.3 |

How steady the samples are:

| compiler | samples | middle half around the median, % | above 3 times the median | largest factor |
| --- | ---: | ---: | ---: | ---: |
| wgslift | 3540 | 2.3 | 0 | 2.1 |
| DXC + naga | 3110 | 0.9 | 0 | 1.3 |
| DXC -O3 (SPIR-V only) | 3170 | 0.8 | 0 | 1.5 |
| DXC -Od (SPIR-V only) | 3170 | 0.9 | 0 | 1.3 |
| DXC -Od -Vd (SPIR-V only) | 3170 | 1.0 | 0 | 1.3 |
| Slang | 2190 | 2.3 | 0 | 1.3 |
| wgslift + naga validation | 3110 | 2.1 | 0 | 1.5 |
<!-- /bench:process -->

Many threads, each with its own compiler:

<!-- bench:batch -->
| compiler | shaders per second, 1 thread | 4 threads | 8 threads |
| --- | ---: | ---: | ---: |
| wgslift | 613 | 2325 | 4065 |
| DXC + naga | 102 | 388 | 686 |
| DXC -O3 (SPIR-V only) | 104 | 393 | 683 |
| Slang | 55 | 202 | 348 |
<!-- /bench:batch -->

### Start of a program

One new process for the smallest pixel shader. The files are in the cache of the system.

<!-- bench:start -->
![Start of each program](../bench/charts/start.svg)

| program | median, ms | middle half | largest working set, MiB |
| --- | ---: | ---: | ---: |
| wgslift | 5.59 | 5.36 to 5.89 | 6 |
| crosstl | 794 | 792 to 795 | 94 |
| dxc | 11.9 | 11.5 to 12.2 | 14 |
| glslang | 21.6 | 21.1 to 22.2 | 24 |
| naga | 5.00 | 4.79 to 5.33 | 6 |
| oneshader | 125 | 124 to 125 | 26 |
| slangc | 104 | 104 to 105 | 190 |
| tint | 6.33 | 6.06 to 6.76 | 8 |
<!-- /bench:start -->

### From file to file

New processes for every shader: all programs of the pipeline, one after the other. For small
shaders this shows mostly the start of the programs. CrossTL has no option for a single entry point
when it writes WGSL, so its time is for the whole file. This table has no warm-up. The first of its 8
rounds is slower, for wgslift by 22 to 24 % and for the others by at most 6 %, with both seeds. The
median hides most of it: without that round the time of wgslift is 1.5 to 1.8 % lower.

<!-- bench:pipeline -->
![Time from file to file](../bench/charts/pipeline.svg)

60 shaders, chosen by stage and size from the 128 that every pipeline translates.

| over the shaders | median, ms | p90 |
| --- | ---: | ---: |
| wgslift | 6.09 | 7.25 |
| Slang | 112 | 119 |
| Slang (SPIR-V) + Tint | 121 | 130 |
| DXC + Tint | 19.8 | 26.3 |
| DXC + naga | 18.3 | 23.2 |
| glslang + Tint | 29.1 | 33.3 |
| glslang + naga | 27.4 | 29.6 |
| CrossTL | 809 | 869 |
| OneShader | 163 | 182 |

How steady the samples are:

| compiler | samples | middle half around the median, % | above 3 times the median | largest factor |
| --- | ---: | ---: | ---: | ---: |
| wgslift | 480 | 10.1 | 0 | 1.5 |
| CrossTL | 480 | 0.5 | 0 | 1.0 |
| DXC + naga | 480 | 4.7 | 0 | 1.2 |
| DXC + Tint | 480 | 4.5 | 0 | 1.2 |
| glslang + naga | 480 | 3.1 | 0 | 1.2 |
| glslang + Tint | 480 | 3.1 | 0 | 1.2 |
| OneShader | 480 | 0.8 | 0 | 1.0 |
| Slang | 480 | 1.6 | 0 | 1.1 |
| Slang (SPIR-V) + Tint | 480 | 1.7 | 0 | 1.1 |
<!-- /bench:pipeline -->

### Size of the output

The WGSL of the strict flags as text, for the shaders that every pipeline translates. No program
made it smaller. The bounds checks of wgslift are in its size. Its command line has
`--no-bounds-checks`. The WGSL of CrossTL has every entry point of the file.

<!-- bench:sizes -->
128 shaders.

| pipeline | median, bytes | sum, KiB | size compared with wgslift |
| --- | ---: | ---: | ---: |
| wgslift | 918 | 158 | 1.00 |
| Slang | 697 | 184 | 0.86 |
| Slang (SPIR-V) + Tint | 662 | 121 | 0.72 |
| DXC + Tint | 557 | 110 | 0.64 |
| DXC + naga | 897 | 158 | 0.95 |
| glslang + Tint | 580 | 110 | 0.65 |
| glslang + naga | 815 | 157 | 0.91 |
| CrossTL | 882 | 331 | 1.11 |
| OneShader | 936 | 176 | 1.03 |

53 of the 128 files of CrossTL have more entry points than the asked one.
<!-- /bench:sizes -->

### Files and memory

Only the files that the pipeline needs, not the whole download. Python, the package `gast` and the
.NET runtime are not in the size of CrossTL and OneShader. CrossTL counts as its packed download.
Unpacked it has 33 MiB in 1,811 files. The memory is the largest of the
processes of a pipeline, for the shaders of "from file to file", with the runtime.

<!-- bench:footprint -->
| pipeline | programs | files | size of the files, MiB | largest working set, MiB, median over the shaders | maximum |
| --- | ---: | ---: | ---: | ---: | ---: |
| wgslift | 1 | 1 | 6.0 | 6.6 | 7.4 |
| Slang | 1 | 2 | 26.5 | 190.8 | 193.3 |
| Slang (SPIR-V) + Tint | 2 | 4 | 39.7 | 192.7 | 195.6 |
| DXC + Tint | 2 | 3 | 29.9 | 15.2 | 16.7 |
| DXC + naga | 2 | 3 | 28.2 | 15.2 | 16.7 |
| glslang + Tint | 2 | 2 | 12.1 | 24.0 | 24.0 |
| glslang + naga | 2 | 2 | 10.4 | 24.0 | 24.0 |
| CrossTL | 1 | 1 | 7.4 | 94.4 | 97.7 |
| OneShader | 1 | 2 | 1.1 | 28.1 | 33.2 |
<!-- /bench:footprint -->

### Making a pipeline object

The time that wgpu needs for the WGSL: to read and validate it (`create_shader_module`), and to
make a compute pipeline with an automatic layout. For Vulkan, wgpu turns the WGSL into SPIR-V. For
Direct3D 12 it turns the WGSL into HLSL, and FXC or DXC compiles that. The driver compiles the
result. Most of this is processor time, so a round counts only on a quiet machine, as for the speed.
Each round has a new device, and each object has its own name for the entry point. So neither wgpu
nor the driver finds an old result in a cache. A shader is left out for every pipeline when one
object needs more than a second.
Only compute shaders that every pipeline translates are here, and only the ones that wgpu accepts
from all of them count for the time. For 7 of the 20 shaders the WGSL of CrossTL has more than one
compute entry point. wgpu reads all of them and makes the pipeline from the asked one.

The WGSL of wgslift is the slowest here, and only OneShader with FXC is slower. Most of the
difference comes from the checks that wgslift writes for each index: with `--no-bounds-checks` it is
level with the others.

<!-- bench:gpu-create -->
**wgpu with Direct3D 12 and DXC 1.10.2611 (2026-12-02)**, on NVIDIA GeForce RTX 4070 Ti SUPER, driver 32.0.16.1088, 2026-12-23. 20 shaders, 8 rounds. Other programs used at most 3.3 % of the processors in a round.

| WGSL of | rejected | module, ms, median | pipeline, ms, median | both compared with wgslift |
| --- | ---: | ---: | ---: | ---: |
| wgslift | 0 | 0.108 | 8.37 | 1.00 |
| Slang | 0 | 0.124 | 6.52 | 0.88 |
| Slang (SPIR-V) + Tint | 0 | 0.098 | 6.80 | 0.86 |
| DXC + Tint | 0 | 0.091 | 7.04 | 0.88 |
| DXC + naga | 0 | 0.105 | 7.22 | 0.91 |
| glslang + Tint | 0 | 0.095 | 6.80 | 0.87 |
| glslang + naga | 0 | 0.119 | 6.98 | 0.90 |
| CrossTL | 0 | 0.207 | 7.18 | 0.90 |
| OneShader | 0 | 0.114 | 6.99 | 0.90 |
| wgslift with `--no-bounds-checks` | 0 | 0.100 | 7.00 | 0.89 |

**wgpu with Direct3D 12 and FXC**, on NVIDIA GeForce RTX 4070 Ti SUPER, driver 32.0.16.1088, 2026-12-23. 17 shaders without 3 that needed more than 1 s for an object, 8 rounds. Other programs used at most 3.1 % of the processors in a round.

| WGSL of | rejected | module, ms, median | pipeline, ms, median | both compared with wgslift |
| --- | ---: | ---: | ---: | ---: |
| wgslift | 0 | 0.101 | 4.91 | 1.00 |
| Slang | 0 | 0.102 | 3.98 | 0.82 |
| Slang (SPIR-V) + Tint | 0 | 0.086 | 4.42 | 0.90 |
| DXC + Tint | 0 | 0.080 | 4.63 | 0.91 |
| DXC + naga | 0 | 0.092 | 4.59 | 0.91 |
| glslang + Tint | 0 | 0.085 | 4.76 | 0.94 |
| glslang + naga | 0 | 0.097 | 4.73 | 0.92 |
| CrossTL | 0 | 0.185 | 4.30 | 0.90 |
| OneShader | 0 | 0.111 | 5.45 | 1.08 |
| wgslift with `--no-bounds-checks` | 0 | 0.089 | 4.38 | 0.86 |

**wgpu with Vulkan**, on NVIDIA GeForce RTX 4070 Ti SUPER, driver NVIDIA 610.88, 2026-12-23. 20 shaders, 8 rounds. Other programs used at most 4.0 % of the processors in a round.

| WGSL of | rejected | module, ms, median | pipeline, ms, median | both compared with wgslift |
| --- | ---: | ---: | ---: | ---: |
| wgslift | 0 | 0.109 | 4.47 | 1.00 |
| Slang | 0 | 0.125 | 3.59 | 0.87 |
| Slang (SPIR-V) + Tint | 0 | 0.098 | 3.50 | 0.85 |
| DXC + Tint | 0 | 0.092 | 3.57 | 0.89 |
| DXC + naga | 0 | 0.106 | 3.71 | 0.92 |
| glslang + Tint | 0 | 0.096 | 3.57 | 0.88 |
| glslang + naga | 0 | 0.120 | 3.69 | 0.93 |
| CrossTL | 0 | 0.208 | 3.96 | 0.93 |
| OneShader | 0 | 0.115 | 3.77 | 0.91 |
| wgslift with `--no-bounds-checks` | 0 | 0.101 | 3.60 | 0.88 |
<!-- /bench:gpu-create -->

### Time on the graphics card

Three compute shaders of ours from `demos/shaders/compute`, with the same data for every pipeline:
a filter over 1920 x 1080 texels, a product of two matrices with 511 x 512 and 512 x 513 elements,
and a histogram of 64 MiB. The result has to be right before the time counts. The times are the
timestamps of the card around one compute pass, and the pipelines take turns in a random order. Each
pipeline has the first set of its adapted flags that gives a right result. "No result" means that
the compiler fails, that wgpu rejects the WGSL, or that values are wrong. The last two can also be a
defect of wgpu. CrossTL and OneShader fail in the filter, because its storage texture has no format,
and CrossTL fails in the histogram. With a format in the HLSL, OneShader translates the filter.

The times belong to the WGSL together with wgpu 30.0.2, its own naga 30.0.2 and the shader compiler,
not to the WGSL alone. wgpu takes FXC for Direct3D 12 when it finds no DXC, and the two can give
other times for the same WGSL. So each of them has its own table. None of the three shaders has a
table of constants.

wgslift writes a check for each index into a buffer or a texture, unless `--no-bounds-checks` is
given: as in Direct3D, a read outside of a buffer gives zero, and a write there does nothing. The
WGSL of the other pipelines has no such checks in these three shaders. wgpu adds its own ones to the
code of every pipeline. In the product of matrices the inner loop only reads two buffers, so the
checks cost the most there, and the WGSL of wgslift is the slowest of all. In the middle of the run
the card got about 6 % faster in this shader, for every WGSL alike. A difference of a few percent
says nothing about other shaders. With Direct3D 12 the clock has steps of 1.024
microseconds.

<!-- bench:gpu-run -->
**wgpu with Direct3D 12 and DXC 1.10.2611 (2026-12-02)**, on NVIDIA GeForce RTX 4070 Ti SUPER, driver 32.0.16.1088, 2026-12-23. 60 passes each.

| shader | WGSL of | median, ms | middle half | compared with wgslift, % |
| --- | ---: | ---: | ---: | ---: |
| filter | wgslift | 0.120 | 0.120 to 0.120 | +0.0 |
| filter | Slang | 0.119 | 0.119 to 0.119 | -0.9 |
| filter | Slang (SPIR-V) + Tint | 0.119 | 0.119 to 0.119 | -0.9 |
| filter | DXC + Tint | 0.119 | 0.118 to 0.119 | -0.9 |
| filter | DXC + naga | no result |  |  |
| filter | glslang + Tint | 0.119 | 0.119 to 0.119 | -0.9 |
| filter | glslang + naga | no result |  |  |
| filter | CrossTL | no result |  |  |
| filter | OneShader | no result |  |  |
| filter | wgslift with `--no-bounds-checks` | 0.119 | 0.118 to 0.119 | -0.9 |
| histogram | wgslift | 0.113 | 0.112 to 0.113 | +0.0 |
| histogram | Slang | no result |  |  |
| histogram | Slang (SPIR-V) + Tint | 0.112 | 0.112 to 0.114 | -0.5 |
| histogram | DXC + Tint | 0.119 | 0.118 to 0.119 | +5.5 |
| histogram | DXC + naga | 0.119 | 0.118 to 0.119 | +5.5 |
| histogram | glslang + Tint | 0.112 | 0.112 to 0.113 | -0.9 |
| histogram | glslang + naga | 0.112 | 0.112 to 0.113 | -0.9 |
| histogram | CrossTL | no result |  |  |
| histogram | OneShader | 0.112 | 0.112 to 0.113 | -0.9 |
| histogram | wgslift with `--no-bounds-checks` | 0.113 | 0.112 to 0.114 | +0.0 |
| multiply | wgslift | 0.234 | 0.222 to 0.236 | +0.0 |
| multiply | Slang | 0.212 | 0.201 to 0.213 | -9.6 |
| multiply | Slang (SPIR-V) + Tint | 0.212 | 0.202 to 0.213 | -9.6 |
| multiply | DXC + Tint | 0.213 | 0.202 to 0.213 | -9.2 |
| multiply | DXC + naga | 0.213 | 0.202 to 0.213 | -9.2 |
| multiply | glslang + Tint | 0.217 | 0.205 to 0.218 | -7.4 |
| multiply | glslang + naga | 0.217 | 0.206 to 0.218 | -7.4 |
| multiply | CrossTL | 0.217 | 0.206 to 0.218 | -7.4 |
| multiply | OneShader | 0.209 | 0.198 to 0.210 | -10.9 |
| multiply | wgslift with `--no-bounds-checks` | 0.217 | 0.206 to 0.218 | -7.4 |

**wgpu with Direct3D 12 and FXC**, on NVIDIA GeForce RTX 4070 Ti SUPER, driver 32.0.16.1088, 2026-12-23. 60 passes each.

| shader | WGSL of | median, ms | middle half | compared with wgslift, % |
| --- | ---: | ---: | ---: | ---: |
| filter | wgslift | 0.125 | 0.125 to 0.126 | +0.0 |
| filter | Slang | 0.123 | 0.123 to 0.123 | -1.6 |
| filter | Slang (SPIR-V) + Tint | 0.123 | 0.122 to 0.123 | -1.6 |
| filter | DXC + Tint | 0.123 | 0.123 to 0.124 | -1.6 |
| filter | DXC + naga | no result |  |  |
| filter | glslang + Tint | 0.123 | 0.122 to 0.123 | -1.6 |
| filter | glslang + naga | no result |  |  |
| filter | CrossTL | no result |  |  |
| filter | OneShader | no result |  |  |
| filter | wgslift with `--no-bounds-checks` | 0.123 | 0.123 to 0.123 | -1.6 |
| histogram | wgslift | 0.117 | 0.116 to 0.117 | +0.0 |
| histogram | Slang | no result |  |  |
| histogram | Slang (SPIR-V) + Tint | 0.113 | 0.112 to 0.114 | -3.5 |
| histogram | DXC + Tint | 0.119 | 0.118 to 0.120 | +1.8 |
| histogram | DXC + naga | 0.119 | 0.118 to 0.120 | +1.8 |
| histogram | glslang + Tint | 0.113 | 0.112 to 0.114 | -3.5 |
| histogram | glslang + naga | 0.113 | 0.112 to 0.114 | -3.5 |
| histogram | CrossTL | no result |  |  |
| histogram | OneShader | 0.113 | 0.113 to 0.114 | -3.5 |
| histogram | wgslift with `--no-bounds-checks` | 0.113 | 0.112 to 0.115 | -3.5 |
| multiply | wgslift | 0.252 | 0.240 to 0.256 | +0.0 |
| multiply | Slang | 0.217 | 0.205 to 0.217 | -13.8 |
| multiply | Slang (SPIR-V) + Tint | 0.217 | 0.205 to 0.218 | -14.0 |
| multiply | DXC + Tint | 0.212 | 0.201 to 0.213 | -15.9 |
| multiply | DXC + naga | 0.212 | 0.201 to 0.213 | -15.9 |
| multiply | glslang + Tint | 0.221 | 0.210 to 0.223 | -12.2 |
| multiply | glslang + naga | 0.222 | 0.211 to 0.223 | -11.8 |
| multiply | CrossTL | 0.225 | 0.214 to 0.227 | -10.6 |
| multiply | OneShader | 0.210 | 0.199 to 0.211 | -16.7 |
| multiply | wgslift with `--no-bounds-checks` | 0.225 | 0.214 to 0.226 | -10.6 |

**wgpu with Vulkan**, on NVIDIA GeForce RTX 4070 Ti SUPER, driver NVIDIA 610.88, 2026-12-23. 60 passes each.

| shader | WGSL of | median, ms | middle half | compared with wgslift, % |
| --- | ---: | ---: | ---: | ---: |
| filter | wgslift | 0.124 | 0.124 to 0.125 | +0.0 |
| filter | Slang | 0.122 | 0.122 to 0.122 | -1.8 |
| filter | Slang (SPIR-V) + Tint | 0.122 | 0.121 to 0.122 | -1.9 |
| filter | DXC + Tint | 0.122 | 0.121 to 0.122 | -2.0 |
| filter | DXC + naga | no result |  |  |
| filter | glslang + Tint | 0.122 | 0.121 to 0.122 | -2.0 |
| filter | glslang + naga | no result |  |  |
| filter | CrossTL | no result |  |  |
| filter | OneShader | no result |  |  |
| filter | wgslift with `--no-bounds-checks` | 0.122 | 0.122 to 0.122 | -1.9 |
| histogram | wgslift | 0.114 | 0.114 to 0.116 | +0.0 |
| histogram | Slang | no result |  |  |
| histogram | Slang (SPIR-V) + Tint | 0.110 | 0.109 to 0.111 | -4.0 |
| histogram | DXC + Tint | 0.110 | 0.110 to 0.111 | -3.7 |
| histogram | DXC + naga | 0.110 | 0.109 to 0.111 | -3.9 |
| histogram | glslang + Tint | 0.110 | 0.109 to 0.111 | -4.0 |
| histogram | glslang + naga | 0.110 | 0.110 to 0.111 | -3.6 |
| histogram | CrossTL | no result |  |  |
| histogram | OneShader | 0.114 | 0.114 to 0.115 | -0.3 |
| histogram | wgslift with `--no-bounds-checks` | 0.114 | 0.113 to 0.115 | -0.5 |
| multiply | wgslift | 0.226 | 0.214 to 0.229 | +0.0 |
| multiply | Slang | 0.216 | 0.205 to 0.217 | -4.4 |
| multiply | Slang (SPIR-V) + Tint | 0.209 | 0.198 to 0.210 | -7.5 |
| multiply | DXC + Tint | 0.209 | 0.198 to 0.210 | -7.7 |
| multiply | DXC + naga | 0.211 | 0.199 to 0.212 | -6.9 |
| multiply | glslang + Tint | 0.209 | 0.198 to 0.210 | -7.6 |
| multiply | glslang + naga | 0.209 | 0.198 to 0.211 | -7.4 |
| multiply | CrossTL | 0.217 | 0.205 to 0.218 | -4.3 |
| multiply | OneShader | 0.217 | 0.205 to 0.217 | -4.3 |
| multiply | wgslift with `--no-bounds-checks` | 0.217 | 0.205 to 0.217 | -4.2 |
<!-- /bench:gpu-run -->

## Execution

Each case is a small shader for one documented rule of HLSL. It runs as HLSL in Direct3D 11 and 12,
which have to agree, and as the WGSL of each pipeline in wgpu, with the same inputs. The buffers are
bound by their numbers, and for CrossTL by their names, because it chooses the numbers itself.

<!-- bench:execute -->
Backends: dx12, vulkan.

| case | wgslift | Slang | Slang (SPIR-V) + Tint | DXC + Tint | DXC + naga | glslang + Tint | glslang + naga | CrossTL | OneShader |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `bit_functions`: countbits, reversebits and the first bits, also of zero | match | match | match | match | no WGSL | match | match | no WGSL | match |
| `buffer_atomics`: Interlocked functions on a writable buffer | match | invalid | match | match | match | match | match | match | match |
| `byte_address`: Reads and writes at byte offsets | match | match | match | match | match | match | no WGSL | no WGSL | match |
| `cbuffer_after_array`: A value after an array uses the rest of the last register | match | layout only | layout only | layout only | not run | no WGSL | no WGSL | match | layout only |
| `cbuffer_matrices`: Square matrices in a constant buffer, by column | match | match | not run | not run | match | not run | match | match | match |
| `cbuffer_matrix_2x3`: A matrix with 2 rows and 3 columns in a constant buffer | match | match | match | match | no WGSL | match | no WGSL | match | match |
| `cbuffer_packing`: Values in a constant buffer do not cross a register of 16 bytes | match | layout only | layout only | layout only | not run | layout only | no WGSL | match | match |
| `cbuffer_row_major`: A row_major matrix in a constant buffer | match | match | match | match | match | match | match | match | match |
| `conversions`: Conversions between numbers that fit | match | match | match | match | match | match | match | match | match |
| `float_to_int_limits`: A float outside the range of the integer | differs | differs | differs | differs | differs | differs | differs | differs | differs |
| `fmod_signs`: The result of fmod has the sign of the first operand | match | match | match | match | match | differs | differs | match | match |
| `groupshared_atomics`: Interlocked functions on groupshared memory | match | invalid | match | match | match | match | match | match | match |
| `groupshared_barrier`: Threads of a group share memory after a barrier | match | match | match | match | match | match | match | match | match |
| `inout_copies`: An inout argument is copied in and copied back | match | match | match | match | match | match | match | no WGSL | match |
| `integer_division`: Division and remainder of integers that are not zero | match | match | match | match | match | match | differs | match | match |
| `literal_bit_casts`: asint, asuint and asfloat of a literal keep its bits | match | match | match | match | match | differs | differs | match | match |
| `nan_rules`: min and max give the operand that is not a NaN | match | match | match | match | match | match | match | match | match |
| `pixel_derivatives`: Derivatives of an input in a pixel shader | match | match | match | match | match | match | match | match | match |
| `pixel_sampling`: Sample with mip levels in a pixel shader, and the position of the pixel | match | match | match | match | match | match | match | match | match |
| `rounding`: round takes the even number at a half; trunc, floor, ceil and frac | match | match | match | match | match | match | match | match | match |
| `shifts`: Shifts use the lowest five bits of the amount | match | match | match | match | match | match | match | match | match |
| `short_circuit`: In HLSL 2021, && and \|\| skip the second operand | match | match | match | match | match | out of scope | out of scope | match | match |
| `structured_float3`: A structured buffer has no padding after a float3 | match | layout only | layout only | layout only | layout only | layout only | layout only | layout only | layout only |
| `templates_and_methods`: Templates, methods and overloaded operators of HLSL 2021 | match | out of scope | out of scope | match | match | out of scope | out of scope | invalid | match |
| `texture_reads`: Load, and SampleLevel with a linear filter | match | match | match | match | match | match | match | match | match |
| `unsigned_division_by_zero`: An unsigned division by zero | match | differs | differs | differs | differs | differs | differs | match | differs |

The first value that differs:

- `float_to_int_limits`, wgslift (Direct3D layout): 8 of 16 values, first result[0]: Direct3D 2147483647, here 2147483520
- `float_to_int_limits`, Slang (std140 and std430 layout): 8 of 16 values, first result[0]: Direct3D 2147483647, here 2147483520
- `float_to_int_limits`, Slang (SPIR-V) + Tint (Direct3D layout): 8 of 16 values, first result[0]: Direct3D 2147483647, here 2147483520
- `float_to_int_limits`, DXC + Tint (Direct3D layout): 8 of 16 values, first result[0]: Direct3D 2147483647, here 2147483520
- `float_to_int_limits`, DXC + naga (Direct3D layout): 8 of 16 values, first result[0]: Direct3D 2147483647, here 2147483520
- `float_to_int_limits`, glslang + Tint (Direct3D layout): 8 of 16 values, first result[0]: Direct3D 2147483647, here 2147483520
- `float_to_int_limits`, glslang + naga (Direct3D layout): 8 of 16 values, first result[0]: Direct3D 2147483647, here 2147483520
- `float_to_int_limits`, CrossTL (Direct3D layout, std430 for structured buffers): 8 of 16 values, first result[0]: Direct3D 2147483647, here 2147483520
- `float_to_int_limits`, OneShader (Vulkan layout): 8 of 16 values, first result[0]: Direct3D 2147483647, here 2147483520
- `fmod_signs`, glslang + Tint (Direct3D layout): 4 of 16 values, first result[2]: Direct3D -1.5, here 0.5
- `fmod_signs`, glslang + naga (Direct3D layout): 4 of 16 values, first result[2]: Direct3D -1.5, here 0.5
- `integer_division`, glslang + naga (Direct3D layout): 1 of 32 values, first result[17]: Direct3D 7, here -33
- `literal_bit_casts`, glslang + Tint (Direct3D layout): 2 of 4 values, first result[0]: Direct3D 5, here 0
- `literal_bit_casts`, glslang + naga (Direct3D layout): 2 of 4 values, first result[0]: Direct3D 5, here 0
- `unsigned_division_by_zero`, Slang (std140 and std430 layout): 7 of 8 values, first result[0]: Direct3D 4294967295, here 0
- `unsigned_division_by_zero`, Slang (SPIR-V) + Tint (Direct3D layout): 7 of 8 values, first result[0]: Direct3D 4294967295, here 0
- `unsigned_division_by_zero`, DXC + Tint (Direct3D layout): 7 of 8 values, first result[0]: Direct3D 4294967295, here 0
- `unsigned_division_by_zero`, DXC + naga (Direct3D layout): 7 of 8 values, first result[0]: Direct3D 4294967295, here 0
- `unsigned_division_by_zero`, glslang + Tint (Direct3D layout): 7 of 8 values, first result[0]: Direct3D 4294967295, here 0
- `unsigned_division_by_zero`, glslang + naga (Direct3D layout): 7 of 8 values, first result[0]: Direct3D 4294967295, here 0
- `unsigned_division_by_zero`, OneShader (Vulkan layout): 7 of 8 values, first result[0]: Direct3D 4294967295, here 0

Not the same on every backend:

- `groupshared_barrier`, Slang (SPIR-V) + Tint: differs on dx12, match on vulkan
<!-- /bench:execute -->

- **Match:** the same values with the same bytes in the buffers.
- **Layout only:** the same values, but only when the buffers use the layout that the WGSL
  declares. A host that was written for Direct3D has to change its data.
- **Differs:** other values in both, with Direct3D and with Vulkan. wgpu translates the WGSL again
  and can make a mistake of its own, so one of them is not enough.
- **Out of scope:** the case needs HLSL 2021, and the program does not claim it.
- **Not run:** Tint accepts the WGSL and naga does not. wgpu uses naga.
- **Inconclusive:** the harness has no answer.

A difference is not always a defect of a program. Some rules of Direct3D are not rules of SPIR-V or
of WGSL: the result of an integer division by zero, or of a float that is too large for an integer.

We wrote the cases from the documentation of HLSL. They are not a sample of real shaders, so the
number of matches is not a score.

## Method

### Shaders

The corpus is the one of [`corpus/`](../corpus/README.md): open source projects at fixed revisions.
A shader is in the benchmark when FXC or DXC accepts it, both from the Windows SDK 10.0.26100.0 (DXC
1.9.2602.17). Shaders with the same tokens after the preprocessor count once.

Two more rules hold for every number, interval and set of this page:

- An entry point of a file counts once, also when the corpus has it with several sets of macros.
- Projects copy files from each other and change them. DirectXTK is in the corpus three times. So
  shaders with the same file name, entry point and stage in more than one project count once.
  Entry points with the name `main` are left out of this rule, because they say too little about
  the shader.

The one with the lowest hash counts: no result has an influence on this choice. The three versions
of DirectXTK are one project in the intervals and in the mean of the projects.

The first rule takes out 99 shaders of FidelityFX, which are there with and without 16-bit types,
and 33 shaders of Urho3D for Direct3D 9. The second one takes out 487 shaders of "HLSL that DXC
accepts" and 2 of Direct3D 9. They do not change every rate the same way. In "HLSL that DXC accepts"
the first rule raises all adapted rates by 0.7 to 1.4 points. The second one lowers wgslift by 2.6
points, DXC + Tint by 4.3, DXC + naga by 1.3, the two of glslang by 6.3 and 4.1, CrossTL by 6.7 and
OneShader by 0.8, and it raises the two of Slang by 0.8 and 0.9. Without both rules wgslift has 86.3
% and DXC + Tint 76.7 %. In Direct3D 9 glslang + Tint goes from 31.1 to 23.6 %, and wgslift stays at
100 %. `coverage.csv` has every shader, also the repeats, so all of this can be counted again.

The parts of the corpus are never added up into one number:

- HLSL that the pinned DXC accepts as HLSL 2021 or 2018. This choice favors the pipelines with DXC.
- Shaders of model 4 and 5 that only FXC accepts. Most of them are effect files of Direct3D 10, a
  syntax that the documentation of Slang and glslang does not name. DXC is almost at zero by the
  choice of this group.
- Shaders of Direct3D 9.

Ten projects expect macros from their build. They are in `corpus/sources.toml` and, for Wicked
Engine, in `bench/tools.toml`. The shaders of three of these projects also need files that only the
build or the engine makes. We wrote them in `corpus/stubs`. The macros and the files are a
reconstruction: we changed them until FXC or DXC accepted the shaders, which favors DXC a little.
Every pipeline gets the same ones.

### Flags

[`bench/tools.toml`](../bench/tools.toml) has every flag. The flags were chosen on the development
part. To be fair to the others:

- Slang gets macros for types that it does not have, such as `sampler`. glslang gets one for
  `select` and, in its last step, for `float32_t` and the like. That step also uses `-Os`.
- For Tint, Slang also gets the names of Vulkan for the vertex and the instance number, and it makes
  the SPIR-V through GLSL in its last step. This way always has the std140 and std430 layout, also
  with the flag for the Direct3D layout, so such a shader can need other bytes in its buffers. Tint
  rejects much of what Slang writes without these steps.
- Slang gets the switch of FidelityFX that takes out the ambiguous calls of `asfloat16`.
- Tint may read SPIR-V that samples in non-uniform control flow. "Edited" turns this check off for
  every pipeline.
- naga keeps the coordinates as they are. By default it flips y in vertex shaders.
- Every pipeline gets column-major matrices, and all but CrossTL the same offsets for each kind of
  resource. A resource without a `register` gets its number from the compiler, and they choose
  different ones.
- OneShader has no flag for the offsets, and without them `t0` and `s0` are the same binding. So
  macros change the number in each `register`, in its first step too. Without any macro its first
  step translates 23.4 %. The second step also makes `RootSignature` empty, because OneShader does
  not read these strings. The third one takes out every `register`, and then a host has to use the
  numbers that OneShader chooses.
- OneShader always has the buffer layout of Vulkan. CrossTL has no flag for a layout or a binding:
  constant buffers have the layout of Direct3D, and structured buffers have std430, where a `float3`
  takes 16 bytes.
- CrossTL reads `float16_t` in a structured buffer as `f32` and drops the width of a bit field, both
  without a message. Such a shader still counts as valid.
- CrossTL and OneShader get no format for a storage texture without one. The flag of OneShader sets one
  format for all, which is wrong for most of them, and it takes one with another number of components
  without a message. [Storage textures](#storage-textures) has the rates with a format for each type.
- `-fvk-use-dx-layout` also changes the WGSL of Slang, although its help names only GLSL and SPIR-V. But
  naga and Tint reject the result in our two cases about packing, so Slang does not get this flag for
  WGSL.
- CrossTL takes `SV_VertexID` only with a project file for each shader, so we left that out.
- Slang ignores `#pragma pack_matrix(row_major)` and says so in a warning. In 2 of its counted
  shaders, and in 11 of Slang (SPIR-V) + Tint, the WGSL therefore reads a matrix in the wrong order.
  They still count as valid, although they are wrong. The flag `-matrix-layout-row-major` gives them
  the right order.
- The counter of a buffer has no register. wgslift gets an offset for it. DXC and glslang choose a
  free number. Slang takes the next register, which can be the place of another buffer, and has no
  flag to change that. No shader of the development part fails because of it. CrossTL and OneShader
  refuse an `AppendStructuredBuffer`.

A second check of ours, with its own scripts, tried other documented flags on shaders that failed:

| pipeline | failed shaders that were tried | passed with other flags |
| --- | --- | ---: |
| Slang | a random sample of 100 | 0 |
| Slang | the 99 with the message about `asfloat16` | 15 |
| Slang (SPIR-V) + Tint | the 218 whose storage texture has no format for Tint | 186 |
| Slang (SPIR-V) + Tint | the 91 whose vertex or instance number Tint rejects | 85 |
| Slang (SPIR-V) + Tint | the 99 with the message about `asfloat16` | 26 |
| Slang (SPIR-V) + Tint | a random sample of 120 others | 4 |
| glslang + Tint | all 1091 | 81 |
| glslang + naga | a random sample of 400 | 23 |
| DXC + Tint | a random sample of 150 | 1 |
| DXC + naga | a random sample of 150 | 1 |
| OneShader | the 269 of a random sample of 400 that fail in its first step | 48 |
| OneShader | the 221 of them that fail in every step, with `rgba16f` for every storage texture | 11 |
| CrossTL | the 169 of a random sample of 240 that fail, with a project file for `SV_VertexID` | 4 |
| OneShader | the 223 whose error names a missing format, with a format for each type written into the HLSL | 188 |
| DXC + Tint | the 61 whose error names a missing format, the same way | 52 |
| DXC + naga | the 65 whose error names a missing format, the same way | 60 |

The pipelines of Slang and glslang have these flags now, and OneShader has the ones for the 48, so
the tables above count these shaders. We did not change the flags of DXC: 1 of 150 is about 0.2
points. We did not take the two after it either, for the reasons above, and the last three change the
HLSL.

A process has 30 seconds. A timeout counts as a failure.

### Times

<!-- bench:times -->
- Date 2026-12-23, seed 1. Power plan High performance, graphics card NVIDIA GeForce RTX 4070 Ti SUPER 32.0.16.1088, AMD Radeon(TM) Graphics 32.0.13018.6, normal priority.
- In a warm process: 5 rounds that do not count, then 10. Many threads: 5 rounds. Programs: 50 starts. File to file: 8 rounds.
- The largest part of the processor time that other programs used during a round: warm process 2.8 %, many threads 6.7 %, start 4.1 %, file to file 4.4 %.
<!-- /bench:times -->

- The order of all pairs of compiler and shader is new and random in every round. The seed decides
  it, and a second window has another one.
- The programs run at normal priority.
- The runner waits until other programs use less than 5 % of the processors for a second. When they
  use more than 10 % during a round, the whole round is thrown away and measured again. No time has
  an influence on this. At first the second limit was 5 % too. But Windows and the virus scanner work
  for each new process of the run, and that counts as the work of others, so the run stopped in the
  table "from file to file". With 8 threads others can use more than 5 % too, most often while
  wgslift runs, so the old limit kept only its quieter rounds. This page has no time of that run.
- The time of a shader is the median of its rounds. Ratios are geometric means over the shaders.
- No sample is removed as an outlier. The tables show how many are far from the median.
- One sample of the table with threads takes at least a second: the set runs as often as this needs.

### Result files

`report` makes every table from the files of a run. `coverage.csv` has one line for each shader:
which validators accept the strict, the adapted and the edited result of each pipeline. `counted_in`
names the parts of the corpus in which the shader counts. `speed.csv` has the median of each window
for each program and shader. The files of the run on this page are in `bench/data/`,
without the raw rows, which `report` needs.

| table | how it is made |
| --- | --- |
| coverage, by project, without | accepted shaders divided by all shaders that count |
| what happens, which step helps | the first step that both validators accept, else the best result of any step |
| warm process, file to file | median over the rounds for each shader, then the quantiles over the shaders |
| time compared with wgslift | ratio of the medians for each shader, then the geometric mean of each quarter |
| many threads | shaders divided by the time of a round, then the median of the rounds |
| start of a program | quantiles over all starts |
| making a pipeline object | median over the rounds for each shader, then the median over the shaders |
| time on the graphics card | quantiles over all passes |
| size of the output | bytes without `\r`, for each shader; the ratio is a geometric mean |
| files and memory | the files in `tools.toml`, and the largest working set of each process |

## Limits

- The validators decide what counts. A newer version can decide differently.
- A validator is not a WebGPU implementation. See [storage textures](#storage-textures) for an
  example. "Valid" does not mean that somebody made a pipeline object from the WGSL. That was done
  only for the compute shaders of [making a pipeline object](#making-a-pipeline-object).
- 22 of the shaders of "HLSL that DXC accepts" that wgslift translates read or write a typed buffer
  (`Buffer<T>` or `RWBuffer<T>`). wgslift makes a storage buffer from it, with 32 bits for each
  component, and gives a warning. A host has to convert data of another format. No other pipeline
  translates these shaders.
- 37 of the shaders of that group that wgslift translates are compiled with 16-bit types turned on.
  11 of them use such a type. It has 32 bits in the WGSL of wgslift, which gives a warning.
- The shaders of `gpu-sorting` are compiled without the macros for its keys, payload and order, for
  every pipeline. So the code that depends on these macros is missing in them.
- glslang says that it is no validator of HLSL. It can accept a shader and mean something else.
- The time to translate does not show the quality of the output. The speed on a graphics card is
  compared for three shaders on one card only.
- The timed shaders are smaller than the ones of the corpus, and many come from one project.
- A new process starts slower with a virus scanner. The one of Windows was on. The time to load a
  library comes from one process only, with the file in the cache of the system.
- Slang was measured through its older functions for compile requests, not through sessions.

## Run it again

[`bench/README.md`](../bench/README.md) has the commands. A mistake in the setup of another program
is a bug of this benchmark: please open an issue.
