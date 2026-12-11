#include <libtorrent/alert_types.hpp>
#include <libtorrent/hex.hpp>
#include <libtorrent/extensions.hpp>
#include <libtorrent/session.hpp>
#include <libtorrent/torrent_info.hpp>

#include <atomic>
#include <chrono>
#include <csignal>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <string>
#include <thread>
#include <vector>

namespace lt = libtorrent;
using namespace std::chrono_literals;

namespace {
volatile std::sig_atomic_t cancelled = 0;
constexpr auto fixture_hash = "d72db533f818e9c6a6e689f69430d453344342d0";

void stop(int) {
    cancelled = 1;
}

void insist(bool condition, char const* message) {
    if (!condition) throw std::runtime_error(message);
}

lt::tcp::endpoint endpoint(std::string const& address, std::string const& port) {
    std::size_t end = 0;
    auto value = std::stoul(port, &end);
    auto ip = lt::make_address(address);
    insist(ip.is_v4() && ip.is_loopback() && end == port.size()
           && value > 0 && value <= 65535, "Expected a numeric IPv4 loopback endpoint");
    return {ip, static_cast<unsigned short>(value)};
}

std::shared_ptr<lt::torrent_info> reviewed_fixture(char const* path) {
    std::ifstream input(path, std::ios::binary);
    std::vector<char> metadata(4096);
    input.read(metadata.data(), metadata.size());
    auto const length = input.gcount();
    insist(length > 0 && length < static_cast<long>(metadata.size()), "Missing or oversized local metainfo");
    auto text = std::string(metadata.begin(), metadata.begin() + length);
    insist(text.starts_with("d4:info") && text.ends_with('e'), "Expected a local info-only metainfo envelope");
    auto info = std::make_shared<lt::torrent_info>(metadata.data(), static_cast<int>(length));
    auto const hash = info->info_hashes();
    insist(info->priv() && hash.has_v1() && !hash.has_v2()
           && lt::aux::to_hex({hash.v1.data(), 20}) == fixture_hash
           && info->trackers().empty() && info->web_seeds().empty()
           && info->nodes().empty()
           && info->num_files() == 2 && info->total_size() < 64 * 1024,
           "Metainfo is not the approved two-file owned FLAC fixture");
    return info;
}

lt::session_params closed_options(lt::tcp::endpoint const& allowed) {
    lt::settings_pack settings;
    for (auto option : {lt::settings_pack::enable_dht, lt::settings_pack::enable_lsd,
            lt::settings_pack::enable_upnp, lt::settings_pack::enable_natpmp,
            lt::settings_pack::enable_ip_notifier, lt::settings_pack::listen_system_port_fallback,
            lt::settings_pack::enable_incoming_tcp, lt::settings_pack::enable_incoming_utp,
            lt::settings_pack::enable_outgoing_utp}) settings.set_bool(option, false);
    settings.set_bool(lt::settings_pack::enable_outgoing_tcp, true);
    settings.set_str(lt::settings_pack::listen_interfaces, "");
    settings.set_str(lt::settings_pack::outgoing_interfaces, "127.0.0.1");
    settings.set_int(lt::settings_pack::connections_limit, 1);
    settings.set_int(lt::settings_pack::unchoke_slots_limit, 0);
    settings.set_int(lt::settings_pack::num_optimistic_unchoke_slots, 0);
    settings.set_int(lt::settings_pack::download_rate_limit, 1024 * 1024);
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
    explicit ReceiveOnlyPeer(std::shared_ptr<std::atomic<unsigned>> requests)
        : discarded(std::move(requests)) {}

    bool on_request(lt::peer_request const&) override {
        discarded->fetch_add(1, std::memory_order_relaxed);
        return true;
    }

private:
    std::shared_ptr<std::atomic<unsigned>> discarded;
};

class ReceiveOnlyTorrent final : public lt::torrent_plugin {
public:
    explicit ReceiveOnlyTorrent(std::shared_ptr<std::atomic<unsigned>> requests)
        : discarded(std::move(requests)) {}

