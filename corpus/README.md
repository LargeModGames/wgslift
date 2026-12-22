# The HLSL corpus

This tool runs wgslift over the shaders of 48 open-source projects and reports how many of
them it can translate, and what stops the others. It is a crate of its own, outside the
workspace, and it is not published. The repository holds only the manifest `sources.toml`.
The shaders are downloaded and never committed.

## How to run it

```text
cd corpus
cargo run --release -- fetch
cargo run --release -- list
cargo run --release -- eval --reference --json out.json
cargo run --release -- eval --holdout --reference
cargo run --release -- demand --top 100
```

| command | what it does |
| --- | --- |
| `fetch` | Clones each source at its pinned commit: no history, and only the shader files. About 120 MB and 2 minutes. |
| `list` | Counts the entry points of each source and stage. `--files` prints every entry point. |
| `check` | Compiles the shaders with FXC and DXC only, and prints the ones that both reject. Use it after a change to `sources.toml`. |
| `eval` | Translates every shader and prints the tables. `--json <file>` writes every result. |
| `demand` | Counts the HLSL features that the shaders use. |
| `export` | Writes the shaders that FXC or DXC accepts to a folder, as inputs for other compilers: one JSON line for each shader in `shaders.jsonl`, with its file, entry point, macros and include folders. `../bench` reads it. |

`--source <name>` limits a command to one source and can be repeated. `--jobs <n>` sets the
number of threads.

- `WGSLIFT_CORPUS_DIR` is the folder for the downloads and for the cached results of the
  reference compilers. The default is `corpus/cache`, which git ignores.
- `WGSLIFT_MILKDROP_DIR` is a local folder of MilkDrop presets. Without it `eval` leaves the
  presets out. They are not downloaded.
- `--reference` needs `fxc.exe` and `dxc.exe` of a Windows SDK. Without it `eval` uses the
  results that are already in the cache.

## The two sets

The sources with `holdout = true` have 26 % of the shaders. They show whether wgslift got
better for shaders that nobody looked at, so:

- `eval --holdout` prints one row of totals and nothing about a single shader.
- `demand` and the plain `eval` never read them.
- Do not open their files to fix a bug, and do not move a source between the sets.

They were chosen before the first translation, by family: projects that share code are in the
same set. A shader that is in both sets counts only for the development set.

## What the columns mean

A shader is one (file, entry point, stage, defines). Files that are the same after the
preprocessor count once for each entry point.

| column | meaning |
| --- | --- |
| no WebGPU stage | Geometry, hull, domain, mesh, amplification, ray tracing and work graph shaders. |
| invalid source | FXC and DXC both reject the shader. The columns to the right leave it out. |
| eligible | The rest: what a perfect translator could accept. |
| parsed | The parser reads the file and all its includes without an error. |
| checked | The types are correct. Today wgslift reports this and the next step as one. |
| translated | wgslift returns WGSL. |
| naga-valid | naga parses and validates that WGSL. `% valid` is its part of the eligible shaders. |
| unsupported | wgslift returns an error. |
| panic, timeout | wgslift panics, or needs more than 20 seconds. |

The table of blocking diagnostics groups the errors by message, without the names of the
shader. `first` counts the shaders where it is the first error, `any` where it is one of the
errors, and `only` where nothing else is wrong. Only the shaders in `only` translate when the
group is fixed, and only as far as the later steps accept them: the parser stops before the
type check, so a file with a syntax error does not show its unknown types.

## What the numbers do not mean

- naga-valid is not correct. Nothing here runs a shader or compares pixels.
- A percentage is about this corpus. The samples of Microsoft and a few engines have most of
  the entry points, so read the columns per source too.
- Each shader has one set of defines, or the few that a rule in `sources.toml` lists. The
  projects compile many more permutations.
- The defines, the stubs in `stubs/` and the shader models are a reconstruction of each build.
  They were set until FXC or DXC accepted the shaders. About 3 % stay invalid: a file from
  another repository is missing, the shader needs DXC with SPIR-V, or it is an error on purpose.
- Compute shaders count as unsupported while wgslift has no compute stage. Their files are
  parsed.
- Entry points are found by a token scan: `numthreads` and `shader` attributes, `technique`
  blocks, system-value semantics, and file names. A wrong guess is mostly an invalid source.
- `demand` counts only the declarations that an entry point reaches, for vertex, pixel and
  compute shaders. It is a token scan and not a type check: a method that is called on an
  expression has `?` as its type. The preprocessor and effect rows count the main file only.

## Sources

The licence of each source was read in the repository at the pinned commit. MonoGame has the
Ms-PL, a licence with a weak copyleft. All others are permissive.

