cmake_minimum_required(VERSION 3.20)
project(proxy_sandbox_broker LANGUAGES C)

if(NOT WIN32)
  message(FATAL_ERROR "Der Sandbox-Broker ist nur fuer Windows (AppContainer + Job Object).")
endif()

set(CMAKE_C_STANDARD 11)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_C_EXTENSIONS OFF)

if(MSVC)
  # Warnungen als Fehler. _CRT_SECURE_NO_WARNINGS nur fuer die C4996-Hinweise zu swprintf/wcscpy;
  # alle Laengen werden im Code selbst geprueft.
  set(SB_WARNUNGEN /W4 /WX /sdl)
  set(SB_DEFINITIONEN _CRT_SECURE_NO_WARNINGS UNICODE _UNICODE)
else()
  set(SB_WARNUNGEN -Wall -Wextra -Wpedantic -Werror -Wconversion -Wno-sign-conversion)
  set(SB_DEFINITIONEN UNICODE _UNICODE)
endif()

add_library(sb_kern STATIC src/sb_kern.c src/sb_konfig.c)
target_include_directories(sb_kern PUBLIC include)
target_compile_options(sb_kern PRIVATE ${SB_WARNUNGEN})
target_compile_definitions(sb_kern PUBLIC ${SB_DEFINITIONEN})
target_link_libraries(sb_kern PUBLIC userenv ole32 advapi32)

enable_testing()

add_executable(test_kern tests/test_kern.c)
target_compile_options(test_kern PRIVATE ${SB_WARNUNGEN})
target_link_libraries(test_kern PRIVATE sb_kern shell32)
add_test(NAME sb_kern_unit COMMAND test_kern)

add_executable(test_konfig tests/test_konfig.c)
target_compile_options(test_konfig PRIVATE ${SB_WARNUNGEN})
target_link_libraries(test_konfig PRIVATE sb_kern)
add_test(NAME sb_konfig_unit COMMAND test_konfig)

add_executable(test_appcontainer tests/test_appcontainer.c)
target_compile_options(test_appcontainer PRIVATE ${SB_WARNUNGEN})
target_link_libraries(test_appcontainer PRIVATE sb_kern)
add_test(NAME sb_kern_appcontainer COMMAND test_appcontainer)
set_tests_properties(sb_kern_appcontainer PROPERTIES SKIP_RETURN_CODE 77 TIMEOUT 300)
