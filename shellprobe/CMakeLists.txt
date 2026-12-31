# Machbarkeitsprobe "Shell im Container". Nur CI, kein Produktionscode, nicht Teil des Brokers. Benutzt den
# Kern des Brokers (sb_kern) unveraendert aus ../broker.
cmake_minimum_required(VERSION 3.20)
project(proxy_shellprobe LANGUAGES C)

add_subdirectory(../broker broker EXCLUDE_FROM_ALL)

add_executable(shellprobe src/shellprobe.c)
target_link_libraries(shellprobe PRIVATE sb_kern)
add_executable(angriff src/angriff.c)
target_compile_definitions(angriff PRIVATE UNICODE _UNICODE _CRT_SECURE_NO_WARNINGS)
target_link_libraries(angriff PRIVATE advapi32)
foreach(z shellprobe angriff)
  if(MSVC)
    target_compile_options(${z} PRIVATE /W4 /WX)
  else()
    target_compile_options(${z} PRIVATE -Wall -Wextra -Wpedantic -Werror)
    target_link_options(${z} PRIVATE -municode)
  endif()
endforeach()

# psb_ci_profil legt das Wegwerfprofil an und entfernt es, psb_testprog liefert die meisten Angriffe
add_custom_target(probe ALL DEPENDS shellprobe angriff psb_ci_profil psb_testprog)
