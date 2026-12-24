#!/bin/sh
# Whether an Android build carries the updater, looked up in the built file itself.
# Usage: packaging/android/channel.sh apk FILE.apk | play FILE.aab
#   apk   fails unless the APK has the install permissions and the updater
#   play  fails when the bundle has any of them: Google Play updates that build, and its rules
#         let no app from the store update itself another way
# Both look for the same words, so an apk build that passes shows that the words still name the
# updater, and a play build that passes was searched for the right ones.
set -eu

usage="usage: channel.sh apk FILE.apk | play FILE.aab"
channel=${1:?$usage}
file=${2:?$usage}

case "$channel" in
    apk) manifest=AndroidManifest.xml dex='classes*.dex' lib='lib/arm64-v8a/libmobile_core.so' ;;
    play)
        manifest=base/manifest/AndroidManifest.xml
        dex='base/dex/classes*.dex'
        lib='base/lib/arm64-v8a/libmobile_core.so'
        ;;
    *)
        echo "$usage" >&2
        exit 2
        ;;
esac

parts=$(mktemp -d)
trap 'rm -r "$parts"' EXIT
# An APK's manifest holds its text as UTF-16, a bundle's as UTF-8.
unzip -p "$file" "$manifest" | tr -d '\000' >"$parts/manifest"
unzip -p "$file" "$dex" >"$parts/code"
unzip -p "$file" "$lib" >"$parts/core"

failed=0
# look PART WORD: the word is there in an apk build and nowhere in a play build.
look() {
    if LC_ALL=C grep -qaF "$2" "$parts/$1"; then found=apk; else found=play; fi
    if [ "$found" = "$channel" ]; then
        return
    elif [ "$channel" = apk ]; then
        echo "channel: the $1 of $file lacks $2" >&2
    else
        echo "channel: the $1 of $file has $2, which a Google Play build must not" >&2
    fi
    failed=1
}

# Every build has these: a part that was not read must not pass for one without the updater.
for known in "manifest android.permission.INTERNET" "code tech/mehran/groupn/MainActivity" \
    "core uniffi_mobile_core"; do
    LC_ALL=C grep -qaF "${known#* }" "$parts/${known%% *}" || {
        echo "channel: cannot read the ${known%% *} of $file" >&2
        exit 1
    }
done

look manifest android.permission.REQUEST_INSTALL_PACKAGES
look manifest android.permission.UPDATE_PACKAGES_WITHOUT_USER_ACTION
look manifest tech.mehran.groupn.update.UpdateJobs
look code tech/mehran/groupn/update/Updater
look code 'android/content/pm/PackageInstaller$SessionParams'
look code uniffi/mobile_core/NewestRelease
look core newest_release
look core /latest/download/SHA256SUMS

[ "$failed" = 0 ]
echo "$file is a good $channel build"
