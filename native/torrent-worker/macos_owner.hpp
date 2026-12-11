#pragma once

#ifdef __APPLE__
#include <charconv>
#include <cerrno>
#include <cstdlib>
#include <fcntl.h>
#include <poll.h>
#include <string_view>
#include <thread>
#include <unistd.h>

namespace worker {
inline void monitor_macos_owner(int argc, char** argv) {
    require(argc == 3 && std::string_view(argv[1]) == "--owner-fd");
    std::string_view descriptor(argv[2]);
    int fd = -1;
    auto const parsed = std::from_chars(descriptor.data(), descriptor.data() + descriptor.size(), fd);
    require(parsed.ec == std::errc{} && parsed.ptr == descriptor.data() + descriptor.size() && fd >= 3);
    int flags = fcntl(fd, F_GETFD);
    require(flags >= 0);
    pollfd owner{fd, POLLIN | POLLHUP, 0};
    require(poll(&owner, 1, 0) == 0);
    std::cout << "W\n" << std::flush;
    require(std::cout.good());
    std::thread([owner]() mutable {
        for (;;) {
            if (poll(&owner, 1, -1) > 0) std::_Exit(23);
            if (errno != EINTR) std::_Exit(23);
        }
    }).detach();
}
}
#endif
