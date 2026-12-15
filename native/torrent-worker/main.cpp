#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#endif

#include "request.hpp"
#ifdef __APPLE__
#include "macos_owner.hpp"
#endif

#include <libtorrent/alert_types.hpp>
#include <libtorrent/extensions.hpp>
#include <libtorrent/session.hpp>

#include <chrono>
#include <csignal>
#include <thread>

#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#include <openssl/crypto.h>
#include <windows.h>
#endif

namespace worker {
using namespace std::chrono_literals;
volatile std::sig_atomic_t cancelled = 0;

void stop(int) {
    cancelled = 1;
}

lt::session_params closed_options(Request const& request) {
    auto const allowed = request.peer;
    lt::settings_pack settings;
    for (auto option : {lt::settings_pack::enable_dht, lt::settings_pack::enable_lsd,
            lt::settings_pack::enable_upnp, lt::settings_pack::enable_natpmp,
            lt::settings_pack::enable_ip_notifier, lt::settings_pack::listen_system_port_fallback,
            lt::settings_pack::enable_incoming_tcp, lt::settings_pack::enable_incoming_utp,
            lt::settings_pack::enable_outgoing_utp}) settings.set_bool(option, false);
    settings.set_bool(lt::settings_pack::enable_outgoing_tcp, true);
    settings.set_str(lt::settings_pack::listen_interfaces, "");
    settings.set_str(lt::settings_pack::outgoing_interfaces, allowed.address().to_string());
    settings.set_int(lt::settings_pack::connections_limit, 1);
    settings.set_int(lt::settings_pack::unchoke_slots_limit, 0);
    settings.set_int(lt::settings_pack::num_optimistic_unchoke_slots, 0);
    settings.set_int(lt::settings_pack::download_rate_limit, request.download_limit);
    settings.set_int(lt::settings_pack::max_out_request_queue, 8);
    settings.set_int(lt::settings_pack::max_peerlist_size, 8);
    settings.set_int(lt::settings_pack::alert_mask, lt::alert_category::all);
    lt::session_params params(std::move(settings), {});
    lt::ip_filter ips;
    ips.add_rule(lt::make_address("0.0.0.0"), lt::make_address("255.255.255.255"), lt::ip_filter::blocked);
    ips.add_rule(lt::make_address("::"), lt::make_address("ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"), lt::ip_filter::blocked);
    ips.add_rule(allowed.address(), allowed.address(), 0);
    params.ip_filter = ips;
    return params;
}

class ReceiveOnlyPeer final : public lt::peer_plugin {
public:
    bool on_request(lt::peer_request const&) override {
        return true;
    }
};

class ReceiveOnlyTorrent final : public lt::torrent_plugin {
public:
    std::shared_ptr<lt::peer_plugin> new_connection(lt::peer_connection_handle const&) override {
        return std::make_shared<ReceiveOnlyPeer>();
    }
};

void download(Request const& request) {
    require(!cancelled);
    lt::session session(closed_options(request));
    auto const local_class_id = lt::session_handle::local_peer_class_id;
    auto local_class = session.get_peer_class(local_class_id);
    local_class.download_limit = request.download_limit;
    session.set_peer_class(local_class_id, local_class);
    require(session.get_peer_class(local_class_id).download_limit == request.download_limit);
    lt::port_filter ports;
    ports.add_rule(0, 65535, lt::port_filter::blocked);
    ports.add_rule(request.peer.port(), request.peer.port(), 0);
    session.set_port_filter(ports);
    require(session.get_settings().get_str(lt::settings_pack::listen_interfaces).empty());

    lt::add_torrent_params options;
    options.ti = request.torrent;
    options.save_path = utf8(request.stage);
    options.flags = lt::torrent_flags::paused | lt::torrent_flags::apply_ip_filter |
        lt::torrent_flags::disable_dht | lt::torrent_flags::disable_lsd |
        lt::torrent_flags::disable_pex | lt::torrent_flags::override_trackers |
        lt::torrent_flags::override_web_seeds;
    options.file_priorities.resize(static_cast<std::size_t>(request.torrent->num_files()), lt::dont_download);
    options.file_priorities[static_cast<std::size_t>(static_cast<int>(request.file))] = lt::default_priority;
    for (auto index : request.torrent->files().file_range()) {
        options.renamed_files.emplace(index, stage_name(index));
    }
    options.max_uploads = 0;
    options.max_connections = 1;
    options.extensions.push_back([](lt::torrent_handle const&, lt::client_data_t) {
        return std::make_shared<ReceiveOnlyTorrent>();
    });
    auto handle = session.add_torrent(std::move(options));
    require(!cancelled);
    handle.resume();
    handle.force_recheck();

    auto const deadline = std::chrono::steady_clock::now() + 30min;
    std::uint64_t reported = 0;
    bool checked = false;
    bool peer_requested = false;
    while (std::chrono::steady_clock::now() < deadline) {
        require(!cancelled);
        std::vector<lt::alert*> alerts;
        session.pop_alerts(&alerts);
        for (auto const* alert : alerts) {
            require(lt::alert_cast<lt::listen_succeeded_alert>(alert) == nullptr);
            if (lt::alert_cast<lt::torrent_checked_alert>(alert) != nullptr) {
                checked = true;
            }
            if (auto const* peer = lt::alert_cast<lt::peer_connect_alert>(alert)) {
                require(peer_requested && peer->endpoint == request.peer);
            }
        }
        auto const status = handle.status();
        require(!status.errc && status.total_payload_upload == 0);
        if (!checked || status.state == lt::torrent_status::checking_files ||
                status.state == lt::torrent_status::checking_resume_data) {
            std::this_thread::sleep_for(50ms);
            continue;
        }
        if (!status.is_finished && !peer_requested) {
            require(!cancelled);
            peer_requested = true;
            handle.connect_peer(request.peer, {}, {});
        }
        auto const sizes = handle.file_progress(lt::torrent_handle::piece_granularity);
        auto const index = static_cast<std::size_t>(static_cast<int>(request.file));
        require(index < sizes.size() && sizes[index] >= 0);
        auto const received = static_cast<std::uint64_t>(sizes[index]);
        require(received <= request.bytes);
        if (received >= reported + (1 << 20) || (received == request.bytes && received > reported)) {
            reported = received;
            std::cout << "P " << received << '\n' << std::flush;
            require(std::cout.good());
        }
        if (status.is_finished) {
            require(received == request.bytes);
            return;
        }
        std::this_thread::sleep_for(50ms);
    }
    throw std::runtime_error("Worker timed out");
}
}

