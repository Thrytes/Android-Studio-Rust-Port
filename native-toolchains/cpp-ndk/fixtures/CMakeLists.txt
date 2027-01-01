cmake_minimum_required(VERSION 3.22.1)

project(native_app VERSION 1.0 LANGUAGES CXX)

add_library(native-lib
    SHARED
    native.cpp
)

target_compile_features(native-lib PRIVATE cxx_std_17)

target_include_directories(native-lib PRIVATE include)

find_package(prefab REQUIRED)
