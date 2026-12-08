#!/bin/sh
# Prints the release notes for TAG: notes.md with the version and tag filled in, then the
# commits since the previous release tag. Test tags never count as a previous release.
# Usage: packaging/release/notes.sh TAG VERSION TEST(true|false)
set -eu

here=$(cd "$(dirname "$0")" && pwd)
tag=${1:?usage: notes.sh TAG VERSION TEST}
version=${2:?usage: notes.sh TAG VERSION TEST}
test=${3:?usage: notes.sh TAG VERSION TEST}

if [ "$test" = true ]; then
    echo "A dry run of the release workflow, not for use. This release and its tag are deleted"
    echo "after the check."
    echo
fi

sed -e "s/{version}/$version/g" -e "s/{tag}/$tag/g" "$here/notes.md"

previous=$(git describe --tags --abbrev=0 --match 'v[0-9]*' --exclude '*-test.*' "$tag^" \
    2>/dev/null || true)
echo
if [ -z "$previous" ]; then
    echo "## Changes"
    echo
    echo "The first release."
else
    echo "## Changes since $previous"
    echo
    git log --no-merges --format='- %s (%h)' "$previous..$tag"
fi
