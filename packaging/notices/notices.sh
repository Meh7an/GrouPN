#!/bin/sh
# Third-party notices for the installers.
# Usage: packaging/notices/notices.sh generate | check | common OUT | android OUT
#   generate  rewrites rust.txt with cargo-about 0.9.3 and about.toml, stamped with the
#             third-party entries of Cargo.lock (cargo install cargo-about --version 0.9.3
#             --locked --features cli)
#   check     fails when Cargo.lock's third-party entries no longer match rust.txt's stamp,
#             or when android.txt leaves out a library of the Android version catalog
#   common    writes OUT: the part every installer carries, the shoes notice and rust.txt;
#             build-pkg.sh adds the macOS parts, and build.ps1 builds the same in PowerShell
#   android   writes OUT: the common part, android.txt, the Apache License 2.0 and Lucide's
#             license, for the Android app's assets
set -eu

usage="usage: notices.sh generate | check | common OUT | android OUT"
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

# Every library of the Android version catalog, as group:name, must appear in android.txt.
check_android() {
    awk -F'"' '/^[a-z0-9-]+ = \{ *group = / { print $2 ":" $4 }' \
        "$repo/apps/android/gradle/libs.versions.toml" | while read -r library; do
        grep -qF "$library" "$here/android.txt" || fail "android.txt does not name $library"
    done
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
        check_android
        echo "android.txt names every library in the version catalog"
        ;;
    android)
        out=${2:?$usage}
        sh "$0" common "$out"
        {
            printf '\n================================================================================\n'
            cat "$here/android.txt"
            printf '\n================================================================================\n'
            cat "$repo/LICENSE-APACHE"
            printf '\n================================================================================\n'
            printf 'Lucide (https://github.com/lucide-icons/lucide)\n\n'
            cat "$here/lucide.txt"
        } >>"$out"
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
