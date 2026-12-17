# whisper-rs-sys applies an MSVC option to all Windows builds. MinGW already
# reads UTF-8. Remove this option before CMake probes the C++ compiler.
if(CMAKE_CXX_FLAGS MATCHES "/utf-8")
  string(REPLACE "/utf-8" "" flags "${CMAKE_CXX_FLAGS}")
  set(CMAKE_CXX_FLAGS "${flags}" CACHE STRING "C++ flags" FORCE)
endif()

# ggml clears the archive prefix on Windows. Rust's GNU linker expects
# libggml*.a, so restore the prefix on the targets once ggml has defined them.
if(CMAKE_CURRENT_SOURCE_DIR MATCHES "/ggml$")
  cmake_language(DEFER CALL set_target_properties ggml ggml-base ggml-cpu PROPERTIES PREFIX "lib")
endif()
