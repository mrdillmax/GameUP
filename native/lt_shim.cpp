// Small C ABI shim over libtorrent-rasterbar 2.0/2.1 exposing exactly what
// GameUP needs: selective piece priorities, per-piece reads, seeding and
// torrent creation. All functions are synchronous and catch C++ exceptions.
// A few APIs differ between 2.0.x (Ubuntu packages) and 2.1.x (MSYS2, newer
// distros); those spots are guarded with LIBTORRENT_VERSION_NUM, and torrent
// parsing checks for <libtorrent/load_torrent.hpp> so 2.0.5 (Ubuntu 22.04)
// works as well as 2.0.10 and 2.1.x.
#include "lt_shim.h"

#include <libtorrent/add_torrent_params.hpp>
#include <libtorrent/alert.hpp>
#include <libtorrent/alert_types.hpp>
#include <libtorrent/alert_types.hpp>
#include <libtorrent/bencode.hpp>
#include <libtorrent/create_torrent.hpp>
#include <libtorrent/download_priority.hpp>
#include <libtorrent/entry.hpp>
#include <libtorrent/error_code.hpp>
#include <libtorrent/file_storage.hpp>
#include <libtorrent/hasher.hpp>
#include <libtorrent/hex.hpp>
#if __has_include(<libtorrent/load_torrent.hpp>)
#include <libtorrent/load_torrent.hpp>
#endif
#include <libtorrent/magnet_uri.hpp>
#include <libtorrent/session.hpp>
#include <libtorrent/session_params.hpp>
#include <libtorrent/settings_pack.hpp>
#include <libtorrent/torrent_flags.hpp>
#include <libtorrent/torrent_handle.hpp>
#include <libtorrent/torrent_info.hpp>
#include <libtorrent/torrent_status.hpp>
#include <libtorrent/version.hpp>

#include <chrono>
#include <climits>
#include <cstdlib>
#include <cstring>
#include <cstdio>
#include <deque>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <memory>
#include <sstream>
#include <string>
#include <thread>
#include <vector>

namespace {

void set_err(char *errbuf, size_t errlen, const std::string &msg) {
  if (errbuf && errlen > 0) {
    size_t n = msg.size() < errlen - 1 ? msg.size() : errlen - 1;
    std::memcpy(errbuf, msg.data(), n);
    errbuf[n] = '\0';
  }
}

void set_err_code(char *errbuf, size_t errlen, const std::string &prefix, lt::error_code const &ec) {
  set_err(errbuf, errlen, prefix + ": " + ec.message());
}

int copy_string(char *buf, size_t buflen, std::string const &s) {
  if (!buf || buflen == 0) return -1;
  size_t n = s.size() < buflen - 1 ? s.size() : buflen - 1;
  std::memcpy(buf, s.data(), n);
  buf[n] = '\0';
  return static_cast<int>(n);
}

void copy_hex(char *buf, size_t buflen, std::string const &hex) {
  copy_string(buf, buflen, hex);
}

std::string hex_lower(char const *data, size_t n) {
  static char const digits[] = "0123456789abcdef";
  std::string out(n * 2, '\0');
  for (size_t i = 0; i < n; ++i) {
    unsigned char c = static_cast<unsigned char>(data[i]);
    out[2 * i] = digits[c >> 4];
    out[2 * i + 1] = digits[c & 15];
  }
  return out;
}

std::string info_hash_hex_of(lt::torrent_info const &ti) {
  lt::sha1_hash h = ti.info_hashes().v1;
  return hex_lower(h.data(), 20);
}

std::string fingerprint_hex_of(lt::torrent_info const &ti) {
  lt::hasher256 h(ti.info_section());
  lt::sha256_hash digest = h.final();
  return hex_lower(digest.data(), digest.size());
}

void write_piece_hashes(lt::torrent_info const &ti, char *out) {
  int n = ti.num_pieces();
  for (int i = 0; i < n; ++i) {
    lt::sha1_hash h = ti.hash_for_piece(lt::piece_index_t(i));
    std::string hex = hex_lower(h.data(), 20);
    std::memcpy(out + static_cast<size_t>(i) * 41, hex.data(), 40);
    out[static_cast<size_t>(i) * 41 + 40] = '\n';
  }
  out[static_cast<size_t>(n) * 41] = '\0';
}

void parse_peers(std::string const &csv, std::vector<lt::tcp::endpoint> &out) {
  std::stringstream ss(csv);
  std::string item;
  while (std::getline(ss, item, ',')) {
    if (item.empty()) continue;
    auto pos = item.rfind(':');
    if (pos == std::string::npos) continue;
    std::string host = item.substr(0, pos);
    int port = std::atoi(item.substr(pos + 1).c_str());
    if (port <= 0 || port > 65535) continue;
    lt::error_code ec;
    auto addr = lt::make_address(host, ec);
    if (ec) continue;
    out.emplace_back(addr, static_cast<std::uint16_t>(port));
  }
}

} // namespace

