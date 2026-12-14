#!/bin/bash
# Builds the finished Mac app in dist/mac:
#   Crash Cart Console.app          (runs on Apple-silicon and Intel Macs)
#   Crash Cart Console <ver>.dmg    (open it and drag the app onto Applications)
#   CrashCartConsole-mac-<ver>.zip  (the same app, zipped)
# Run on a Mac with Rust installed:  bash packaging/macos/build-mac.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
NAME="Crash Cart Console"
BIN=crash-cart-console
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
OUT=dist/mac
APP="$OUT/$NAME.app"
WORK="$OUT/.work"
mkdir -p "$OUT"
# Start from a fresh bundle (only ever inside dist/mac).
for old in "$APP" "$WORK"; do
  [ -e "$old" ] && mv "$old" "$OUT/.old-$$" && rm -r "$OUT/.old-$$"
done
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$WORK"

# 1. The program, for both kinds of Mac processor.
rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null 2>&1 || true
if rustup target list --installed | grep -q x86_64-apple-darwin && rustup target list --installed | grep -q aarch64-apple-darwin; then
  cargo build --release --target aarch64-apple-darwin
  cargo build --release --target x86_64-apple-darwin
  lipo -create -output "$APP/Contents/MacOS/$BIN" \
    target/aarch64-apple-darwin/release/$BIN target/x86_64-apple-darwin/release/$BIN
  echo "Built for Apple-silicon and Intel Macs."
else
  cargo build --release
  cp target/release/$BIN "$APP/Contents/MacOS/$BIN"
  echo "Built for this Mac's processor only ($(uname -m))."
fi

# 2. The icon (drawn by make-icon.py, turned into the Mac icon format).
ICONSET="$WORK/AppIcon.iconset"
mkdir -p "$ICONSET"
[ -f packaging/macos/icon.png ] || python3 -I packaging/macos/make-icon.py packaging/macos/icon.png
for s in 16 32 128 256 512; do
  sips -z $s $s packaging/macos/icon.png --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  sips -z $d $d packaging/macos/icon.png --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"

# The Liquid Glass icon for macOS 26 and later, from the Icon Composer file. This needs
# Xcode 26 or later; without it the app keeps the icon above, which every macOS can show.
ICON_NAME_KEY=""
if xcrun --find actool >/dev/null 2>&1; then
  ASSETS="$WORK/assets"
  mkdir -p "$ASSETS"
  if xcrun actool packaging/macos/AppIcon.icon --compile "$ASSETS" --platform macosx \
       --minimum-deployment-target 11.0 --app-icon AppIcon \
       --output-partial-info-plist "$WORK/icon-info.plist" >"$WORK/actool.log" 2>&1 \
     && [ -f "$ASSETS/Assets.car" ]; then
    cp "$ASSETS/Assets.car" "$APP/Contents/Resources/Assets.car"
    ICON_NAME_KEY="<key>CFBundleIconName</key><string>AppIcon</string>"
    echo "Added the Liquid Glass icon."
  else
    echo "Couldn't build the Liquid Glass icon (see $WORK/actool.log); using the standard icon."
  fi
else
  echo "Xcode isn't installed, so the app uses the standard icon (no Liquid Glass icon)."
fi

# 3. The app's description for macOS.
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>local.crashcart.console</string>
  <key>CFBundleExecutable</key><string>$BIN</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  $ICON_NAME_KEY
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSCameraUsageDescription</key><string>An Openterface KVM-Go shows the server's screen to this Mac as a camera. Crash Cart Console reads it to show that screen.</string>
</dict></plist>
PLIST

# 4. Signature so macOS will run it (ad-hoc; first launch: right-click > Open).
xattr -cr "$APP" 2>/dev/null || true
codesign --force --deep --sign - "$APP"
codesign --verify --deep "$APP" && echo "Signature OK."

# 5. A disk image with an Applications shortcut, and a zip.
DMG_DIR="$WORK/dmg"
mkdir -p "$DMG_DIR"
cp -R "$APP" "$DMG_DIR/"
ln -s /Applications "$DMG_DIR/Applications"
DMG="$OUT/$NAME $VERSION.dmg"
[ -e "$DMG" ] && mv "$DMG" "$OUT/.old-$$.dmg" && rm "$OUT/.old-$$.dmg"
# macOS 26 and later make disk images with `diskutil image` (hdiutil's create is deprecated
# there); older Macs, or a failed attempt, use hdiutil.
if diskutil image --help >/dev/null 2>&1 \
   && diskutil image create from --format UDZO --volumeName "$NAME" "$DMG_DIR" "$DMG" >/dev/null 2>&1; then
  :
else
  rm -f "$DMG"
  hdiutil create -volname "$NAME" -srcfolder "$DMG_DIR" -ov -format UDZO "$DMG" >/dev/null
fi
ZIP="$OUT/CrashCartConsole-mac-$VERSION.zip"
(cd "$OUT" && ditto -c -k --keepParent "$NAME.app" "$(basename "$ZIP")")
mv "$WORK" "$OUT/.old-$$" && rm -r "$OUT/.old-$$"
echo "Done: $APP"
echo "      $DMG"
echo "      $ZIP"
