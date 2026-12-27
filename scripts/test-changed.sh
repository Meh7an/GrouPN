#!/bin/sh
# Runs the tests of every part that changed since BASE and of every crate that depends on one,
# tests' own dependencies included. For before a push: a changed crate can break the tests of
# another one that was not touched. CI still runs everything on every system.
# Usage: scripts/test-changed.sh [--list] [BASE]
#   --list  says what it would run, and runs nothing
#   BASE    the commit to compare with; by default where this branch left origin/main
# Uncommitted and new files count. A part whose tool is missing here is named at the end.
set -eu

usage="usage: scripts/test-changed.sh [--list] [BASE]"
repo=$(cd "$(dirname "$0")/.." && pwd)
cd "$repo"

fail() {
    echo "test-changed: $*" >&2
    exit 1
}

list=false
base=
for word in "$@"; do
    case $word in
        --list) list=true ;;
        -*) fail "$usage" ;;
        *)
            [ -z "$base" ] || fail "$usage"
            base=$word
            ;;
    esac
done
[ -n "$base" ] || base=$(git merge-base origin/main HEAD) || fail "origin/main is not known here"
git rev-parse --verify --quiet "$base^{commit}" >/dev/null || fail "$base is not a commit"

# The crate a manifest names.
crate_of() {
    awk '/^name = / { gsub(/"/, "", $3); print $3; exit }' "$1"
}

# One line per part a changed file belongs to: `crate NAME`, or `all`, `swift`, `csharp` and
# `android`. Files outside a crate that a crate's code or tests include are listed by hand.
parts_of() {
    case $1 in
        Cargo.toml | Cargo.lock | rust-toolchain.toml | vendor/*) echo all ;;
        proto/*) printf '%s\n' "crate contract" swift csharp ;;
        packaging/linux/groupn/* | packaging/macos/scripts/*) echo "crate agent" ;;
        packaging/linux/server/*) echo "crate server" ;;
        packaging/release/*) printf '%s\n' "crate groupn" "crate update-core" ;;
        apps/macos/*) echo swift ;;
        apps/windows/*) echo csharp ;;
    esac
    case $1 in
        # Rust's copy of the contract is compared with Swift's.
        apps/macos/AgentContract/*) echo "crate contract" ;;
        apps/android/*) echo android ;;
    esac
    dir=$(dirname "$1")
    while [ "$dir" != . ]; do
        if [ -f "$dir/Cargo.toml" ]; then
            case $dir in
                vendor/*) ;;
                *) echo "crate $(crate_of "$dir/Cargo.toml")" ;;
            esac
            break
        fi
        dir=$(dirname "$dir")
    done
}

# The workspace's crates that need `$1`, itself included.
dependents() {
    tree=$(cargo tree --workspace --invert "$1" --edges normal,build,dev --target all \
        --prefix none --locked) || return 1
    printf '%s\n' "$tree" |
        awk -v at="($repo/" 'index($0, at) && !index($0, at "vendor/") { print $1 }'
}

changed=$({
    git diff --name-only "$base" --
    git ls-files --others --exclude-standard
} | sort -u)
[ -n "$changed" ] || fail "nothing changed since $base"

parts=$(printf '%s\n' "$changed" | while IFS= read -r file; do parts_of "$file"; done | sort -u)
has() {
    printf '%s\n' "$parts" | grep -qx "$1"
}

if has all; then
    crates=
else
    found=$(for crate in $(printf '%s\n' "$parts" | awk '$1 == "crate" { print $2 }'); do
        dependents "$crate" || exit 1
    done) || fail "cargo tree failed"
    crates=$(printf '%s\n' "$found" | sort -u)
fi
android=false
if has android || has all || printf '%s\n' "$crates" | grep -qx mobile-core; then
    android=true
fi

skipped=
# Runs one part's tests in `$2`, or says that `$3` is missing.
run() {
    name=$1 dir=$2 tool=$3
    shift 3
    echo "== $name: $*"
    if $list; then
        return
    fi
    if ! command -v "$tool" >/dev/null 2>&1; then
        skipped="$skipped $name($tool)"
        return
    fi
    (cd "$dir" && "$@") || fail "$name failed"
}

if has all; then
    run rust . cargo cargo test --locked --workspace
elif [ -n "$crates" ]; then
    set --
    for crate in $crates; do
        set -- "$@" -p "$crate"
    done
    run rust . cargo cargo test --locked "$@"
fi
if has swift; then
    run swift-contract apps/macos/AgentContract swift swift test
    run swift apps/macos/GrouPN swift swift test
fi
if has csharp; then
    # The WinUI app itself builds on Windows only.
    run csharp apps/windows dotnet dotnet test ViewModels.Tests
fi
if $android; then
    run android apps/android java sh gradlew :app:testApkDebugUnitTest
fi

[ -z "$skipped" ] || echo "NOT RUN, the tool is missing:$skipped"
$list || echo "done"