int main(int argc, char**
#ifdef __APPLE__
    argv
#endif
) {
    std::signal(SIGTERM, worker::stop);
    std::signal(SIGINT, worker::stop);
    auto stage = "startup";
    try {
#ifdef __APPLE__
        worker::monitor_macos_owner(argc, argv);
#else
        worker::require(argc == 1);
#endif
#ifdef _WIN32
        worker::require(SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) != FALSE
            && OPENSSL_init_crypto(OPENSSL_INIT_NO_LOAD_CONFIG, nullptr) == 1);
        worker::require(_setmode(_fileno(stdin), _O_BINARY) != -1 &&
            _setmode(_fileno(stdout), _O_BINARY) != -1);
#endif
        stage = "request";
        auto const request = worker::read_request();
        stage = "transfer";
        worker::download(request);
        stage = "verification";
        auto const staged = request.stage / worker::stage_name(request.file);
        worker::verify_payload(staged, request);
        worker::require(!worker::cancelled);
        std::filesystem::rename(staged, request.stage / "payload.part");
        std::cout << "D\n" << std::flush;
        worker::require(std::cout.good());
        return 0;
    } catch (std::exception const&) {
        std::cerr << "Torrent worker rejected or did not complete the request (" << stage << ").\n";
        return worker::cancelled ? 23 : 2;
    }
}
