cmake_minimum_required(VERSION 3.20)
project(mediadeka_torrent_worker LANGUAGES CXX)

find_package(LibtorrentRasterbar 2.0.11 EXACT CONFIG REQUIRED)
find_package(OpenSSL 3 COMPONENTS Crypto REQUIRED)

add_executable(mediadeka-torrent-worker main.cpp)
target_compile_features(mediadeka-torrent-worker PRIVATE cxx_std_20)
target_link_libraries(mediadeka-torrent-worker PRIVATE LibtorrentRasterbar::torrent-rasterbar OpenSSL::Crypto)

if(MSVC)
    target_compile_options(mediadeka-torrent-worker PRIVATE /W4 /WX /utf-8)
else()
    target_compile_options(mediadeka-torrent-worker PRIVATE -Wall -Wextra -Werror)
endif()

option(MEDIADEKA_TORRENT_LOCAL_TEST_LIBS "Allow only Linux fixture binaries to resolve sibling test libraries" OFF)
if(MEDIADEKA_TORRENT_LOCAL_TEST_LIBS AND CMAKE_SYSTEM_NAME STREQUAL "Linux")
    set_target_properties(mediadeka-torrent-worker PROPERTIES INSTALL_RPATH "$ORIGIN")
else()
    set_target_properties(mediadeka-torrent-worker PROPERTIES INSTALL_RPATH "" INSTALL_RPATH_USE_LINK_PATH FALSE)
endif()

install(TARGETS mediadeka-torrent-worker RUNTIME DESTINATION "bin")
