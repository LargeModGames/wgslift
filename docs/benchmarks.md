# Benchmarks

This page compares wgslift with other ways to turn HLSL into WGSL: which shaders each one
translates, how long it takes, and whether the result computes the same values. The program that
measures is [`bench/`](../bench/README.md). It writes the tables and the charts of this page from
its result files.

Read this first:

- wgslift is written for this one task. Slang is a language of its own that accepts most HLSL.
  DXC and glslang make SPIR-V for Vulkan, and Tint or naga then turns that into WGSL.
- The HLSL front end of glslang is deprecated since April 2026.
- wgslift was improved with the development part of the corpus. Its rate there is a training
  score. The held-out part is the fair number for coverage.
- A shader counts when naga and Tint accept the WGSL. That does not prove that the WGSL is right.
  See [execution](#execution).

## Programs and machine

<!-- bench:run -->
Not run yet.
<!-- /bench:run -->

"Not run" means that the program was not installed when this run was made. It says nothing about
the program.

## Coverage

### Held-out part

These projects were not used to improve wgslift or to choose the flags of any program. The run
prints totals only, so that it stays usable.

<!-- bench:holdout -->
Not run yet.
<!-- /bench:holdout -->

### Development part

![Share of the shaders that naga and Tint accept, for each pipeline](../bench/charts/coverage.svg)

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
  needs it.
- The numbers in brackets are a 95 % interval. It comes from drawing whole projects again, because
  the shaders of one project are alike. It is missing when all projects have the same rate.
- The last two columns are for the adapted flags. In the mean of the projects each project counts
  the same. In the mean of the entry points all macro variants of one entry point count once.
- "Out of its scope" means that the documentation of the program does not claim such shaders. Slang
  has generics in place of the templates of HLSL 2021. glslang lists the textures of Direct3D 9 and
  most of shader model 6 as not implemented.

### What happens to the shaders

This table and the next ones are for the shaders that DXC accepts.

![Outcomes for each pipeline](../bench/charts/outcomes.svg)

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

The layout is a property of the flags. A shader that needs another step than the Direct3D layout can
need other bytes in its buffers.

### By project

The adapted rate in percent.

<!-- bench:projects -->
Not run yet.
<!-- /bench:projects -->

## Speed

Only shaders that every compared compiler translates with its strict flags are timed. The easy
shaders are over-represented in such a set, so its size is printed.

<!-- bench:common -->
Not run yet.
<!-- /bench:common -->

The three measurements below answer different questions. Do not subtract one from another.

### In a warm process

One call reads the HLSL file and gives the output in memory. The compiler is loaded and has run
before. Tint and glslang are missing here, because their programs have no stable library. DXC to
SPIR-V is only half of a pipeline. DXC optimizes the SPIR-V. wgslift does not optimize.

![Shaders done within a time](../bench/charts/process.svg)

<!-- bench:process -->
Not run yet.
<!-- /bench:process -->

Many threads, each with its own compiler:

<!-- bench:batch -->
Not run yet.
<!-- /bench:batch -->

### Start of a program

One new process for the smallest pixel shader. The files are in the cache of the system.

![Start of each program](../bench/charts/start.svg)

<!-- bench:start -->
Not run yet.
<!-- /bench:start -->

### From file to file

New processes for every shader: all programs of the pipeline, one after the other. For small
shaders this shows mostly the start of the programs.

![Time from file to file](../bench/charts/pipeline.svg)

<!-- bench:pipeline -->
Not run yet.
<!-- /bench:pipeline -->

## Execution

Each case is a small shader for one documented rule of HLSL. It runs as HLSL in Direct3D 11 and 12,
which have to agree, and as the WGSL of each pipeline in wgpu, with the same inputs. The buffers are
bound by their numbers.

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
A shader is in the benchmark when FXC or DXC accepts it. Shaders with the same tokens after the
preprocessor count once. The parts of the corpus are never added up into one number:

- HLSL that the pinned DXC accepts as HLSL 2021 or 2018. This choice favors the pipelines with DXC.
- Shaders of model 4 and 5 that only FXC accepts. Most of them are effect files of Direct3D 10, a
  syntax that the documentation of Slang and glslang does not name. DXC is at zero by the choice of
  this group.
- Shaders of Direct3D 9.

One project expects macros from its build. They are in `bench/tools.toml`, and every pipeline gets
them.

### Flags

[`bench/tools.toml`](../bench/tools.toml) has every flag. The flags were chosen on the development
part. To be fair to the others:

- Slang gets macros for types that it does not have, such as `sampler`, glslang one for `select`.
- Tint may read SPIR-V that samples in non-uniform control flow. WGSL has the same rule for text,
  and "edited" turns it off for every pipeline.
- naga keeps the coordinates as they are. By default it flips y in vertex shaders.
- Every pipeline gets the same bindings and column-major matrices.

A process has 30 seconds. A timeout counts as a failure.

### Times

- The order of all pairs of compiler and shader is new and random in every round, with a fixed seed.
- In a warm process: 5 rounds that do not count, then 30. Programs: 100 starts. File to file: 20
  rounds.
- The runner waits until other programs use less than 5 % of the processors, and stops when that
  does not happen.
- The time of a shader is the median of its rounds. Ratios are geometric means over the shaders.
- No sample is removed as an outlier. The table shows how many are far from the median.

## Limits

- The validators decide what counts. A newer version can decide differently.
- wgslift turns off the uniformity checks in its own output where HLSL allows more than WGSL. Others
  leave the checks on, and lose such shaders in "strict" and "adapted" but not in "edited".
- glslang says that it is no validator of HLSL. It can accept a shader and mean something else.
- The time does not show the quality of the output. The size and the speed of the shaders on a
  graphics card are not compared.
- "In a warm process" compares different amounts of work: wgslift, Slang and DXC with naga write
  WGSL, DXC alone writes SPIR-V.

## Run it again

[`bench/README.md`](../bench/README.md) has the commands. A mistake in the setup of another program
is a bug of this benchmark: please open an issue.
