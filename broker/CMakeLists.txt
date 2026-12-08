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

# Jansson 2.15.1 (MIT), unveraendert unter third_party/jansson, ohne dtoa.c (siehe PROVENANCE.md).
set(JANSSON_BUILD_SHARED_LIBS OFF CACHE BOOL "" FORCE)
set(JANSSON_EXAMPLES OFF CACHE BOOL "" FORCE)
set(JANSSON_WITHOUT_TESTS ON CACHE BOOL "" FORCE)
set(JANSSON_BUILD_DOCS OFF CACHE BOOL "" FORCE)
set(JANSSON_INSTALL OFF CACHE BOOL "" FORCE)
set(USE_DTOA OFF CACHE BOOL "" FORCE)
add_subdirectory(third_party/jansson EXCLUDE_FROM_ALL)

add_library(sb_kern STATIC src/sb_kern.c src/sb_konfig.c)
target_include_directories(sb_kern PUBLIC include)
target_compile_options(sb_kern PRIVATE ${SB_WARNUNGEN})
target_compile_definitions(sb_kern PUBLIC ${SB_DEFINITIONEN})
target_link_libraries(sb_kern PUBLIC userenv ole32 advapi32)

# psb/1: Nachrichten, Sitzung, Slot, Journal (ohne Windows-Abhaengigkeit)
add_library(psb_proto STATIC src/psb_nachricht.c src/psb_broker.c)
target_include_directories(psb_proto PUBLIC include)
target_compile_options(psb_proto PRIVATE ${SB_WARNUNGEN})
target_compile_definitions(psb_proto PUBLIC ${SB_DEFINITIONEN})
target_link_libraries(psb_proto PUBLIC jansson)

# Windows-Teil: Allowlist, Zustandsordner, Journal-Datei, Backend, Pipe
add_library(psb_win STATIC src/psb_win.c)
target_compile_options(psb_win PRIVATE ${SB_WARNUNGEN})
target_link_libraries(psb_win PUBLIC sb_kern psb_proto bcrypt advapi32)

add_executable(proxy-sandbox-broker src/broker_main.c)
target_compile_options(proxy-sandbox-broker PRIVATE ${SB_WARNUNGEN})
target_link_libraries(proxy-sandbox-broker PRIVATE psb_win)

# Nur fuer Tests und CI
add_executable(psb_testprog tests/psb_testprog.c)
target_compile_options(psb_testprog PRIVATE ${SB_WARNUNGEN})
target_compile_definitions(psb_testprog PRIVATE ${SB_DEFINITIONEN})
target_link_libraries(psb_testprog PRIVATE ws2_32 dnsapi)
add_executable(psb_ci_profil tools/psb_ci_profil.c)
target_compile_options(psb_ci_profil PRIVATE ${SB_WARNUNGEN})
target_link_libraries(psb_ci_profil PRIVATE userenv ole32 advapi32)

if(MINGW)
  # wmain als Einstiegspunkt
  target_link_options(proxy-sandbox-broker PRIVATE -municode)
  target_link_options(psb_testprog PRIVATE -municode)
  target_link_options(psb_ci_profil PRIVATE -municode)
endif()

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

add_executable(test_psb tests/test_psb.c)
target_compile_options(test_psb PRIVATE ${SB_WARNUNGEN})
target_link_libraries(test_psb PRIVATE psb_proto)
add_test(NAME psb_protokoll COMMAND test_psb ${CMAKE_CURRENT_SOURCE_DIR}/protocol/beispiele)

add_executable(test_psb_win tests/test_psb_win.c)
target_compile_options(test_psb_win PRIVATE ${SB_WARNUNGEN})
target_link_libraries(test_psb_win PRIVATE psb_win)
add_test(NAME psb_windows_unit COMMAND test_psb_win)
