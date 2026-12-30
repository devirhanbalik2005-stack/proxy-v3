# T-1a: Probe, ob rustc im vorhandenen Container laeuft. Nur CI, kein Produktionscode, nicht Teil des
# Brokers. Benutzt den Kern des Brokers (sb_kern) unveraendert aus ../broker.
cmake_minimum_required(VERSION 3.20)
project(proxy_rustprobe LANGUAGES C)

add_subdirectory(../broker broker EXCLUDE_FROM_ALL)

add_executable(rustprobe src/rustprobe.c)
target_link_libraries(rustprobe PRIVATE sb_kern psapi)
if(MSVC)
  target_compile_options(rustprobe PRIVATE /W4 /WX)
else()
  target_compile_options(rustprobe PRIVATE -Wall -Wextra -Wpedantic -Werror)
  target_link_options(rustprobe PRIVATE -municode)
endif()

# Legt das Wegwerfprofil an und entfernt es (liegt beim Broker, nur fuer die CI)
add_custom_target(probe ALL DEPENDS rustprobe psb_ci_profil)
