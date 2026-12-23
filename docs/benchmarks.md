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
Not run yet.
<!-- /bench:run -->

"Not run" means that the program was not installed when this run was made. It says nothing about
the program.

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
Not run yet.
<!-- /bench:holdout -->

### Development part

<!-- bench:coverage -->
Not run yet.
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

CrossTL translates every entry point of a file. In 16 of its files the asked one is only a plain
function, so they do not count, although the WGSL is valid.

### What happens to the shaders

This table and the next ones are for the shaders that DXC accepts.

<!-- bench:outcomes -->
Not run yet.
<!-- /bench:outcomes -->

"Refused" is an error message of the first program, and "refused by the reader" one of Tint or naga
when it reads the SPIR-V. Many refusals are correct: WebGPU has no counterpart for some features,
for example a vertex shader without a position.

### Which step helps

<!-- bench:steps -->
Not run yet.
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
Not run yet.
<!-- /bench:projects -->

43 of these shaders are valid only by another way than wgslift. 27 of them are vertex shaders
without a position, which feed a hull or geometry shader. wgslift refuses them, because WebGPU has
no such stages. Tint adds a position of zeros, so the WGSL is valid but draws nothing. Two others
only read an `RWStructuredBuffer` in a vertex shader. OneShader declares it as read-only, which is
right, and wgslift refuses it. 62 shaders are valid only with wgslift.

One project and one kind of file decide much of the differences:

<!-- bench:without -->
Not run yet.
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
| a storage texture without a format | 223 |
| a missing sign after a declaration, most of them in the DirectX SDK | 192 |
| a semantic that it does not take for the input of a vertex shader | 164 |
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
Not run yet.
<!-- /bench:checks -->

### Storage textures

In WebGPU a shader can read and write the same storage texture only in the formats `r32float`,
`r32sint` and `r32uint`. The feature `texture-formats-tier2` adds more formats, and some, such as
`rg32float`, are never possible. A browser makes no pipeline from such a shader without the feature,
but naga and Tint accept it here, so it is valid in the tables above. This table shows what the
formats of the used storage textures need in the adapted WGSL. It does not check limits: up to 12
shaders of a pipeline use more than 4 storage textures, the default limit of WebGPU.

<!-- bench:storage -->
Not run yet.
<!-- /bench:storage -->

More formats are possible for a texture that a shader only writes. wgslift declares it as `write`.
The pipelines with Slang, DXC and glslang declare every storage texture as `read_write`. It is a
small defect: we changed this word where the shader only writes, and then 89 to 95 % of their
shaders that need more than core WebGPU did not need it any more, and both validators still accepted
them. CrossTL and OneShader refuse a storage texture without a format, so almost none of their
shaders has one.

## Speed

Only shaders that every compared compiler translates with its strict flags are timed. The easy
shaders are over-represented in such a set, so its size is printed. These sets are a part of "HLSL
that DXC accepts".

CrossTL and OneShader came last, and every pipeline makes the common set smaller. So we wrote a rule
before we knew their rates: they are in the common sets when all pipelines still share 20 shaders of
each stage. They share exactly 20 compute shaders, so they are in. The set has fewer and easier
shaders because of that.

<!-- bench:common -->
Not run yet.
<!-- /bench:common -->

The three measurements below answer different questions. Do not subtract one from another. The
programs do not do the same work either:

| table | who does more |
| --- | --- |
| warm process, many threads | DXC optimizes with `-O3`, and it validates its SPIR-V without `-Vd`. DXC + naga validates a second time in naga. Slang reads its command line in each call. wgslift does not optimize and does not validate. "wgslift + naga validation" also reads its WGSL with naga and validates it. |
| start of a program | naga and Tint read the SPIR-V of the shader, the others the HLSL. |
| file to file | naga and DXC validate, wgslift does not. The time between two programs is not counted, which favors the pipelines with two programs a little. |

<!-- bench:windows -->
Not run yet.
<!-- /bench:windows -->

### In a warm process

One call reads the HLSL file and gives the output in memory. The compiler is loaded and has run
before. Tint, glslang, CrossTL and OneShader are missing here, because we ran them only as programs.
DXC to SPIR-V is only half of a pipeline.

The time compared with wgslift, which gets smaller for larger shaders:

<!-- bench:sizes-of-shaders -->
Not run yet.
<!-- /bench:sizes-of-shaders -->

Each shader counts once, with its median time. "p90" is the time below which 90 % of the shaders
are. It is not the time of a slow run of one shader.

<!-- bench:process -->
Not run yet.
<!-- /bench:process -->

Many threads, each with its own compiler:

<!-- bench:batch -->
Not run yet.
<!-- /bench:batch -->

### Start of a program

One new process for the smallest pixel shader. The files are in the cache of the system.

<!-- bench:start -->
Not run yet.
<!-- /bench:start -->

### From file to file