struct LtSession {
  std::unique_ptr<lt::session> ses;
  lt::torrent_handle th;
  std::deque<LtEvent> events;
  bool seed_mode = false;
  bool selective_zeroed = false;
  bool metadata_only_upload_mode = false;
  bool started = false;
  bool listening = false;
  bool checked = false;
  std::vector<lt::tcp::endpoint> initial_peers;
  std::string last_error;
};

namespace {


struct ReadPieceCapture {
  int wanted = -1;
  bool got = false;
  int error_code = 0;
  std::string error_msg;
  std::vector<char> data;
};

void handle_alert(LtSession *s, lt::alert *a, ReadPieceCapture *rp) {
  using namespace lt;
  if (auto *pa = alert_cast<piece_finished_alert>(a)) {
    s->events.push_back(LtEvent{2, static_cast<int>(pa->piece_index)});
  } else if (alert_cast<listen_succeeded_alert>(a)) {
    s->listening = true;
  } else if (alert_cast<torrent_checked_alert>(a)) {
    s->checked = true;
  } else if (alert_cast<metadata_received_alert>(a)) {
    s->events.push_back(LtEvent{1, -1});
  } else if (alert_cast<torrent_finished_alert>(a)) {
    s->events.push_back(LtEvent{3, -1});
  } else if (auto *te = alert_cast<torrent_error_alert>(a)) {
    s->last_error = te->error.message();
    s->events.push_back(LtEvent{4, te->error.value()});
  } else if (auto *fe = alert_cast<file_error_alert>(a)) {
    s->last_error = fe->error.message();
    s->events.push_back(LtEvent{5, fe->error.value()});
  } else if (auto *rd = alert_cast<read_piece_alert>(a)) {
    if (rp && static_cast<int>(rd->piece) == rp->wanted && !rp->got) {
      rp->got = true;
      if (rd->error) {
        rp->error_code = rd->error.value();
        rp->error_msg = rd->error.message();
      } else {
        rp->data.assign(rd->buffer.get(), rd->buffer.get() + rd->size);
      }
    }
  }
}

void drain_alerts(LtSession *s, ReadPieceCapture *rp = nullptr) {
  std::vector<lt::alert *> alerts;
  s->ses->pop_alerts(&alerts);
  for (auto *a : alerts) handle_alert(s, a, rp);
  // Priority initialization happens in lt_session_set_piece_priorities before
  // the torrent is resumed (see there). Running a separate zeroing pass here
  // races with the first explicit selection and can leave libtorrent's wanted
  // set at zero.
}

// Parse a .torrent byte buffer into add_torrent_params. libtorrent 2.0.5
// (Ubuntu 22.04) predates load_torrent_buffer()/<libtorrent/load_torrent.hpp>;
// there the torrent_info buffer constructor populates `ti` directly.
bool load_torrent_info(const unsigned char *data, size_t len, char *errbuf, size_t errlen,
                       lt::add_torrent_params &out) {
  if (!data || len == 0) {
    set_err(errbuf, errlen, "empty torrent data");
    return false;
  }
  try {
#if __has_include(<libtorrent/load_torrent.hpp>)
    out = lt::load_torrent_buffer(lt::span<char const>(
        reinterpret_cast<char const *>(data), static_cast<std::ptrdiff_t>(len)));
#else
    if (len > static_cast<size_t>(INT_MAX)) {
      set_err(errbuf, errlen, "torrent data is too large");
      return false;
    }
    lt::error_code ec;
    auto ti = std::make_shared<lt::torrent_info>(
        reinterpret_cast<char const *>(data), static_cast<int>(len), ec);
    if (ec) {
      set_err(errbuf, errlen, ec.message());
      return false;
    }
    out = lt::add_torrent_params{};
    out.ti = std::move(ti);
#endif
    if (!out.ti) {
      set_err(errbuf, errlen, "torrent has no metadata");
      return false;
    }
    return true;
  } catch (std::exception const &e) {
    set_err(errbuf, errlen, e.what());
    return false;
  } catch (...) {
    set_err(errbuf, errlen, "failed to parse torrent");
    return false;
  }
}

} // namespace

