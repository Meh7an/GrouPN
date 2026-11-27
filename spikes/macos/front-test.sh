#!/bin/sh
# Opens the running menu-bar app's main window ROUNDS times, each time with another app made
# active first, through the app's test hook, and counts the rounds where the window ended up
# key, on top and in the frontmost app. Then it closes the window and checks the app is still
# alive and streaming.
#   front-test.sh SPIKE_WATCH [ROUNDS] [open|open-plain] [OTHER_APP]
set -eu

cli=${1:?usage: front-test.sh SPIKE_WATCH [ROUNDS] [open|open-plain] [OTHER_APP]}
rounds=${2:-10}
strategy=${3:-open}
other=${4:-Finder}
front="key=true frontmost=groupn.spike.app top=true"

passed=0
round=1
while [ "$round" -le "$rounds" ]; do
    "$cli" window close >/dev/null
    open -a "$other"
    sleep 1
    result=$("$cli" window "$strategy")
    echo "round $round: $result"
    case "$result" in
        *"$front"*) passed=$((passed + 1)) ;;
    esac
    round=$((round + 1))
done

before=$("$cli" window close)
sleep 3
after=$("$cli" window status)
echo "after close: $before"
echo "3 s later:   $after"
echo "in front $passed of $rounds ($strategy over $other)"
