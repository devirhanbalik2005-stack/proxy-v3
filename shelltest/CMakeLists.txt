# Programme fuer den Test der Projekt-Shell auf einem eigenen Rechner (ADR-049). Broker und Angriffsprogramm kommen
# unveraendert aus ../broker und ../shellprobe.
cmake_minimum_required(VERSION 3.20)
project(proxy_shelltest LANGUAGES C)

add_subdirectory(../shellprobe shellprobe EXCLUDE_FROM_ALL)

add_executable(proxy-shell-einrichten einrichten.c)
target_compile_definitions(proxy-shell-einrichten PRIVATE UNICODE _UNICODE)
target_link_libraries(proxy-shell-einrichten PRIVATE userenv ole32 advapi32)
if(MSVC)
  target_compile_options(proxy-shell-einrichten PRIVATE /W4 /WX)
else()
  target_compile_options(proxy-shell-einrichten PRIVATE -Wall -Wextra -Wpedantic -Werror)
  target_link_options(proxy-shell-einrichten PRIVATE -municode)
endif()

add_custom_target(paket ALL DEPENDS proxy-shell-einrichten proxy-sandbox-broker psb_testprog angriff)
