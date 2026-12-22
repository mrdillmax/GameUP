# Sharing between two machines over ZeroTier

This walkthrough sends files from one GameUP machine to another over a
ZeroTier virtual LAN, with no central tracker and no public internet exposure.
Addresses below are examples; substitute your own ZeroTier managed IPs.

## 1. Put both machines on the same ZeroTier network

1. Install ZeroTier on the sender and receiver, join the same network, and
   authorize both members in the ZeroTier controller.
2. Find each machine's ZeroTier address and managed IPv4 address (for example
   with `ip addr show` on Linux, `ipconfig` on Windows, or
   `zerotier-cli listnetworks`). For this walkthrough assume:
   - sender: `10.147.20.10`
   - receiver: `10.147.20.11`
3. Check basic reachability from each side:

   ```sh
   ping 10.147.20.10
   ```

4. Allow the GameUP listen port (default TCP `6881`, or the port you pass with
   `--port`) through the sender's host firewall:
   - Linux (ufw): `sudo ufw allow 6881/tcp`
   - Linux (firewalld):
     `sudo firewall-cmd --add-port=6881/tcp --permanent && sudo firewall-cmd --reload`
   - Windows: add an inbound Defender Firewall rule for TCP port 6881.
   - macOS: allow incoming connections for the GameUP binary/terminal, or add
     a firewall rule for TCP 6881.

   ZeroTier's virtual interface normally has no extra filtering, but the host
   firewall still applies to the listening socket. Open the receiver's firewall
   only if you also want it to seed.

## 2. Sender: share a folder directly

Folders are shared as one multi-file torrent built from the selected files; no
temporary archive or snapshot is created. Every entry is selected by default;
use `--exclude` for files or folders to omit from the torrent entirely.

```sh
gameup share "/path/to/My Folder" \
  --peer-ip 10.147.20.10 \
  --port 6881 \
  --exclude "cache" \
  --exclude "logs/latest.txt"
```

`--peer-ip` is the address written into the share code. Always pass your
ZeroTier IP for a VPN share: auto-detection picks the normal route's local
address and can choose the wrong interface. The command prints the one-line
share code plus separate lines for the share name, info-hash, peer address,
and SHA-256 fingerprint, then seeds until `Ctrl+C`.

```text
Share code: gameup://share/1/<base64url payload>
Info-hash: <40 hex characters>
Peer address: 10.147.20.10:6881
SHA-256 fingerprint: <64 hex characters>
```

Copy the entire `Share code:` line to the receiver. `--output share.torrent`
also saves the generated `.torrent`, and `--no-seed` builds the code without
seeding. DHT and local peer discovery are off by default; add `--dht` and/or
`--lsd` only when you intentionally want public-discovery peers.

The TUI and GUI also have a **Share** menu entry: type the folder, review the
exclusion tree, and press **Start sharing**. Their status pages show the same
share code, info-hash, peer address, fingerprint, and live seeding status.
The TUI copies the code with `c` (OSC 52); the GUI has **Copy** buttons. The
TUI/GUI sender uses port `6881` and the auto-detected local IPv4, so on a
ZeroTier-only network generate the code with `--peer-ip` from the CLI and give
that share code to the receiver (they can still paste it into the TUI/GUI).

## 3. Receiver: apply from the share code

First wait until the sender prints its share code (and verify the peer port is
reachable from the receiver: `nc -vz 10.147.20.10 6881`).

```sh
# Preview changes, deletions, and disk impact without touching the target
gameup plan --share-code 'gameup://share/1/...' \
  --target-dir "/path/to/Target"

# Apply the update (confirm deletions explicitly, or choose --keep paths)
gameup update --share-code 'gameup://share/1/...' \
  --target-dir "/path/to/Target" \
  --confirm-delete
```

The receiver fetches torrent metadata from the peer named in the share code,
checks the info-hash and SHA-256 fingerprint before touching the target, hashes
local files over the same piece layout, downloads only differing pieces, and
writes changed files atomically. Local files absent from the shared file list
are listed in the C4 deletion warning and kept if you pass `--keep` or select
them as kept in the TUI/GUI plan screen. Add `--peer 10.147.20.10:6881` if you
need an extra peer address in addition to the one in the code.

In the TUI choose **Update** (or **Install**) and press `Tab` until the
**Share code** source tab is selected; in the GUI click the **Share code**
source-type tab. Paste the `gameup://share/1/...` code, continue to the target
and options, and plan/run as usual.

## 4. Sharing a single archive

For a `.zip`, `.7z`, or `.rar` file, use the archive torrent path:

```sh
# Sender
gameup create-torrent game.zip
gameup seed game.zip --port 6881

# Receiver
gameup plan --torrent game.zip.torrent --peer 10.147.20.10:6881 \
  --target-dir "/path/to/Target"
gameup update --torrent game.zip.torrent --peer 10.147.20.10:6881 \
  --target-dir "/path/to/Target" --confirm-delete
```

ZIP updates stay selective; 7z/RAR use the clean reinstall path.

## Troubleshooting

- **Metadata timeout / connection refused:** check both ZeroTier IPs, the
  sender's firewall rule for TCP 6881, and that the sender printed its share
  code (it is listening by then). Test with `nc -vz <sender-ip> 6881`.
- **Sender's share code has the wrong IP:** regenerate it with `--peer-ip
  <ZeroTier IP>` (and `--port` if 6881 is busy).
- **Fingerprint mismatch:** the code and the fetched metadata disagree; the
  receiver stops before changing the target. Copy a fresh share code from the
  sender and check that no one modified the folder while sharing.
- **DHT/LSD:** leave both off on a private VPN. Use `--dht` only when the other
  person is reachable over the public internet through a tracker/DHT.