    std::shared_ptr<lt::peer_plugin> new_connection(lt::peer_connection_handle const&) override {
        return std::make_shared<ReceiveOnlyPeer>(discarded);
    }

private:
    std::shared_ptr<std::atomic<unsigned>> discarded;
};

int run(int argc, char** argv) {
    insist(argc == 6 && std::string(argv[1]) == "fixture-consent",
           "Explicit fixture consent is required");
    auto const allowed = endpoint("127.0.0.1", argv[4]);
    auto const wrong_port = endpoint("127.0.0.1", argv[5]);
    auto const wrong_ip = endpoint("127.0.0.2", argv[4]);
    insist(allowed != wrong_port, "Test decoy ports must differ");
    auto metadata = reviewed_fixture(argv[2]);
    auto const stage = std::filesystem::path(argv[3]);
    insist(stage.is_absolute() && std::filesystem::is_directory(stage)
           && std::filesystem::canonical(stage) == stage && std::filesystem::is_empty(stage),
           "Use an empty, absolute disposable local staging directory");

    lt::session session(closed_options(allowed));
    lt::port_filter ports;
    ports.add_rule(0, 65535, lt::port_filter::blocked);
    ports.add_rule(allowed.port(), allowed.port(), 0);
    session.set_port_filter(ports);
    insist(session.get_settings().get_str(lt::settings_pack::listen_interfaces).empty(),
           "Unexpected listeners");

    lt::add_torrent_params options;
    options.ti = std::move(metadata);
    options.save_path = argv[3];
    options.flags = lt::torrent_flags::paused | lt::torrent_flags::apply_ip_filter |
        lt::torrent_flags::disable_dht | lt::torrent_flags::disable_lsd |
        lt::torrent_flags::disable_pex | lt::torrent_flags::override_trackers |
        lt::torrent_flags::override_web_seeds;
    options.file_priorities = {lt::dont_download, lt::default_priority};
    options.max_uploads = 0;
    options.max_connections = 1;
    auto discarded = std::make_shared<std::atomic<unsigned>>(0);
    options.extensions.push_back([discarded](lt::torrent_handle const&, lt::client_data_t) {
        return std::make_shared<ReceiveOnlyTorrent>(discarded);
    });
    auto handle = session.add_torrent(std::move(options));
    handle.resume();
    handle.connect_peer(wrong_port, {}, {});
    handle.connect_peer(wrong_ip, {}, {});
    handle.connect_peer(allowed, {}, {});
    bool rejected_port = false;
    bool rejected_address = false;
    auto const deadline = std::chrono::steady_clock::now() + 8s;
    while (std::chrono::steady_clock::now() < deadline) {
        if (cancelled) {
            session.remove_torrent(handle);
            std::cout << "cancelled\n";
            return 23;
        }
        std::vector<lt::alert*> alerts;
        session.pop_alerts(&alerts);
        for (auto const* alert : alerts) {
            insist(lt::alert_cast<lt::listen_succeeded_alert>(alert) == nullptr, "Unexpected listener started");
            if (auto const* peer = lt::alert_cast<lt::peer_connect_alert>(alert)) {
                insist(peer->endpoint == allowed, "Unexpected peer connection");
            }
            if (auto const* blocked = lt::alert_cast<lt::peer_blocked_alert>(alert)) {
                rejected_port |= blocked->endpoint == wrong_port;
                rejected_address |= blocked->endpoint == wrong_ip;
            }
        }
        auto const status = handle.status();
        insist(!status.errc, "Torrent job failed");
        insist(status.total_payload_upload == 0, "Unexpected upload");
        if (status.is_finished && discarded->load(std::memory_order_relaxed) > 0) {
            insist(status.total_wanted == status.total_wanted_done && status.total_wanted_done > 0,
                   "Missing selected bytes");
            insist(rejected_port && rejected_address, "Endpoint filters did not reject both decoys");
            std::cout << "completed " << status.total_wanted_done << " uploaded "
                      << status.total_payload_upload << " blocked requests "
                      << discarded->load(std::memory_order_relaxed) << '\n';
            session.remove_torrent(handle);
            return 0;
        }
        std::this_thread::sleep_for(15ms);
    }
    throw std::runtime_error("The bounded transfer did not complete");
}
}

int main(int argc, char** argv) {
    std::signal(SIGTERM, stop);
    std::signal(SIGINT, stop);
    try {
        return run(argc, argv);
    } catch (std::exception const& error) {
        std::cerr << error.what() << '\n';
        return 2;
    }
}