extern "C" {

LtSession *lt_session_new(unsigned short listen_port, int enable_dht, int enable_lsd,
                          int enable_upnp, int download_limit, int upload_limit,
                          int max_connections, char *errbuf, size_t errlen) {
  try {
    lt::settings_pack sp;
    std::string iface = "0.0.0.0:" + std::to_string(static_cast<unsigned>(listen_port));
    sp.set_str(lt::settings_pack::listen_interfaces, iface);
    sp.set_int(lt::settings_pack::alert_mask, static_cast<int>(static_cast<std::uint32_t>(lt::alert_category::all)));
    sp.set_bool(lt::settings_pack::enable_dht, enable_dht != 0);
    sp.set_bool(lt::settings_pack::enable_lsd, enable_lsd != 0);
    sp.set_bool(lt::settings_pack::enable_upnp, enable_upnp != 0);
    sp.set_bool(lt::settings_pack::enable_natpmp, enable_upnp != 0);
    sp.set_str(lt::settings_pack::user_agent, "gameup/0.1 libtorrent/" LIBTORRENT_VERSION);
    sp.set_bool(lt::settings_pack::allow_multiple_connections_per_ip, true);
    if (download_limit > 0) {
      sp.set_int(lt::settings_pack::download_rate_limit, download_limit);
    }
    if (upload_limit > 0) {
      sp.set_int(lt::settings_pack::upload_rate_limit, upload_limit);
    }
    if (max_connections > 0) {
      sp.set_int(lt::settings_pack::connections_limit, max_connections);
    }
    // Prefer plain TCP for deterministic connection setup (uTP can spend many
    // seconds timing out before falling back on some hosts/firewalls).
    sp.set_bool(lt::settings_pack::enable_outgoing_utp, false);
    sp.set_bool(lt::settings_pack::enable_incoming_utp, false);
    lt::session_params params(std::move(sp));
    auto *s = new LtSession();
    s->ses = std::make_unique<lt::session>(std::move(params));
    // libtorrent assigns local-network peers to the local peer class, which
    // is unlimited by default. Apply the configured limits and normal
    // connection-limit factor to that class as well so loopback/LAN
    // transfers respect them too. The get_peer_class() call below is a
    // synchronous barrier ensuring the async set_peer_class() takes effect
    // before the first torrent/peer is added.
    lt::peer_class_info local = s->ses->get_peer_class(lt::session::local_peer_class_id);
    if (download_limit > 0) {
      local.download_limit = download_limit;
    }
    if (upload_limit > 0) {
      local.upload_limit = upload_limit;
    }
    local.connection_limit_factor = 100;
    s->ses->set_peer_class(lt::session::local_peer_class_id, local);
    (void)s->ses->get_peer_class(lt::session::local_peer_class_id);
    return s;
  } catch (std::exception const &e) {
    set_err(errbuf, errlen, std::string("failed to create libtorrent session: ") + e.what());
    return nullptr;
  } catch (...) {
    set_err(errbuf, errlen, "failed to create libtorrent session: unknown error");
    return nullptr;
  }
}

int lt_session_get_network(LtSession *s, int *out_download_limit, int *out_upload_limit,
                           int *out_max_connections, unsigned short *out_listen_port,
                           char *errbuf, size_t errlen) {
  try {
    if (!s || !s->ses) {
      set_err(errbuf, errlen, "invalid session");
      return -1;
    }
    lt::settings_pack sp = s->ses->get_settings();
    if (out_download_limit) {
      *out_download_limit = sp.get_int(lt::settings_pack::download_rate_limit);
    }
    if (out_upload_limit) {
      *out_upload_limit = sp.get_int(lt::settings_pack::upload_rate_limit);
    }
    if (out_max_connections) {
      *out_max_connections = sp.get_int(lt::settings_pack::connections_limit);
    }
    if (out_listen_port) {
      *out_listen_port = s->ses->listen_port();
    }
    return 0;
  } catch (std::exception const &e) {
    set_err(errbuf, errlen, e.what());
    return -1;
  } catch (...) {
    set_err(errbuf, errlen, "failed to read network settings: unknown error");
    return -1;
  }
}

void lt_session_free(LtSession *s) {
  if (!s) return;
  try {
    if (s->ses) {
      s->ses->abort();
    }
  } catch (...) {
  }
  delete s;
}

int lt_session_add_torrent(LtSession *s, const unsigned char *data, size_t len,
                           const char *save_path, int seed_mode, const char *initial_peers_csv,
                           char *errbuf, size_t errlen) {
  try {
    if (!s || !s->ses) {
      set_err(errbuf, errlen, "invalid session");
      return -1;
    }
    lt::add_torrent_params p;
    if (!load_torrent_info(data, len, errbuf, errlen, p)) return -1;
    p.save_path = save_path ? save_path : ".";
    // Disable libtorrent's auto-manager so pausing a selective leech torrent
    // actually sticks until it selects its first piece.
    p.flags &= ~lt::torrent_flags::auto_managed;
    if (seed_mode) {
      p.flags |= lt::torrent_flags::seed_mode;
      p.flags &= ~lt::torrent_flags::paused;
    } else {
      p.flags |= lt::torrent_flags::paused;
    }
    s->initial_peers.clear();
    if (initial_peers_csv && *initial_peers_csv) {
      parse_peers(initial_peers_csv, s->initial_peers);
    }
    p.peers = s->initial_peers;
    lt::error_code ec;
    s->th = s->ses->add_torrent(std::move(p), ec);
    if (ec) {
      set_err_code(errbuf, errlen, "add_torrent failed", ec);
      return -1;
    }
    s->seed_mode = seed_mode != 0;
    s->selective_zeroed = false;
    s->metadata_only_upload_mode = false;
    s->started = seed_mode != 0;
    if (seed_mode) {
      s->th.resume();
    } else {
      // A paused torrent is never hash-checked by libtorrent, so a leech
      // session finding existing data in save_path would wait forever for
      // the check. Apply the zero-priority vector while still paused (no
      // piece can be requested), then resume: nothing is downloaded until
      // the caller selects pieces, and the hash check runs immediately.
      auto ti = s->th.torrent_file();
      if (ti) {
        std::vector<lt::download_priority_t> zeros;
        zeros.reserve(static_cast<size_t>(ti->num_pieces()));
        for (int i = 0; i < ti->num_pieces(); ++i) {
          zeros.emplace_back(lt::dont_download);
        }
        s->th.prioritize_pieces(zeros);
        s->selective_zeroed = true;
        s->th.resume();
        s->started = true;
      } else {
        s->th.pause();
      }
    }
    return 0;
  } catch (std::exception const &e) {
    set_err(errbuf, errlen, e.what());
    return -1;
  } catch (...) {
    set_err(errbuf, errlen, "add_torrent failed: unknown error");
    return -1;
  }
}

int lt_session_add_magnet(LtSession *s, const char *uri, const char *save_path,
                          const char *initial_peers_csv, int metadata_only, char *errbuf,
                          size_t errlen) {
  try {
    if (!s || !s->ses) {
      set_err(errbuf, errlen, "invalid session");
      return -1;
    }
    lt::error_code ec;
    lt::add_torrent_params p = lt::parse_magnet_uri(std::string(uri ? uri : ""), ec);
    if (ec) {
      set_err_code(errbuf, errlen, "invalid magnet URI", ec);
      return -1;
    }
    p.save_path = save_path ? save_path : ".";
    // add_torrent_params defaults include `paused`, which a magnet must not
    // keep or it never connects to peers to fetch metadata.
    p.flags &= ~lt::torrent_flags::auto_managed;
    p.flags &= ~lt::torrent_flags::paused;
    if (metadata_only) {
      // Keep every file unselected when metadata arrives so no content piece
      // is fetched until the caller explicitly selects pieces.
#if LIBTORRENT_VERSION_NUM >= 20008
      p.flags |= lt::torrent_flags::default_dont_download;
#else
      // libtorrent 2.0.5 has no default_dont_download. upload_mode blocks
      // piece requests while still allowing metadata exchange; it is cleared
      // in lt_session_set_piece_priorities after the caller's explicit piece
      // selection is applied.
      p.flags |= lt::torrent_flags::upload_mode;
#endif
    }
    // Keep peers parsed from the magnet (x.pe) and append explicit ones.
    std::vector<lt::tcp::endpoint> extra;
    if (initial_peers_csv && *initial_peers_csv) {
      parse_peers(initial_peers_csv, extra);
    }
    p.peers.insert(p.peers.end(), extra.begin(), extra.end());
    s->initial_peers = p.peers;
    s->th = s->ses->add_torrent(std::move(p), ec);
    if (ec) {
      set_err_code(errbuf, errlen, "add_torrent failed", ec);
      return -1;
    }
    s->seed_mode = false;
    s->selective_zeroed = false;
#if LIBTORRENT_VERSION_NUM < 20008
    s->metadata_only_upload_mode = metadata_only != 0;
#else
    s->metadata_only_upload_mode = false;
#endif
    // A magnet has no metadata yet, so it cannot be paused without also
    // blocking metadata exchange, and the zero-priority vector needs the
    // piece count from that metadata. It stays unpaused; the caller's first
    // piece selection replaces the default priorities.
    s->started = true;
    return 0;
  } catch (std::exception const &e) {
    set_err(errbuf, errlen, e.what());
    return -1;
  } catch (...) {
    set_err(errbuf, errlen, "add_magnet failed: unknown error");
    return -1;
  }
}

int lt_session_is_listening(LtSession *s) {
  return (s && s->listening) ? 1 : 0;
}

int lt_session_is_checked(LtSession *s) {
  return (s && s->checked) ? 1 : 0;
}

void lt_session_tick(LtSession *s) {
  if (!s || !s->ses) return;
  try {
    drain_alerts(s);
  } catch (...) {
  }
}

int lt_session_pop_event(LtSession *s, LtEvent *out) {
  if (!s || s->events.empty()) return 0;
  if (out) *out = s->events.front();
  s->events.pop_front();
  return 1;
}

void lt_session_get_status(LtSession *s, LtStatus *out) {
  if (!out) return;
  std::memset(out, 0, sizeof(*out));
  if (!s || !s->th.is_valid()) return;
  try {
    lt::torrent_status st = s->th.status();
    out->has_metadata = st.has_metadata ? 1 : 0;
    out->total_wanted = st.total_wanted;
    out->total_wanted_done = st.total_wanted_done;
    out->total_payload_download = st.total_payload_download;
    out->total_payload_upload = st.total_payload_upload;
    out->num_peers = st.num_peers;
    out->download_rate = st.download_rate;
    out->error_code = st.errc.value();
    if (st.errc) {
      std::string m = st.errc.message();
      std::strncpy(out->error_msg, m.c_str(), sizeof(out->error_msg) - 1);
    } else if (!s->events.empty() && !s->last_error.empty()) {
      std::strncpy(out->error_msg, s->last_error.c_str(), sizeof(out->error_msg) - 1);
    }
    switch (st.state) {
    case lt::torrent_status::checking_files:
      out->state = 1;
      break;
    case lt::torrent_status::downloading_metadata:
      out->state = 2;
      break;
    case lt::torrent_status::downloading:
      out->state = 3;
      break;
    case lt::torrent_status::finished:
      out->state = 4;
      break;
    case lt::torrent_status::seeding:
      out->state = 5;
      break;
    default:
      out->state = 7;
      break;
    }
    if (auto ti = s->th.torrent_file()) {
      out->num_pieces = ti->num_pieces();
      out->piece_length = ti->piece_length();
      out->total_size = ti->total_size();
    }
  } catch (...) {
  }
}

int lt_session_set_piece_priorities(LtSession *s, const unsigned char *priorities, size_t n,
                                    char *errbuf, size_t errlen) {
  try {
    if (!s || !s->th.is_valid()) {
      set_err(errbuf, errlen, "no active torrent");
      return -1;
    }
    if (!s->th.status().has_metadata) {
      set_err(errbuf, errlen, "torrent metadata is not available yet");
      return -1;
    }
    auto ti = s->th.torrent_file();
    if (!ti) {
      set_err(errbuf, errlen, "torrent metadata is not available yet");
      return -1;
    }
    if (ti->num_pieces() != static_cast<int>(n)) {
      set_err(errbuf, errlen, "priority vector length does not match number of pieces");
      return -1;
    }
    // Only piece priorities are used. File priorities are left untouched:
    // changing them resets piece priorities asynchronously (file_prio_alert),
    // which would wipe out the explicit piece selection right after it.
    (void)ti;
    s->selective_zeroed = true;
    std::vector<lt::download_priority_t> vec;
    vec.reserve(n);
    for (size_t i = 0; i < n; ++i) {
      vec.emplace_back(static_cast<std::uint8_t>(priorities[i]));
    }
    s->th.prioritize_pieces(vec);
#if LIBTORRENT_VERSION_NUM < 20008
    // 2.0.5's metadata-only fallback starts in upload_mode; enable downloading
    // only after the requested piece priorities are in place.
    if (s->metadata_only_upload_mode) {
      s->th.unset_flags(lt::torrent_flags::upload_mode);
      s->metadata_only_upload_mode = false;
    }
#endif
    if (!s->started) {
      s->th.resume();
      s->started = true;
    }
    return 0;
  } catch (std::exception const &e) {
    set_err(errbuf, errlen, e.what());
    return -1;
  } catch (...) {
    set_err(errbuf, errlen, "set_piece_priorities failed: unknown error");
    return -1;
  }
}

int lt_session_have_piece(LtSession *s, int piece) {
  if (!s || !s->th.is_valid() || piece < 0) return 0;
  try {
    return s->th.have_piece(lt::piece_index_t(piece)) ? 1 : 0;
  } catch (...) {
    return 0;
  }
}

int lt_session_read_piece(LtSession *s, int piece, unsigned char **out, size_t *out_len,
                          char *errbuf, size_t errlen) {
  try {
    if (out) *out = nullptr;
    if (out_len) *out_len = 0;
    if (!s || !s->th.is_valid()) {
      set_err(errbuf, errlen, "no active torrent");
      return -1;
    }
    auto ti = s->th.torrent_file();
    if (!ti || piece < 0 || piece >= ti->num_pieces()) {
      set_err(errbuf, errlen, "piece index out of range");
      return -1;
    }
    s->th.read_piece(lt::piece_index_t(piece));
    ReadPieceCapture rp;
    rp.wanted = piece;
    auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(120);
    while (!rp.got) {
      drain_alerts(s, &rp);
      if (rp.got) break;
      if (std::chrono::steady_clock::now() > deadline) {
        set_err(errbuf, errlen, "timed out reading piece from storage");
        return -1;
      }
      s->ses->wait_for_alert(lt::milliseconds(25));
    }
    if (rp.error_code != 0) {
      set_err(errbuf, errlen, "read_piece failed: " + rp.error_msg);
      return -1;
    }
    size_t n = rp.data.size();
    if (out_len) *out_len = n;
    if (n > 0) {
      void *buf = std::malloc(n);
      if (!buf) {
        set_err(errbuf, errlen, "out of memory");
        return -1;
      }
      std::memcpy(buf, rp.data.data(), n);
      if (out) *out = static_cast<unsigned char *>(buf);
    }
    return 0;
  } catch (std::exception const &e) {
    set_err(errbuf, errlen, e.what());
    return -1;
  } catch (...) {
    set_err(errbuf, errlen, "read_piece failed: unknown error");
    return -1;
  }
}

int lt_session_num_files(LtSession *s) {
  if (!s || !s->th.is_valid()) return -1;
  try {
    auto ti = s->th.torrent_file();
    if (!ti) return -1;
    return ti->num_files();
  } catch (...) {
    return -1;
  }
}

int lt_session_file_name(LtSession *s, char *buf, size_t buflen) {
  if (!s || !s->th.is_valid()) return -1;
  try {
    auto ti = s->th.torrent_file();
    if (!ti || !buf || buflen == 0) return -1;
    return copy_string(buf, buflen, ti->files().file_path(lt::file_index_t(0)));
  } catch (...) {
    return -1;
  }
}

int lt_session_file_path(LtSession *s, int index, char *buf, size_t buflen) {
  if (!s || !s->th.is_valid()) return -1;
  try {
    auto ti = s->th.torrent_file();
    if (!ti || !buf || buflen == 0) return -1;
    lt::file_index_t fi(index);
    if (index < 0 || index >= ti->num_files()) return -1;
    return copy_string(buf, buflen, ti->files().file_path(fi));
  } catch (...) {
    return -1;
  }
}

long long lt_session_file_size(LtSession *s, int index) {
  if (!s || !s->th.is_valid()) return -1;
  try {
    auto ti = s->th.torrent_file();
    if (!ti || index < 0 || index >= ti->num_files()) return -1;
    return static_cast<long long>(ti->files().file_size(lt::file_index_t(index)));
  } catch (...) {
    return -1;
  }
}

int lt_session_piece_hashes_hex(LtSession *s, char *out, size_t outlen) {
  if (!s || !s->th.is_valid() || !out) return -1;
  try {
    auto ti = s->th.torrent_file();
    if (!ti) return -1;
    size_t need = static_cast<size_t>(ti->num_pieces()) * 41 + 1;
    if (outlen < need) return -1;
    write_piece_hashes(*ti, out);
    return 0;
  } catch (...) {
    return -1;
  }
}

int lt_session_torrent_name(LtSession *s, char *buf, size_t buflen) {
  if (!s || !s->th.is_valid() || !buf || buflen == 0) return -1;
  try {
    auto ti = s->th.torrent_file();
    if (!ti) return -1;
    return copy_string(buf, buflen, ti->name());
  } catch (...) {
    return -1;
  }
}

int lt_session_info_hash_hex(LtSession *s, char *buf, size_t buflen) {
  if (!s || !s->th.is_valid() || !buf || buflen < 41) return -1;
  try {
    auto ti = s->th.torrent_file();
    if (!ti) return -1;
    copy_hex(buf, buflen, info_hash_hex_of(*ti));
    return 0;
  } catch (...) {
    return -1;
  }
}

int lt_session_fingerprint_hex(LtSession *s, char *buf, size_t buflen) {
  if (!s || !s->th.is_valid() || !buf || buflen < 65) return -1;
  try {
    auto ti = s->th.torrent_file();
    if (!ti) return -1;
    copy_hex(buf, buflen, fingerprint_hex_of(*ti));
    return 0;
  } catch (...) {
    return -1;
  }
}

void lt_session_reconnect_peers(LtSession *s) {
  if (!s || !s->th.is_valid()) return;
  try {
    if (s->th.status().num_peers > 0) return;
    // When a selective torrent briefly completed all currently wanted pieces
    // it went through "finished" and dropped its peers. Clear the stale peer
    // bookkeeping (which would otherwise suppress reconnect attempts) before
    // re-adding explicit peers / letting discovery find fresh ones.
    s->th.clear_peers();
    for (auto const &ep : s->initial_peers) {
      try {
        s->th.connect_peer(ep, lt::peer_info::tracker);
      } catch (...) {
      }
    }
  } catch (...) {
  }
}

void lt_session_pause(LtSession *s) {
  if (!s || !s->th.is_valid()) return;
  try {
    s->th.pause();
  } catch (...) {
  }
}

void lt_session_resume(LtSession *s) {
  if (!s || !s->th.is_valid()) return;
  try {
    s->th.resume();
  } catch (...) {
  }
}

int lt_create_torrent(const char *file_path, unsigned int piece_size, unsigned char **out_data,
                      size_t *out_len, char *errbuf, size_t errlen) {
  try {
    if (!file_path || !out_data || !out_len) {
      set_err(errbuf, errlen, "invalid arguments");
      return -1;
    }
    std::filesystem::path fp(file_path);
    std::error_code fec;
    auto size = std::filesystem::file_size(fp, fec);
    if (fec) {
      set_err(errbuf, errlen, "cannot stat file: " + fec.message());
      return -1;
    }
    std::string name = fp.filename().string();
#if LIBTORRENT_VERSION_NUM >= 20100
    std::vector<lt::create_file_entry> files;
    files.emplace_back(name, static_cast<std::int64_t>(size));
    lt::create_torrent ct(std::move(files), static_cast<int>(piece_size),
                          lt::create_torrent::v1_only);
#else
    lt::file_storage files;
    files.add_file(name, static_cast<std::int64_t>(size));
    lt::create_torrent ct(files, static_cast<int>(piece_size),
                          lt::create_torrent::v1_only);
#endif
    ct.set_creator("gameup");
    std::string parent = fp.parent_path().string();
    if (parent.empty()) parent = ".";
    lt::set_piece_hashes(ct, parent);
    lt::entry e = ct.generate();
    std::vector<char> bytes;
    lt::bencode(std::back_inserter(bytes), e);
    void *buf = std::malloc(bytes.size());
    if (!buf) {
      set_err(errbuf, errlen, "out of memory");
      return -1;
    }
    std::memcpy(buf, bytes.data(), bytes.size());
    *out_data = static_cast<unsigned char *>(buf);
    *out_len = bytes.size();
    return 0;
  } catch (std::exception const &e) {
    set_err(errbuf, errlen, e.what());
    return -1;
  } catch (...) {
    set_err(errbuf, errlen, "create_torrent failed: unknown error");
    return -1;
  }
}

int lt_create_torrent_from_files(const char *const *paths, size_t count, const char *base_dir,
                                 unsigned int piece_size, unsigned char **out_data, size_t *out_len,
                                 char *errbuf, size_t errlen) {
  try {
    if (!paths || count == 0 || !out_data || !out_len) {
      set_err(errbuf, errlen, "invalid arguments");
      return -1;
    }
    std::string base = (base_dir && *base_dir) ? base_dir : ".";
#if LIBTORRENT_VERSION_NUM >= 20100
    std::vector<lt::create_file_entry> files;
    files.reserve(count);
#else
    lt::file_storage files;
    files.reserve(static_cast<int>(count));
#endif
    for (size_t i = 0; i < count; ++i) {
      if (!paths[i] || !*paths[i]) {
        set_err(errbuf, errlen, "empty file path");
        return -1;
      }
      std::filesystem::path rel(paths[i]);
      std::error_code fec;
      auto size = std::filesystem::file_size(std::filesystem::path(base) / rel, fec);
      if (fec) {
        set_err(errbuf, errlen, std::string("cannot stat file ") + paths[i] + ": " + fec.message());
        return -1;
      }
#if LIBTORRENT_VERSION_NUM >= 20100
      files.emplace_back(std::string(paths[i]), static_cast<std::int64_t>(size));
#else
      lt::error_code aec;
      files.add_file(aec, std::string(paths[i]), static_cast<std::int64_t>(size));
      if (aec) {
        set_err(errbuf, errlen, std::string("failed to add file ") + paths[i] + ": " + aec.message());
        return -1;
      }
#endif
    }
#if LIBTORRENT_VERSION_NUM >= 20100
    lt::create_torrent ct(std::move(files), static_cast<int>(piece_size),
                          lt::create_torrent::v1_only);
#else
    lt::create_torrent ct(files, static_cast<int>(piece_size),
                          lt::create_torrent::v1_only);
#endif
    ct.set_creator("gameup");
    lt::error_code ec;
    lt::set_piece_hashes(ct, base, ec);
    if (ec) {
      set_err(errbuf, errlen, "failed to hash files: " + ec.message());
      return -1;
    }
    lt::entry e = ct.generate();
    std::vector<char> bytes;
    lt::bencode(std::back_inserter(bytes), e);
    void *buf = std::malloc(bytes.size());
    if (!buf) {
      set_err(errbuf, errlen, "out of memory");
      return -1;
    }
    std::memcpy(buf, bytes.data(), bytes.size());
    *out_data = static_cast<unsigned char *>(buf);
    *out_len = bytes.size();
    return 0;
  } catch (std::exception const &e) {
    set_err(errbuf, errlen, e.what());
    return -1;
  } catch (...) {
    set_err(errbuf, errlen, "create_torrent_from_files failed: unknown error");
    return -1;
  }
}

int lt_torrent_info_hash_hex(const unsigned char *data, size_t len, char *buf, size_t buflen,
                             char *errbuf, size_t errlen) {
  try {
    if (!buf || buflen < 41) {
      set_err(errbuf, errlen, "output buffer too small");
      return -1;
    }
    lt::add_torrent_params p;
    if (!load_torrent_info(data, len, errbuf, errlen, p)) return -1;
    copy_hex(buf, buflen, info_hash_hex_of(*p.ti));
    return 0;
  } catch (std::exception const &e) {
    set_err(errbuf, errlen, e.what());
    return -1;
  } catch (...) {
    set_err(errbuf, errlen, "info hash failed: unknown error");
    return -1;
  }
}

int lt_torrent_fingerprint_hex(const unsigned char *data, size_t len, char *buf, size_t buflen,
                               char *errbuf, size_t errlen) {
  try {
    if (!buf || buflen < 65) {
      set_err(errbuf, errlen, "output buffer too small");
      return -1;
    }
    lt::add_torrent_params p;
    if (!load_torrent_info(data, len, errbuf, errlen, p)) return -1;
    copy_hex(buf, buflen, fingerprint_hex_of(*p.ti));
    return 0;
  } catch (std::exception const &e) {
    set_err(errbuf, errlen, e.what());
    return -1;
  } catch (...) {
    set_err(errbuf, errlen, "fingerprint failed: unknown error");
    return -1;
  }
}

int lt_torrent_shape(const unsigned char *data, size_t len, int *out_num_pieces,
                     int *out_piece_length, long long *out_total_size, char *errbuf,
                     size_t errlen) {
  try {
    lt::add_torrent_params p;
    if (!load_torrent_info(data, len, errbuf, errlen, p)) return -1;
    if (out_num_pieces) *out_num_pieces = p.ti->num_pieces();
    if (out_piece_length) *out_piece_length = p.ti->piece_length();
    if (out_total_size) *out_total_size = static_cast<long long>(p.ti->total_size());
    return 0;
  } catch (std::exception const &e) {
    set_err(errbuf, errlen, e.what());
    return -1;
  } catch (...) {
    set_err(errbuf, errlen, "torrent shape failed: unknown error");
    return -1;
  }
}

int lt_torrent_piece_hashes_hex(const unsigned char *data, size_t len, char *out, size_t outlen,
                                char *errbuf, size_t errlen) {
  try {
    if (!out) {
      set_err(errbuf, errlen, "invalid arguments");
      return -1;
    }
    lt::add_torrent_params p;
    if (!load_torrent_info(data, len, errbuf, errlen, p)) return -1;
    size_t need = static_cast<size_t>(p.ti->num_pieces()) * 41 + 1;
    if (outlen < need) {
      set_err(errbuf, errlen, "output buffer too small");
      return -1;
    }
    write_piece_hashes(*p.ti, out);
    return 0;
  } catch (std::exception const &e) {
    set_err(errbuf, errlen, e.what());
    return -1;
  } catch (...) {
    set_err(errbuf, errlen, "piece hashes failed: unknown error");
    return -1;
  }
}

int lt_sha1_hex(const unsigned char *data, size_t len, char *buf, size_t buflen, char *errbuf,
                size_t errlen) {
  try {
    if (!buf || buflen < 41) {
      set_err(errbuf, errlen, "output buffer too small");
      return -1;
    }
    lt::hasher h;
    size_t offset = 0;
    while (offset < len) {
      size_t chunk = len - offset;
      if (chunk > static_cast<size_t>(INT_MAX)) chunk = INT_MAX;
      h.update(reinterpret_cast<char const *>(data + offset), static_cast<int>(chunk));
      offset += chunk;
    }
    lt::sha1_hash digest = h.final();
    copy_hex(buf, buflen, hex_lower(digest.data(), 20));
    return 0;
  } catch (std::exception const &e) {
    set_err(errbuf, errlen, e.what());
    return -1;
  } catch (...) {
    set_err(errbuf, errlen, "sha1 failed: unknown error");
    return -1;
  }
}

int lt_sha256_file_hex(const char *path, char *buf, size_t buflen, char *errbuf, size_t errlen) {
  try {
    if (!path || !buf || buflen < 65) {
      set_err(errbuf, errlen, "invalid arguments or output buffer too small");
      return -1;
    }
    std::ifstream in(std::filesystem::path(path), std::ios::binary);
    if (!in) {
      set_err(errbuf, errlen, std::string("cannot open file: ") + path);
      return -1;
    }
    lt::hasher256 h;
    std::vector<char> chunk(64 * 1024);
    while (in) {
      in.read(chunk.data(), static_cast<std::streamsize>(chunk.size()));
      std::streamsize n = in.gcount();
      if (n > 0) {
        h.update(lt::span<char const>(chunk.data(), static_cast<std::ptrdiff_t>(n)));
      }
    }
    if (in.bad()) {
      set_err(errbuf, errlen, std::string("error reading file: ") + path);
      return -1;
    }
    lt::sha256_hash digest = h.final();
    copy_hex(buf, buflen, hex_lower(digest.data(), digest.size()));
    return 0;
  } catch (std::exception const &e) {
    set_err(errbuf, errlen, e.what());
    return -1;
  } catch (...) {
    set_err(errbuf, errlen, "sha256 failed: unknown error");
    return -1;
  }
}

void lt_free(void *p) { std::free(p); }

} // extern "C"
