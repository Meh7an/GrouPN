#!/bin/sh
# Builds the menu-bar app and wraps it in an ad-hoc signed bundle: target/groupn-app/GrouPN.app.
# SwiftPM builds executables, not app bundles (M0.4).
set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
app="$repo/target/groupn-app/GrouPN.app"

swift build -c release --package-path "$here" --product GrouPN
bin=$(swift build -c release --package-path "$here" --show-bin-path)

binary="$app/Contents/MacOS/GrouPN"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Frameworks" "$app/Contents/Resources"
install -m 0755 "$bin/GrouPN" "$binary"
install -m 0644 "$here/bundle/Info.plist" "$app/Contents/Info.plist"
install -m 0644 "$here/bundle/AppIcon.icns" "$app/Contents/Resources/AppIcon.icns"

# Swift 6.2+ links libswiftCompatibilitySpan.dylib, which macOS ships only from 26 on. Xcode
# embeds it for older targets and SwiftPM does not, so the bundle carries Apple's copy for
# macOS 15. /usr/lib/swift stays first, so newer systems load their own; the build machine's
# toolchain rpaths go.
toolchain_lib="$(dirname "$(xcrun --find swift)")/../lib/swift-6.2/macosx"
install -m 0755 "$toolchain_lib/libswiftCompatibilitySpan.dylib" "$app/Contents/Frameworks/"
for rpath in $(otool -l "$binary" | awk '/LC_RPATH/ { getline; getline; print $2 }'); do
    case "$rpath" in
        /usr/lib/swift | @loader_path) ;;
        *) install_name_tool -delete_rpath "$rpath" "$binary" ;;
    esac
done
install_name_tool -add_rpath @executable_path/../Frameworks "$binary"

codesign --force --sign - "$app"
codesign --verify --strict --verbose=2 "$app"
echo "built $app"
