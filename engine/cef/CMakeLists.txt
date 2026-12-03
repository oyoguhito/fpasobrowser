cmake_minimum_required(VERSION 3.21)

# CEF's stock CMake module tests both C and C++ compiler capabilities while it
# configures the generated C++ wrapper.
project(fpasobrowser_cef_host LANGUAGES C CXX)

set(CEF_ROOT "" CACHE PATH "Root of a verified CEF binary distribution")
if(NOT CEF_ROOT)
  message(FATAL_ERROR
    "Set -DCEF_ROOT to the SDK path printed by scripts/prepare-cef-sdk.sh")
endif()

# CEF's current Linux detection recognizes the CMake spelling `arm64`, while
# GNU toolchains on our ARM64 builders commonly report `aarch64`.  Without this
# normalization CEF falls through to its x86_64 flags and adds `-m64`, which
# GCC for AArch64 correctly rejects.  A caller supplied PROJECT_ARCH remains
# authoritative for cross compilation.
if(NOT DEFINED PROJECT_ARCH AND CMAKE_SYSTEM_NAME STREQUAL "Linux" AND
   CMAKE_SYSTEM_PROCESSOR MATCHES "^(aarch64|arm64)$")
  set(PROJECT_ARCH "arm64")
endif()

if(NOT EXISTS "${CEF_ROOT}/include/cef_app.h" OR
   NOT EXISTS "${CEF_ROOT}/libcef_dll/CMakeLists.txt")
  message(FATAL_ERROR
    "CEF_ROOT does not look like a complete CEF binary distribution: ${CEF_ROOT}")
endif()

list(APPEND CMAKE_MODULE_PATH "${CEF_ROOT}/cmake")
find_package(CEF REQUIRED)
include_directories(${CEF_INCLUDE_PATH})

# CEF's Apple distribution is a framework.  Its generated CMake metadata can
# leave the per-configuration library variables empty on newer Apple runners,
# even though the framework binary is present.  Resolve that documented
# framework location explicitly so ADD_LOGICAL_TARGET receives real Debug and
# Release locations on both Intel and Apple Silicon machines.
if(APPLE)
  set(CEF_MACOS_FRAMEWORK_BINARY
    "${CEF_ROOT}/Release/Chromium Embedded Framework.framework/Chromium Embedded Framework")
  if(NOT EXISTS "${CEF_MACOS_FRAMEWORK_BINARY}")
    message(FATAL_ERROR
      "CEF macOS framework binary is missing: ${CEF_MACOS_FRAMEWORK_BINARY}")
  endif()
  set(CEF_LIB_DEBUG "${CEF_MACOS_FRAMEWORK_BINARY}")
  set(CEF_LIB_RELEASE "${CEF_MACOS_FRAMEWORK_BINARY}")
endif()

# Define CEF's imported shared library target for the active build
# configuration before the host links against it.
ADD_LOGICAL_TARGET("libcef_lib" "${CEF_LIB_DEBUG}" "${CEF_LIB_RELEASE}")

# CEF's C++ API is backed by this generated wrapper. It must be compiled from
# the same SDK version as libcef; do not replace it with a system CEF package.
add_subdirectory(
  "${CEF_LIBCEF_DLL_WRAPPER_PATH}"
  "${CMAKE_CURRENT_BINARY_DIR}/libcef_dll_wrapper"
)

add_executable(fpasobrowser-cef-host fpasobrowser_cef_host.cc)
# CEF publishes its Windows wrapper and static runtime libraries with the
# runtime selected by CEF_RUNTIME_LIBRARY_FLAG (currently /MT). Apply the
# SDK's canonical executable settings so this host uses the same runtime;
# CMake's default /MD otherwise causes an LNK2038 mismatch at link time.
SET_EXECUTABLE_TARGET_PROPERTIES(fpasobrowser-cef-host)
target_compile_features(fpasobrowser-cef-host PRIVATE cxx_std_20)
if(WIN32)
  target_compile_definitions(fpasobrowser-cef-host PRIVATE
    WIN32_LEAN_AND_MEAN
    NOMINMAX
  )
endif()
target_link_libraries(fpasobrowser-cef-host PRIVATE
  libcef_lib
  libcef_dll_wrapper
  ${CEF_STANDARD_LIBS}
)

# A CEF host is only runnable when the host executable is placed beside its
# matching CEF Release/ and Resources/ directories. Runtime staging is done by
# scripts/stage-cef-runtime.sh so release packaging can audit the notices too.
set_target_properties(fpasobrowser-cef-host PROPERTIES
  RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin"
)

# `libcef_lib` comes from an absolute SDK path at build time. Do not retain
# that path in the executable: the staged artifact must load its matching
# shared library/framework and resources from the artifact directory.
if(APPLE)
  set_target_properties(fpasobrowser-cef-host PROPERTIES
    BUILD_RPATH "@loader_path"
    INSTALL_RPATH "@loader_path"
    BUILD_WITH_INSTALL_RPATH TRUE
  )
elseif(UNIX)
  set_target_properties(fpasobrowser-cef-host PROPERTIES
    BUILD_RPATH "\$ORIGIN"
    INSTALL_RPATH "\$ORIGIN"
    BUILD_WITH_INSTALL_RPATH TRUE
  )
endif()

# Visual Studio and Xcode otherwise append the configuration name below bin/.
# Keeping every configuration in the same runtime directory lets the Rust
# launcher and artifact packager use one platform-independent host path.
foreach(configuration DEBUG RELEASE RELWITHDEBINFO MINSIZEREL)
  set_target_properties(fpasobrowser-cef-host PROPERTIES
    "RUNTIME_OUTPUT_DIRECTORY_${configuration}" "${CMAKE_BINARY_DIR}/bin"
  )
endforeach()
