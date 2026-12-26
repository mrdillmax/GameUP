#ifndef GAMEUP_LT_SHIM_H
#define GAMEUP_LT_SHIM_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct LtSession LtSession;

typedef struct LtStatus {
  int state; /* 0=invalid 1=checking 2=metadata 3=downloading 4=finished 5=seeding 6=allocating 7=other */
  int has_metadata;
  int num_pieces;
  int piece_length;
  long long total_size;
  long long total_wanted;
  long long total_wanted_done;
  long long total_payload_download;
  long long total_payload_upload;
  int num_peers;
  int download_rate;
  int error_code;
  char error_msg[256];
} LtStatus;

typedef struct LtEvent {
  int kind; /* 1=metadata_received 2=piece_finished 3=torrent_finished 4=torrent_error 5=file_error 6=metadata_failed */
  int value; /* piece index or error code */
} LtEvent;

LtSession *lt_session_new(unsigned short listen_port, int enable_dht, int enable_lsd,
                          int enable_upnp, int download_limit, int upload_limit,
                          int max_connections, char *errbuf, size_t errlen);
void lt_session_free(LtSession *s);
int lt_session_get_network(LtSession *s, int *out_download_limit, int *out_upload_limit,
                           int *out_max_connections, unsigned short *out_listen_port,
                           char *errbuf, size_t errlen);

int lt_session_add_torrent(LtSession *s, const unsigned char *data, size_t len,
                           const char *save_path, int seed_mode, const char *initial_peers_csv,
                           char *errbuf, size_t errlen);
int lt_session_add_magnet(LtSession *s, const char *uri, const char *save_path,
                          const char *initial_peers_csv, int metadata_only, char *errbuf,
                          size_t errlen);

int lt_session_is_listening(LtSession *s);
int lt_session_is_checked(LtSession *s);
void lt_session_tick(LtSession *s);
int lt_session_pop_event(LtSession *s, LtEvent *out);
void lt_session_get_status(LtSession *s, LtStatus *out);
int lt_session_set_piece_priorities(LtSession *s, const unsigned char *priorities, size_t n,
                                    char *errbuf, size_t errlen);
int lt_session_have_piece(LtSession *s, int piece);
int lt_session_read_piece(LtSession *s, int piece, unsigned char **out, size_t *out_len,
                          char *errbuf, size_t errlen);
int lt_session_num_files(LtSession *s);
int lt_session_file_name(LtSession *s, char *buf, size_t buflen);
int lt_session_file_path(LtSession *s, int index, char *buf, size_t buflen);
long long lt_session_file_size(LtSession *s, int index);
int lt_session_piece_hashes_hex(LtSession *s, char *out, size_t outlen);
int lt_session_torrent_name(LtSession *s, char *buf, size_t buflen);
int lt_session_info_hash_hex(LtSession *s, char *buf, size_t buflen);
int lt_session_fingerprint_hex(LtSession *s, char *buf, size_t buflen);
void lt_session_reconnect_peers(LtSession *s);
void lt_session_pause(LtSession *s);
void lt_session_resume(LtSession *s);

int lt_create_torrent(const char *file_path, unsigned int piece_size, unsigned char **out_data,
                      size_t *out_len, char *errbuf, size_t errlen);
int lt_create_torrent_from_files(const char *const *paths, size_t count, const char *base_dir,
                                 unsigned int piece_size, unsigned char **out_data, size_t *out_len,
                                 char *errbuf, size_t errlen);
int lt_torrent_info_hash_hex(const unsigned char *data, size_t len, char *buf, size_t buflen,
                             char *errbuf, size_t errlen);
int lt_torrent_fingerprint_hex(const unsigned char *data, size_t len, char *buf, size_t buflen,
                               char *errbuf, size_t errlen);
int lt_torrent_shape(const unsigned char *data, size_t len, int *out_num_pieces,
                     int *out_piece_length, long long *out_total_size, char *errbuf, size_t errlen);
int lt_torrent_piece_hashes_hex(const unsigned char *data, size_t len, char *out, size_t outlen,
                                char *errbuf, size_t errlen);
int lt_sha1_hex(const unsigned char *data, size_t len, char *buf, size_t buflen, char *errbuf,
                size_t errlen);
int lt_sha256_file_hex(const char *path, char *buf, size_t buflen, char *errbuf, size_t errlen);
void lt_free(void *p);

#ifdef __cplusplus
}
#endif

#endif