New processes for every shader: all programs of the pipeline, one after the other. For small
shaders this shows mostly the start of the programs. CrossTL has no option for a single entry point
when it writes WGSL, so its time is for the whole file.

<!-- bench:pipeline -->
Not run yet.
<!-- /bench:pipeline -->

### Size of the output

The WGSL of the strict flags as text, for the shaders that every pipeline translates. No program
made it smaller. The bounds checks of wgslift are in its size. Its command line has
`--no-bounds-checks`. The WGSL of CrossTL has every entry point of the file.

<!-- bench:sizes -->
Not run yet.
<!-- /bench:sizes -->

### Files and memory

Only the files that the pipeline needs, not the whole download. Python, the package `gast` and the
.NET runtime are not in the size of CrossTL and OneShader. The memory is the largest of the
processes of a pipeline, for the shaders of "from file to file", with the runtime.

<!-- bench:footprint -->
Not run yet.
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
Not run yet.
<!-- /bench:gpu-create -->

### Time on the graphics card

Three compute shaders of ours from `demos/shaders/compute`, with the same data for every pipeline:
a filter over 1920 x 1080 texels, a product of two matrices with 511 x 512 and 512 x 513 elements,
and a histogram of 64 MiB. The result has to be right before the time counts. The times are the
timestamps of the card around one compute pass, and the pipelines take turns in a random order. Each
pipeline has the first set of its adapted flags that gives a right result. "No result" means that
the compiler fails, that wgpu rejects the WGSL, or that values are wrong. The last two can also be a
defect of wgpu. CrossTL and OneShader fail in the filter, because its storage texture has no format,
and CrossTL fails in the histogram.

The times belong to the WGSL together with wgpu 30.0.2, its own naga 30.0.2 and the shader compiler,
not to the WGSL alone. wgpu takes FXC for Direct3D 12 when it finds no DXC, and the two can give
other times for the same WGSL. So each of them has its own table. None of the three shaders has a
table of constants.

wgslift writes a check for each index into a buffer or a texture, unless `--no-bounds-checks` is
given: as in Direct3D, a read outside of a buffer gives zero, and a write there does nothing. The
WGSL of the other pipelines has no such checks in these three shaders. wgpu adds its own ones to the
code of every pipeline. In the product of matrices the inner loop only reads two buffers, so the
checks cost the most there, and the WGSL of wgslift is the slowest of all. A difference of a few
percent says nothing about other shaders. With Direct3D 12 the clock has steps of 1.024
microseconds.

<!-- bench:gpu-run -->
Not run yet.
<!-- /bench:gpu-run -->

## Execution

Each case is a small shader for one documented rule of HLSL. It runs as HLSL in Direct3D 11 and 12,
which have to agree, and as the WGSL of each pipeline in wgpu, with the same inputs. The buffers are
bound by their numbers, and for CrossTL by their names, because it chooses the numbers itself.

<!-- bench:execute -->
Not run yet.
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
and 33 shaders of Urho3D for Direct3D 9. It is the same rule for every group, but not the same
effect. In "HLSL that DXC accepts" the rates of all pipelines go up, and the one of wgslift the
least. In Direct3D 9 the rate of glslang + Tint goes down the most, and the one of wgslift stays the
same. `coverage.csv` has every shader, also the repeats, so both can be counted again.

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
- CrossTL and OneShader get no format for a storage texture without one. One format for all is wrong
  for most of them, and OneShader takes one with another number of components without a message.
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

The pipelines of Slang and glslang have these flags now, and OneShader has the ones for the 48, so
the tables above count these shaders. We did not change the flags of DXC: 1 of 150 is about 0.2
points. We did not take the last two either, for the reasons above.

A process has 30 seconds. A timeout counts as a failure.

### Times

<!-- bench:times -->
Not run yet.
<!-- /bench:times -->

- The order of all pairs of compiler and shader is new and random in every round. The seed decides
  it, and a second window has another one.
- The programs run at normal priority.
- The runner waits until other programs use less than 5 % of the processors for a second. When they
  use more than 10 % during a round, the whole round is thrown away and measured again. No time has
  an influence on this. At first the second limit was 5 % too. But Windows and the virus scanner work
  for each new process of the run, and that counts as the work of others, so the run stopped in the
  table "from file to file". With 8 threads others can use more than 5 % too, but only while wgslift
  runs, so the old limit kept only its quieter rounds. This page has no time of that run.
- The time of a shader is the median of its rounds. Ratios are geometric means over the shaders.
- No sample is removed as an outlier. The tables show how many are far from the median.
- One sample of the table with threads takes at least a second: the set runs as often as this needs.

### Result files

`report` makes every table from the files of a run. `coverage.csv` has one line for each shader:
which validators accept the strict, the adapted and the edited result of each pipeline. `counted_in`
names the parts of the corpus in which the shader counts. `speed.csv` has the median of each window
for each program and shader. The files of the run on this page are in `bench/data/`.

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
