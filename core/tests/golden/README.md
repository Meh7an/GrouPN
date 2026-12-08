# Golden fixtures

Everything here is fake: every key is one byte repeated (so no public key matches its private
key), the UUIDs are patterns, the CDN PEMs are placeholders, the addresses are documentation
ranges and the domains are `example.*`.

## `gen-py/`: gen.py's own output

Each case is one run of gen.py, the generator GrouPN replaced (blob `0cb3bf72`, commit
`8d0ea85`, the server's copy), against a fake `state.json`, laid out as its `out/` folder:

- `base`: two nodes and two phones, no subnets, the CDN off while the state still holds CDN
  keys;
- `cdn-edge-subnets`: the CDN on with an edge address, two nodes publishing subnets, one phone;
- `cdn-no-edge-no-apps`: the CDN on without an edge, no phones, MTUs 1420 and 1280, and an
  orphan client left in the state.

`input.json` is the case's edit block in the shared types (`ServerSettings` and the `CLIENTS`
list as `Peer`s). `state.json` is both the input and gen.py's write-back, which left it
unchanged. `MODES` lists every file gen.py wrote with its permissions.

How they were made (outside this repo, in `~/Files/groupn-m2.1/golden/` on royalmac): a harness
loads gen.py unchanged, sets its edit-block globals, `OUT` and `STATE`, and calls `main()`, with
a stub `sing-box` first on PATH that answers only `generate rand --hex 8` (gen.py asks for a
CDN path even when the state has one, and drops the answer) and refuses every other call:

    PATH=stub:$PATH python3 -I harness.py gen.py cases/<case>.json runs/<case>

One change was made to that output afterwards (2026-12-08): GrouPN's names for the hub's
config folder (`/etc/groupn`), the CDN firewall's iptables chain (`GROUPN_CDN`) and the macOS
installer's launchd labels, folder and logs (`groupn.*`). Every other byte is gen.py's, and
`gen_py.rs` checks the rendering against these files byte for byte and mode for mode.

gen.py is retired at M7.3, so these files are frozen.

## `rules/`: reviewed snapshots

What gen.py never wrote: the routing rules applied to the sing-box profiles (`rules/sing-box/`,
for a node and a phone with both lists, *always* only and *never* only), the node router's rule
set in each state (`rules/router/`), and the transport config (`rules/transport/`). They are
made by `overlay-core` itself and were checked by hand; after an intended change, rewrite them
with `OVERLAY_CORE_BLESS=1 cargo test -p overlay-core --test rules` and review the diff.
