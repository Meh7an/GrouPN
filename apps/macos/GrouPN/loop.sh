#!/bin/bash
# loop.sh HELPER BUNDLE SECONDS: runs the built tests again and again. The first run still going
# after LIMIT seconds is sampled, printed and stopped.
set -u
helper=$1 bundle=$2 until=$((SECONDS + $3))
limit=${LIMIT:-20}
out=$(mktemp -d)
# Set here, since macOS drops DYLD_ variables when it starts bash.
platform=$(xcode-select -p)/Platforms/MacOSX.platform/Developer
export DYLD_FRAMEWORK_PATH=$platform/Library/Frameworks:$platform/Library/PrivateFrameworks
export DYLD_LIBRARY_PATH=$platform/usr/lib
runs=0
while [ $SECONDS -lt $until ]; do
    "$helper" --test-bundle-path "$bundle" --testing-library swift-testing "$bundle" >"$out/run.log" 2>&1 &
    pid=$!
    begun=$SECONDS
    while kill -0 $pid 2>/dev/null && [ $((SECONDS - begun)) -lt "$limit" ]; do
        sleep 0.1
    done
    runs=$((runs + 1))
    if kill -0 $pid 2>/dev/null; then
        echo "HUNG on run $runs"
        sample $pid 2 -file "$out/stacks.txt" >/dev/null 2>&1
        kill -9 $pid
        wait $pid 2>/dev/null
        echo "--- the last lines it printed"
        tail -15 "$out/run.log"
        echo "--- where every thread was"
        sed -n '/^Call graph/,/^Binary Images/p' "$out/stacks.txt"
        exit 1
    fi
    if ! wait $pid; then
        echo "FAILED on run $runs"
        tail -40 "$out/run.log"
        exit 1
    fi
done
echo "$runs runs, no hang"
