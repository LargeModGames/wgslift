# Engine integration

How to translate HLSL while an engine runs, or in its asset pipeline. The library is for Rust. An
engine in another language starts the command and reads its JSON:
[build scripts](build-scripts.md#c) shows this for C++ and C#. The code on this page is from
[`examples/permutations.rs`](../crates/wgslift/examples/permutations.rs), which CI runs.
The [demos](../demos/README.md) have a larger renderer with hot reload.

- [Includes](#includes)
- [Entry points and permutations](#entry-points-and-permutations)
- [Bind groups that several shaders share](#bind-groups-that-several-shaders-share)
- [Cache](#cache)
- [Hot reload](#hot-reload)
- [Shaders of users](#shaders-of-users)
- [Threads and the stack](#threads-and-the-stack)

## Includes

wgslift does not read files. You give it an `IncludeResolver`, which can read a folder, an
archive or a map in memory. It returns the text and a name. The name appears in messages and in
`Output::files`, and comes back as `includer` for the includes in that file.

<!-- from: crates/wgslift/examples/permutations.rs -->
```rust
/// Finds `"file"` next to the file that includes it, and `<file>` in a folder of the engine.
struct Includes {
    engine: PathBuf,
}

impl IncludeResolver for Includes {
    fn resolve(
        &mut self,
        path: &str,
        angled: bool,
        includer: &str,
    ) -> Result<(String, String), String> {
        let file = match angled {
            true => self.engine.join(path),
            false => Path::new(includer).with_file_name(path),
        };
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{path}: {e}"))?;
        // The name comes back as `includer`, and in the messages.
        Ok((file.to_string_lossy().into_owned(), text))
    }
}
```

When the files come later, as in an asset server or a browser, let the resolver note the name
that is missing and return an error. Load that file and start again. The
[Bevy example](../examples/bevy/src/hlsl.rs) does this.

## Entry points and permutations

One call translates one entry point with one set of macros. `entry_points` lists the ones in a
file that say what they are, through `[shader("...")]`, `[numthreads]` or an output such as
`SV_Target`. Give it the same options as the translation:

<!-- from: crates/wgslift/examples/permutations.rs -->
```rust
let entries = wgslift::entry_points(&name, &text, &mut options)?;
assert!(!entries.is_empty(), "{name} has no entry point");
let mut outputs = Vec::new();
for entry in entries {
    let options = Options {
        stage: entry.stage,
        entry_point: entry.name,
        defines: defines.clone(),
        includes: Some(&mut *includes),
        ..Default::default()
    };
    outputs.push(wgslift::translate(&name, &text, options)?);
}
```

wgslift does not print the `override` constants of WGSL. A `[[vk::constant_id]]` gives a
warning: without `static` the variable is a uniform, with `static` it keeps its value. Use a
macro where the host has to choose a constant.

## Bind groups that several shaders share

With `Bindings::Packed` the numbers change when a shader uses one more texture. For a layout that
all permutations share, use `Bindings::Registers`: a `register(t3)` has the same number in every
stage and every permutation. For an existing layout, `Bindings::Custom` takes a function from a
`Binding` to its group and number.

`Options::group` moves all groups, for example when the groups 0 to 2 belong to the engine.

**Two stages.** In Direct3D 11 each stage has its own `b0`, `t0` and `s0`. In WebGPU a vertex and a
pixel shader that name `register(b0)` for two buffers get one place for both. Give the pixel shader
another group: `Options::group`, or `--group 1`.

**One layout from several reflections.** A reflection has only the resources that its shader uses,
so take all entries of all reflections. When two of them have the same place:

- The largest `size` wins, `float` wins over `unfilterable-float`, and `non-filtering` wins over
  `filtering`.
- When one `sampleType` is `depth` and the other is not, give the two shaders different bindings.
  Chrome 159 and wgpu 31 accept no entry that fits both.

A resource without a `register` can move from one permutation to the next. This includes a uniform
buffer that was a `[[vk::push_constant]]`: add a `register(b4)` to keep its place.

## Cache

The output depends on the version of wgslift, the text of the source and its includes, and the
`Options`. Hash all of them for the key, and store the WGSL with the reflection, which has
`Serialize` with the feature `serde`. The order of the output is the same in each run.

## Hot reload

`Output::files` and `Failed::files` hold every file that was read, also after an error:

<!-- from: crates/wgslift/examples/permutations.rs -->
```rust
/// The names of the files that were read. `SourceFiles` also has the text of each macro of
/// the host, with a name in angle brackets.
fn watched(files: &SourceFiles) -> impl Iterator<Item = &str> {
    let names = files.iter().map(|file| file.name.as_str());
    names.filter(|name| !name.starts_with('<'))
}
```

Keep the old pipeline until the new one is ready. `Failed` prints all messages with their places
through `Display`, and `Diagnostic::render` adds the line of the source. `Diagnostic::unsupported`
tells HLSL that has no translation from a mistake in the shader.

## Shaders of users

wgslift returns an error for bad input and does not run any of it. The parser limits the depth of
nesting, the size of macro expansions, and the number of includes. The time and the memory still
grow with the source, so limit its length, and set a time limit where a user can start many
translations.

On the GPU, a loop can run until the driver resets the device. `Options::loop_limit` gives each
invocation a budget for all its loops, and a second one of the same size for the loops that hold
a barrier. Keep `bounds_checks` on: they give reads out of bounds a
fixed result. WebGPU itself keeps a shader away from the memory of others.

The [fuzz targets](../fuzz) run the parser and the translator on random input each week.

## Threads and the stack

`translate` has no global state, so call it from as many threads as you like. Each call is
independent. For a file with many permutations, give each one to a thread pool. `Options` holds the
include resolver, which need not be `Send`: send the source, the macros and the names, and make the
options in the thread.

Deep expressions need stack. The command runs in a thread with 64 MB. When you translate the
shaders of others on a thread with a small stack, start one with more:
`std::thread::Builder::new().stack_size(...)`.
