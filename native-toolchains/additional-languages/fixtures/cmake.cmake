cmake_minimum_required(VERSION 3.20)
project(widget)

set(CMAKE_CXX_STANDARD 17)

function(add_widget name)
  add_library(${name} STATIC widget.cpp)
endfunction()

add_executable(demo main.cpp)
