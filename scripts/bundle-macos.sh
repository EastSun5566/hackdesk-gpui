#!/usr/bin/env bash
# Builds "HackDesk Preview.app" and a zip of it in dist/.
#
#   scripts/bundle-macos.sh                 # for this Mac's architecture
#   scripts/bundle-macos.sh --universal     # for Apple silicon and Intel in one app
#
# The app is signed ad hoc, not with a Developer ID, so macOS blocks it when it is downloaded.
# See "Download a build" in README.md for how to open it.
set -euo pipefail
cd "$(dirname "$0")/.."

name="HackDesk Preview"
binary="hackdesk-gpui"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)

if [[ "${1:-}" == "--universal" ]]; then
  targets=(aarch64-apple-darwin x86_64-apple-darwin)
  rustup target add "${targets[@]}"
  for target in "${targets[@]}"; do
    cargo build --release --target "$target"
  done
  mkdir -p target/universal
  lipo -create -output "target/universal/$binary" \
    "target/aarch64-apple-darwin/release/$binary" "target/x86_64-apple-darwin/release/$binary"
  built="target/universal/$binary"
  arch="universal"
else
  cargo build --release
  built="target/release/$binary"
  arch=$(uname -m)
fi

app="dist/$name.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$built" "$app/Contents/MacOS/$binary"
cp assets/icon.icns "$app/Contents/Resources/icon.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$name</string>
  <key>CFBundleDisplayName</key><string>$name</string>
  <key>CFBundleIdentifier</key><string>me.eastsun.hackdesk.gpui-preview</string>
  <key>CFBundleExecutable</key><string>$binary</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

codesign --force --deep --sign - "$app"
zip="dist/HackDesk-Preview-$version-macos-$arch.zip"
rm -f "$zip"
# ditto keeps the bundle's symlinks and signature intact, where zip may not.
ditto -c -k --keepParent "$app" "$zip"
echo "$zip"