| source | repository | commit | licence | domain | set |
| --- | --- | --- | --- | --- | --- |
| directx-sdk-d3d9 | [microsoft/DirectX-SDK-Samples](https://github.com/microsoft/DirectX-SDK-Samples) | `07e3eaa10e7d` | MIT | d3d9 | development |
| directx-sdk | [microsoft/DirectX-SDK-Samples](https://github.com/microsoft/DirectX-SDK-Samples) | `07e3eaa10e7d` | MIT | rendering samples | development |
| directx-graphics-samples | [microsoft/DirectX-Graphics-Samples](https://github.com/microsoft/DirectX-Graphics-Samples) | `6cbc15a09be3` | MIT | rendering samples | development |
| miniengine | [microsoft/DirectX-Graphics-Samples](https://github.com/microsoft/DirectX-Graphics-Samples) | `6cbc15a09be3` | MIT | engine | development |
| directxtk | [microsoft/DirectXTK](https://github.com/microsoft/DirectXTK) | `4b9cc47668a2` | MIT | engine | development |
| directxtk12 | [microsoft/DirectXTK12](https://github.com/microsoft/DirectXTK12) | `f8813fad6376` | MIT | engine | development |
| directxtex | [microsoft/DirectXTex](https://github.com/microsoft/DirectXTex) | `95231b6eec2a` | MIT | compute | development |
| xbox-atg-samples | [microsoft/Xbox-ATG-Samples](https://github.com/microsoft/Xbox-ATG-Samples) | `ff629a6e4876` | MIT | rendering samples | development |
| windows-universal-samples | [microsoft/Windows-universal-samples](https://github.com/microsoft/Windows-universal-samples) | `4eb2fcb499c5` | MIT | image processing | development |
| windows-terminal | [microsoft/terminal](https://github.com/microsoft/terminal) | `0d7bbd04b477` | MIT | post-processing | development |
| saschawillems-vulkan | [SaschaWillems/Vulkan](https://github.com/SaschaWillems/Vulkan) | `4415c09b08f3` | MIT | rendering samples | development |
| khronos-vulkan-samples | [KhronosGroup/Vulkan-Samples](https://github.com/KhronosGroup/Vulkan-Samples) | `6a38c1d909a2` | Apache-2.0 | rendering samples | development |
| diligent-samples | [DiligentGraphics/DiligentSamples](https://github.com/DiligentGraphics/DiligentSamples) | `7685796a5d25` | Apache-2.0 | tutorials | development |
| diligent-fx | [DiligentGraphics/DiligentFX](https://github.com/DiligentGraphics/DiligentFX) | `bd72fa919991` | Apache-2.0 | post-processing | development |
| wicked-engine | [turanszkij/WickedEngine](https://github.com/turanszkij/WickedEngine) | `7e4507be2424` | MIT | engine | development |
| ogre | [OGRECave/ogre](https://github.com/OGRECave/ogre) | `3fc5a088b78f` | MIT | engine | held-out |
| monogame | [MonoGame/MonoGame](https://github.com/MonoGame/MonoGame) | `d538d251b5f6` | Ms-PL | d3d9 | held-out |
| donut | [NVIDIA-RTX/Donut](https://github.com/NVIDIA-RTX/Donut) | `6feeeb6614e8` | MIT | engine | development |
| sdl-gpu-examples | [TheSpydog/SDL_gpu_examples](https://github.com/TheSpydog/SDL_gpu_examples) | `c20307e1aa39` | Zlib | tutorials | held-out |
| gpu-sorting | [b0nes164/GPUSorting](https://github.com/b0nes164/GPUSorting) | `09a6081d964b` | MIT | compute | development |
| gpu-prefix-sums | [b0nes164/GPUPrefixSums](https://github.com/b0nes164/GPUPrefixSums) | `98d93a4e9ed2` | MIT | compute | development |
| fidelityfx-sdk | [GPUOpen-LibrariesAndSDKs/FidelityFX-SDK](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK) | `c6efa6bf7f20` | MIT | post-processing | development |
| gpu-particles11 | [GPUOpen-LibrariesAndSDKs/GPUParticles11](https://github.com/GPUOpen-LibrariesAndSDKs/GPUParticles11) | `1f2ef4f0cf20` | MIT | simulation | held-out |
| forward-plus11 | [GPUOpen-LibrariesAndSDKs/ForwardPlus11](https://github.com/GPUOpen-LibrariesAndSDKs/ForwardPlus11) | `055e1c47979a` | MIT | rendering samples | held-out |
| tiled-lighting11 | [GPUOpen-LibrariesAndSDKs/TiledLighting11](https://github.com/GPUOpen-LibrariesAndSDKs/TiledLighting11) | `8ee93c04f28b` | MIT | rendering samples | held-out |
| separable-filter11 | [GPUOpen-LibrariesAndSDKs/SeparableFilter11](https://github.com/GPUOpen-LibrariesAndSDKs/SeparableFilter11) | `820bc4fc8dbb` | MIT | image processing | held-out |
| radeon-rays | [GPUOpen-LibrariesAndSDKs/RadeonRays_SDK](https://github.com/GPUOpen-LibrariesAndSDKs/RadeonRays_SDK) | `c8890b96b1f9` | MIT | compute | held-out |
| tressfx | [GPUOpen-Effects/TressFX](https://github.com/GPUOpen-Effects/TressFX) | `ba0bdacdfb96` | MIT | simulation | development |
| urho3d | [urho3d/Urho3D](https://github.com/urho3d/Urho3D) | `76146c805683` | MIT | d3d9 | development |
| kajiya | [EmbarkStudios/kajiya](https://github.com/EmbarkStudios/kajiya) | `9fdec0f074f9` | MIT OR Apache-2.0 | engine | held-out |
| smaa | [iryoku/smaa](https://github.com/iryoku/smaa) | `71c806a838bd` | MIT | post-processing | development |
| separable-sss | [iryoku/separable-sss](https://github.com/iryoku/separable-sss) | `b2174689ab22` | BSD-2-Clause | post-processing | development |
| gpu-bc6h | [knarkowicz/GPURealTimeBC6H](https://github.com/knarkowicz/GPURealTimeBC6H) | `0416fd30fd85` | MIT | compute | held-out |
| perftest | [sebbbi/perftest](https://github.com/sebbbi/perftest) | `d75b3af867cf` | MIT | compute | held-out |
| xegtao | [GameTechDev/XeGTAO](https://github.com/GameTechDev/XeGTAO) | `a5b1686c7ea3` | MIT | post-processing | held-out |
| assao | [GameTechDev/ASSAO](https://github.com/GameTechDev/ASSAO) | `c21d57a95b43` | MIT | post-processing | held-out |
| cmaa2 | [GameTechDev/CMAA2](https://github.com/GameTechDev/CMAA2) | `071c6b085755` | Apache-2.0 | post-processing | held-out |
| outdoor-light-scattering | [GameTechDev/OutdoorLightScattering](https://github.com/GameTechDev/OutdoorLightScattering) | `3b31b3b8c1aa` | Apache-2.0 | rendering samples | development |
| baking-lab | [TheRealMJP/BakingLab](https://github.com/TheRealMJP/BakingLab) | `c3868af50d72` | MIT | rendering samples | held-out |
| mjp-shadows | [TheRealMJP/Shadows](https://github.com/TheRealMJP/Shadows) | `a83ce99377c7` | MIT | rendering samples | held-out |
| msaa-filter | [TheRealMJP/MSAAFilter](https://github.com/TheRealMJP/MSAAFilter) | `cfc1c19411e2` | MIT | post-processing | held-out |
| deferred-texturing | [TheRealMJP/DeferredTexturing](https://github.com/TheRealMJP/DeferredTexturing) | `20788a8f0f8a` | MIT | rendering samples | held-out |
| d3d12-research | [simco50/D3D12_Research](https://github.com/simco50/D3D12_Research) | `02fead1a99aa` | MIT | engine | held-out |
| adria | [mateeeeeee/Adria](https://github.com/mateeeeeee/Adria) | `8b8b365e1307` | MIT | engine | held-out |
| physx-flow | [NVIDIA-Omniverse/PhysX](https://github.com/NVIDIA-Omniverse/PhysX) | `f87feb8a733d` | BSD-3-Clause | simulation | development |
| adaptive-sharpen | [bacondither/Adaptive-sharpen](https://github.com/bacondither/Adaptive-sharpen) | `0da6654e464c` | BSD-2-Clause | image processing | development |
| nvidia-image-scaling | [NVIDIAGameWorks/NVIDIAImageScaling](https://github.com/NVIDIAGameWorks/NVIDIAImageScaling) | `35e13ba316c9` | MIT | image processing | development |
| capsaicin | [GPUOpen-LibrariesAndSDKs/Capsaicin](https://github.com/GPUOpen-LibrariesAndSDKs/Capsaicin) | `914b91596cd1` | MIT | engine | held-out |
| learning-directx12 | [jpvanoosten/LearningDirectX12](https://github.com/jpvanoosten/LearningDirectX12) | `5afe529c52c7` | MIT | tutorials | held-out |

Left out on purpose: `llvm/offload-test-suite`, SDL_shadercross and LLGL (tests or parts of
other shader translators), SpartanEngine (its licence is not permissive), Whisper (MPL-2.0),
Cgml (LGPL), and FNA (the same effect files as MonoGame).

To add a source, pin a commit, read its licence, decide its set before you translate it, and
run `check --source <name>` until the rejected shaders are really invalid.
