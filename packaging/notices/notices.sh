#!/bin/sh
# Third-party notices for the installers.
# Usage: packaging/notices/notices.sh generate | check | common OUT
#   generate  rewrites rust.txt with cargo-about 0.9.3 and about.toml, stamped with the
#             third-party entries of Cargo.lock (cargo install cargo-about --version 0.9.3
#             --locked --features cli)
#   check     fails when Cargo.lock's third-party entries no longer match rust.txt's stamp
#   common    writes OUT: the part every installer carries, the shoes notice and rust.txt;
#             build-pkg.sh adds the macOS parts, and build.ps1 builds the same in PowerShell
set -eu

usage="usage: notices.sh generate | check | common OUT"
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
rust="$here/rust.txt"

fail() {
    echo "notices: $*" >&2
    exit 1
}

# The name, version and source of every Cargo.lock package that comes from a registry or git.
stamp() {
    awk '
        /^\[\[package\]\]/ { name = ""; version = "" }
        /^name = / { name = $3 }
        /^version = / { version = $3 }
        /^source = / { print name, version, $3 }
    ' "$repo/Cargo.lock" | {
        if command -v sha256sum >/dev/null; then sha256sum; else shasum -a 256; fi
    } | awk '{ print $1 }'
}

check() {
    [ -f "$rust" ] || fail "no $rust: run notices.sh generate"
    expected="Cargo.lock stamp: $(stamp)"
    awk 'NR == 2' "$rust" | grep -qx "$expected" ||
        fail "rust.txt is older than Cargo.lock: run packaging/notices/notices.sh generate"
}

case "${1:-}" in
    generate)
        cargo about --version | grep -qx 'cargo-about 0.9.3' || fail "needs cargo-about 0.9.3"
        body=$(mktemp)
        trap 'rm -f "$body"' EXIT
        (cd "$repo" && cargo about generate --workspace --locked --fail -c about.toml \
            -o "$body" "$here/about.hbs")
        {
            printf 'Third-party Rust crates in GrouPN\n'
            printf 'Cargo.lock stamp: %s\n\n' "$(stamp)"
            cat "$body"
        } >"$rust"
        echo "wrote $rust"
        ;;
    check)
        check
        echo "rust.txt matches Cargo.lock"
        ;;
    common)
        out=${2:?$usage}
        check
        {
            printf 'GrouPN third-party notices\n\n'
            printf 'GrouPN is licensed under MIT OR Apache-2.0 (LICENSE-MIT, LICENSE-APACHE).\n'
            printf 'It contains or links the third-party work below.\n\n'
            printf '================================================================================\n'
            cat "$repo/transport/THIRD-PARTY.md"
            printf '\n================================================================================\n'
            cat "$rust"
        } >"$out"
        ;;
    *)
        echo "$usage" >&2
        exit 2
        ;;
esac
