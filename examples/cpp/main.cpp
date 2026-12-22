// Translates an HLSL file while the program runs, and prints what the bind group layout
// needs, or the errors: layout <file.hlsl> [entry point]
#include <cstdlib>
#include <fstream>
#include <iostream>
#include <string>

#include <nlohmann/json.hpp>

using nlohmann::json;

// The part of WGPUBindGroupLayoutEntry that `kind` sets.
std::string describe(const json& kind) {
    const std::string type = kind.at("type");
    if (type == "uniform-buffer")
        return "uniform buffer, " + std::to_string(kind.at("size").get<int>()) + " bytes";
    if (type == "storage-buffer")
        return kind.at("writable") ? "storage buffer" : "read-only storage buffer";
    if (type == "texture")
        return kind.at("dimension").get<std::string>() + " texture, "
             + kind.at("sampleType").get<std::string>();
    if (type == "storage-texture")
        return kind.at("format").get<std::string>() + " storage texture, "
             + kind.at("access").get<std::string>();
    if (type == "sampler")
        return kind.at("comparison") ? "comparison sampler" : "filtering sampler";
    return type;
}

int main(int argc, char** argv) {
    if (argc < 2) {
        std::cerr << "usage: layout <file.hlsl> [entry point]\n";
        return 2;
    }
    std::string command = "wgslift -o shader.wgsl --reflect shader.json --diagnostics json";
    if (argc > 2) command += std::string(" --entry ") + argv[2];
    command += std::string(" \"") + argv[1] + "\" 2> messages.txt";
    const int failed = std::system(command.c_str());

    // One JSON object for each line.
    std::ifstream messages("messages.txt");
    for (std::string line; std::getline(messages, line);) {
        const json message = json::parse(line, nullptr, false);
        if (message.is_discarded()) {
            std::cerr << line << '\n';  // From the shell: wgslift is not on the PATH.
            continue;
        }
        if (!message.at("file").is_null())
            std::cerr << message.at("file").get<std::string>() << ':' << message.at("line")
                      << ':' << message.at("column") << ": ";
        std::cerr << message.at("severity").get<std::string>() << ": "
                  << message.at("message").get<std::string>() << '\n';
    }
    if (failed) return 1;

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
}
