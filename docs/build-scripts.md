# Build scripts

- [Cargo](#cargo)
- [CMake](#cmake)
- [C++](#c)
- [C#](#c-1)
- [Other build systems](#other-build-systems), and [Node and Vite](#node-and-vite)

## Cargo

A `build.rs` can translate the shaders of a crate, so the program holds only WGSL and does not
depend on wgslift:

<!-- unchecked: the example has the crate as a path -->
```toml
[build-dependencies]
wgslift = "0.3"
```

[`examples/build-script`](../examples/build-script/build.rs) translates every `.hlsl` file in a
folder, with includes. An error in a shader stops the build and shows its place:

<!-- from: examples/build-script/build.rs -->
```rust
fn translate(path: &Path, includes: &mut Folder, out: &Path) {
    let options = Options {
        includes: Some(includes),
        ..Default::default()
    };
    let source = fs::read_to_string(path).unwrap();
    match wgslift::translate(&path.display().to_string(), &source, options) {
        Ok(output) => {
            for warning in &output.diagnostics {
                println!("cargo::warning={}", warning.display(&output.files));
            }
            // The bindings become constants, such as `IMAGE`.
            let mut constants = String::new();
            for binding in &output.reflection.bindings {
                let (name, number) = (binding.name.to_uppercase(), binding.binding);
                writeln!(constants, "pub const {name}: u32 = {number};").unwrap();
            }
            let name = Path::new(path.file_stem().unwrap());
            fs::write(out.join(name.with_extension("wgsl")), output.wgsl).unwrap();
            fs::write(out.join(name.with_extension("rs")), constants).unwrap();
        }
        Err(failed) => {
            for problem in &failed.diagnostics {
                println!("cargo::error={}", problem.display(&failed.files));
            }
        }
    }
}
```

The program includes the result:

<!-- from: examples/build-script/src/main.rs -->
```rust
mod grain {
    pub const WGSL: &str = include_str!(concat!(env!("OUT_DIR"), "/grain.wgsl"));
    include!(concat!(env!("OUT_DIR"), "/grain.rs"));
}
```

## CMake

[Install the command](cli.md). This function is all that a project needs
([`examples/cmake`](../examples/cmake/CMakeLists.txt)):

<!-- from: examples/cmake/CMakeLists.txt -->
```cmake
find_program(WGSLIFT wgslift REQUIRED)

# Translates one entry point of an HLSL file to <name>.wgsl and <name>.json. More arguments,
# such as -D or --group, go to the command. A change of an included file starts it again.
function(add_shader name source entry)
  set(output "${CMAKE_CURRENT_BINARY_DIR}/${name}")
  cmake_path(ABSOLUTE_PATH source)
  add_custom_command(
    OUTPUT "${output}.wgsl" "${output}.json"
    COMMAND "${WGSLIFT}" "${source}" --entry ${entry} --bindings registers --deny-warnings
            ${ARGN} -o "${output}.wgsl" --reflect "${output}.json" --depfile "${output}.d"
    MAIN_DEPENDENCY "${source}"
    DEPFILE "${output}.d"
    VERBATIM)
endfunction()

add_shader(sharpen_vs shaders/sharpen.hlsl vs)
add_shader(sharpen_ps shaders/sharpen.hlsl ps)
add_shader(sharpen_wide_ps shaders/sharpen.hlsl ps -D RADIUS=2)
add_custom_target(shaders ALL DEPENDS sharpen_vs.wgsl sharpen_ps.wgsl sharpen_wide_ps.wgsl)
```

`DEPFILE` works with the Ninja, Makefile, Visual Studio and Xcode generators from CMake 3.21.

`--deny-warnings` stops the build at a warning. The functions and types of a shared header warn
only when the entry point reaches them. The preprocessor always warns, for example about a macro
that gets a second body.

## C++

There is no C or C++ library. A program that needs to translate at run time, such as an editor,
starts the command and reads its JSON.
[`examples/cpp`](../examples/cpp/main.cpp) does this with
[nlohmann/json](https://github.com/nlohmann/json), and prints what a bind group layout needs:

<!-- from: examples/cpp/main.cpp -->
```cpp
const json reflection = json::parse(std::ifstream("shader.json"));
if (reflection.at("version") != 1) {
    std::cerr << "this program reads version 1 of the reflection\n";
    return 1;
}
std::cout << reflection.at("stage").get<std::string>() << " shader "
          << reflection.at("entryPoint").get<std::string>() << '\n';
for (const json& binding : reflection.at("bindings"))
    std::cout << "@group(" << binding.at("group") << ") @binding(" << binding.at("binding")
              << ") " << binding.at("name").get<std::string>() << ": "
              << describe(binding.at("kind")) << '\n';
```

Messages come as one JSON object for each line, with `--diagnostics json`:

<!-- from: examples/cpp/main.cpp -->
```cpp
std::cerr << message.at("file").get<std::string>() << ':' << message.at("line")
          << ':' << message.at("column") << ": ";
```

The example starts the command with `std::system` and quotes the path of the shader. Do not give
it a file name from somebody you do not trust: use the process functions of your system or
engine, which take a list of arguments.

## C#

[`examples/csharp`](../examples/csharp/Program.cs) needs no package. The records name the parts of
the JSON that the program reads:

<!-- from: examples/csharp/Program.cs -->
```csharp
record Reflection(int Version, string Stage, string EntryPoint, Binding[] Bindings);

record Binding(string Name, int Group, [property: JsonPropertyName("binding")] int Number, Kind Kind);

// The other fields depend on `Type`.
record Kind(string Type, Member[]? Members);

record Member(string Name, int Offset, Layout Layout);

record Layout(int Size);
```

`ProcessStartInfo.ArgumentList` passes each argument as it is, so no quoting is needed.

## Other build systems

- **Dependencies.** `--depfile` writes a rule in the format of `gcc -M`, which make and Ninja read.
- **Many files.** One call with `--out-dir` and several inputs is one process.
- **Failure.** Every [exit code](cli.md#exit-codes) other than 0 is a failure.
- **Names.** [The JSON](reflection.md#the-json) has a version and the words of WebGPU.

### Node and Vite

A script in `package.json` translates the shaders before the build:

<!-- unchecked: the tests have no Vite -->
```json
"scripts": {
  "shaders": "wgslift shaders/water.hlsl shaders/sky.hlsl --all-entries --bindings registers --out-dir src/shaders",
  "build": "npm run shaders && vite build"
}
```

Name each file: npm runs a script with `cmd` on Windows, which does not expand `shaders/*.hlsl`.

The page imports the results, and `?raw` gives the text of a file:

<!-- unchecked: the tests have no Vite -->
```js
import wgsl from "./shaders/water.ps.wgsl?raw";
import reflection from "./shaders/water.ps.json";
```

`--bindings registers` helps when the HLSL gives each resource its own register. If it does not,
see [Every entry point](cli.md#every-entry-point).
