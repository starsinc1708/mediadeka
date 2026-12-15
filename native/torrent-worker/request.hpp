#pragma once

#include <libtorrent/address.hpp>
#include <libtorrent/socket.hpp>
#include <libtorrent/bdecode.hpp>
#include <libtorrent/torrent_info.hpp>
#include <openssl/evp.h>

#include <algorithm>
#include <array>
#include <cstdint>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <string>
#include <vector>

namespace worker {
namespace lt = libtorrent;
namespace fs = std::filesystem;
using Digest = std::array<unsigned char, 32>;
using InfoHash = std::array<char, 20>;

inline void require(bool condition) {
    if (!condition) throw std::runtime_error("Worker policy rejected request");
}

class Sha256 {
public:
    Sha256() : context(EVP_MD_CTX_new(), EVP_MD_CTX_free) {
        require(context && EVP_DigestInit_ex(context.get(), EVP_sha256(), nullptr) == 1);
    }

    void update(char const* data, std::size_t bytes) {
        require(EVP_DigestUpdate(context.get(), data, bytes) == 1);
    }

    Digest finish() {
        Digest hash{};
        unsigned bytes = 0;
        require(EVP_DigestFinal_ex(context.get(), hash.data(), &bytes) == 1 && bytes == hash.size());
        return hash;
    }

private:
    std::unique_ptr<EVP_MD_CTX, decltype(&EVP_MD_CTX_free)> context;
};

struct Request {
    lt::tcp::endpoint peer;
    fs::path stage;
    std::shared_ptr<lt::torrent_info> torrent;
    lt::file_index_t file;
    std::uint64_t bytes;
    Digest digest;
    int download_limit;
};

inline void read_exact(char* output, std::size_t length) {
    std::cin.read(output, static_cast<std::streamsize>(length));
    require(static_cast<std::size_t>(std::cin.gcount()) == length);
}

template <std::size_t N>
std::uint64_t read_unsigned() {
    std::array<char, N> raw{};
    read_exact(raw.data(), raw.size());
    std::uint64_t value = 0;
    for (char byte : raw) value = (value << 8) | static_cast<unsigned char>(byte);
    return value;
}

inline std::string read_text(std::size_t length) {
    require(length > 0 && length <= 4096);
    std::string raw(length, '\0');
    read_exact(raw.data(), raw.size());
    require(raw.find('\0') == std::string::npos);
    return raw;
}

inline bool exact_envelope(lt::span<char const> metainfo) {
    auto const raw = std::string_view(metainfo.data(), metainfo.size());
    if (!raw.starts_with("d4:info") || !raw.ends_with('e')) return false;
    lt::error_code ec;
    auto decoded = lt::bdecode(metainfo, ec);
    if (ec || decoded.type() != lt::bdecode_node::dict_t || decoded.dict_size() != 1) return false;
    auto const info = decoded.dict_find_dict("info").data_section();
    return info.size() == metainfo.size() - 8 && info.data() == metainfo.data() + 7;
}

inline std::string stage_name(lt::file_index_t index) {
    return "stage-" + std::to_string(static_cast<int>(index));
}

inline std::string part_name(InfoHash const& info) {
    static constexpr std::string_view digits = "0123456789abcdef";
    std::string name = ".";
    for (unsigned char byte : info) {
        name.push_back(digits[byte >> 4]);
        name.push_back(digits[byte & 15]);
    }
    return name + ".parts";
}

inline void validate_checkpoint(
    fs::path const& path, lt::torrent_info const& torrent, InfoHash const& info,
    lt::file_index_t selected, std::uint64_t bytes
) {
    auto const parts = part_name(info);
    auto const& files = torrent.files();
    auto const piece = static_cast<std::uint64_t>(files.piece_length());
    auto const count = static_cast<std::uint64_t>(torrent.num_pieces());
    auto const header = ((count + 2) * 4 + 1023) / 1024 * 1024;
    auto const selected_begin = static_cast<std::uint64_t>(files.file_offset(selected));
    auto const selected_end = selected_begin + bytes;
    auto const shared_begin = selected_begin / piece * piece;
    auto const shared_end = (selected_end + piece - 1) / piece * piece;
    constexpr std::uint64_t max_extra = 16ULL << 20;
    std::uint64_t total = 0;
    for (auto const& entry : fs::directory_iterator(path)) {
        auto const name = entry.path().filename().string();
        require(fs::is_regular_file(entry.symlink_status()) && fs::hard_link_count(entry.path()) == 1);
        auto const size = fs::file_size(entry.path());
        require(size <= bytes + max_extra - total);
        total += size;
        if (name == parts) {
            require(size <= header + 2 * piece);
            continue;
        }
        require(name != "payload.part");
        auto match = false;
        for (auto const index : files.file_range()) {
            if (name != stage_name(index)) continue;
            auto const start = static_cast<std::uint64_t>(files.file_offset(index));
            auto const length = static_cast<std::uint64_t>(files.file_size(index));
            require(size <= length && (index == selected ||
                (size <= 2 * piece && start < shared_end && start + length > shared_begin)));
            match = true;
            break;
        }
        require(match);
    }
}

inline bool is_canonical_stage(fs::path const& path) {
    auto const canonical = fs::canonical(path);
#ifdef _WIN32
    auto dos = [](fs::path const& candidate) -> std::wstring_view {
        std::wstring_view value(candidate.native());
        if (value.starts_with(LR"(\\?\)")) value.remove_prefix(4);
        require(value.size() >= 3 &&
            ((value[0] >= L'A' && value[0] <= L'Z') ||
             (value[0] >= L'a' && value[0] <= L'z')) &&
            value[1] == L':' && value[2] == L'\\');
        return value;
    };
    return dos(canonical) == dos(path);
#else
    return canonical == path;
#endif
}

inline Request read_request() {
    require(read_text(8) == "MDLT0003");
    InfoHash info{};
    Digest metadata_hash{}, file_hash{};
    read_exact(info.data(), info.size());
    read_exact(reinterpret_cast<char*>(metadata_hash.data()), metadata_hash.size());
    read_exact(reinterpret_cast<char*>(file_hash.data()), file_hash.size());
    auto const ip = read_unsigned<4>();
    auto const port = read_unsigned<2>();
    auto const rate = read_unsigned<1>();
    require(rate == 0 || rate == 1 || rate == 4);
    auto const download_limit = static_cast<int>(rate == 0 ? 8 : rate) << 20;
    auto const metadata_bytes = read_unsigned<4>();
    auto const index = read_unsigned<4>();
    auto const file_bytes = read_unsigned<8>();
    auto const path = read_text(static_cast<std::size_t>(read_unsigned<2>()));
    constexpr std::uint64_t max_file = 512ULL << 20;
    require(ip >> 24 == 127 && port != 0 && metadata_bytes > 8 && metadata_bytes <= (2ULL << 20)
        && index < 256 && file_bytes > 0 && file_bytes <= max_file);
    std::vector<char> metadata(static_cast<std::size_t>(metadata_bytes));
    read_exact(metadata.data(), metadata.size());
    require(std::cin.get() == std::char_traits<char>::eof() && std::cin.eof());
    Sha256 hash;
    hash.update(metadata.data(), metadata.size());
    require(hash.finish() == metadata_hash && exact_envelope(metadata));

    auto const stage = fs::path(std::u8string(path.begin(), path.end()));
    require(stage.is_absolute() && fs::is_directory(fs::symlink_status(stage))
        && is_canonical_stage(stage));
    auto torrent = std::make_shared<lt::torrent_info>(metadata, lt::from_span);
    auto const identity = torrent->info_hashes();
    auto const& files = torrent->files();
    auto const file = lt::file_index_t(static_cast<int>(index));
    require(torrent->priv() && identity.has_v1() && !identity.has_v2()
        && std::equal(info.begin(), info.end(), identity.v1.data())
        && torrent->trackers().empty() && torrent->web_seeds().empty()
        && torrent->nodes().empty()
        && torrent->num_files() > static_cast<int>(file) && torrent->num_files() <= 256
        && torrent->total_size() > 0 && torrent->total_size() <= (512LL << 20)
        && files.piece_length() >= (16 << 10) && files.piece_length() <= (4 << 20)
        && (files.piece_length() & (files.piece_length() - 1)) == 0
        && files.file_size(file) == static_cast<std::int64_t>(file_bytes));
    for (auto item : files.file_range()) {
        require(!(files.file_flags(item) & (lt::file_storage::flag_symlink | lt::file_storage::flag_pad_file)));
    }
    validate_checkpoint(stage, *torrent, info, file, file_bytes);
    return {lt::tcp::endpoint(lt::address_v4(static_cast<std::uint32_t>(ip)), static_cast<unsigned short>(port)),
        stage, std::move(torrent), file, file_bytes, file_hash, download_limit};
}

inline std::string utf8(fs::path const& path) {
    auto const raw = path.u8string();
    return {raw.begin(), raw.end()};
}

inline void verify_payload(fs::path const& file, Request const& request) {
    require(fs::is_regular_file(fs::symlink_status(file)) && fs::hard_link_count(file) == 1
        && fs::file_size(file) == request.bytes);
    std::ifstream input(file, std::ios::binary);
    require(input.good());
    Sha256 hash;
    std::array<char, 64 * 1024> buffer{};
    std::uint64_t remaining = request.bytes;
    while (remaining > 0) {
        auto const bytes = static_cast<std::size_t>(std::min<std::uint64_t>(remaining, buffer.size()));
        input.read(buffer.data(), static_cast<std::streamsize>(bytes));
        require(static_cast<std::size_t>(input.gcount()) == bytes);
        hash.update(buffer.data(), bytes);
        remaining -= bytes;
    }
    require(input.get() == std::char_traits<char>::eof() && input.eof()
        && hash.finish() == request.digest);
}
}
