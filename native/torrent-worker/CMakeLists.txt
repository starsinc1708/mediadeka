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

if(APPLE)
    set_target_properties(mediadeka-torrent-worker PROPERTIES INSTALL_RPATH "@executable_path/../Frameworks")
elseif(UNIX)
    set_target_properties(mediadeka-torrent-worker PROPERTIES INSTALL_RPATH "$ORIGIN")
endif()

install(TARGETS mediadeka-torrent-worker RUNTIME DESTINATION "bin")
