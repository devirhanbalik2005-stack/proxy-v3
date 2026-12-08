# CI-Messphase S-1 (freigegeben am 08.12.2026). Eigenstaendig, nicht Teil des Brokers, kein Produktionscode.
cmake_minimum_required(VERSION 3.20)
project(proxy_messphase C)

if(NOT WIN32)
  message(FATAL_ERROR "Die Messphase laeuft nur unter Windows (CI).")
endif()

add_compile_definitions(UNICODE _UNICODE _WIN32_WINNT=0x0A00 _CRT_SECURE_NO_WARNINGS)
if(MSVC)
  add_compile_options(/W4)
else()
  add_compile_options(-Wall -Wextra -municode)
  add_link_options(-municode)
endif()

add_executable(mess src/mess.c)
target_link_libraries(mess PRIVATE userenv advapi32 ole32)

add_executable(kind src/kind.c)
target_link_libraries(kind PRIVATE advapi32)

add_library(mdll SHARED src/mdll.c)
