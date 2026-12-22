cmake_minimum_required(VERSION 3.21)
project(shaders LANGUAGES NONE)

find_program(WGSLIFT wgslift REQUIRED)

# Translates one entry point of an HLSL file to <name>.wgsl and <name>.json. A change of an
# included file starts the command again.
function(add_shader name source entry)
  set(output "${CMAKE_CURRENT_BINARY_DIR}/${name}")
  cmake_path(ABSOLUTE_PATH source)
  add_custom_command(
    OUTPUT "${output}.wgsl" "${output}.json"
    COMMAND "${WGSLIFT}" "${source}" --entry ${entry} --bindings registers --deny-warnings
            -o "${output}.wgsl" --reflect "${output}.json" --depfile "${output}.d"
    MAIN_DEPENDENCY "${source}"
    DEPFILE "${output}.d"
    VERBATIM)
endfunction()

add_shader(sharpen_vs shaders/sharpen.hlsl vs)
add_shader(sharpen_ps shaders/sharpen.hlsl ps)
add_custom_target(shaders ALL DEPENDS sharpen_vs.wgsl sharpen_ps.wgsl)
