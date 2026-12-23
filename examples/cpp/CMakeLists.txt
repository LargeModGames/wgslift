cmake_minimum_required(VERSION 3.24)
project(wgslift_from_cpp LANGUAGES CXX)

include(FetchContent)
FetchContent_Declare(json
  URL https://github.com/nlohmann/json/releases/download/v3.12.0/json.tar.xz
  URL_HASH SHA256=42f6e95cad6ec532fd372391373363b62a14af6d771056dbfc86160e6dfff7aa)
FetchContent_MakeAvailable(json)

add_executable(layout main.cpp)
target_compile_features(layout PRIVATE cxx_std_17)
target_link_libraries(layout PRIVATE nlohmann_json::nlohmann_json)
