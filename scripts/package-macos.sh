#!/bin/sh
# Build a self-contained app for the current Mac. No developer account needed.
set -eu
cd "$(dirname "$0")/.."
[ "$(uname -s)" = Darwin ] || { echo 'Packaging requires macOS' >&2; exit 1; }
cargo build --release --locked --bin j1r
app="dist/Job Index.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 "${CARGO_TARGET_DIR:-target}/release/j1r" "$app/Contents/MacOS/j1r"
mkdir -p "$app/Contents/Library/LaunchAgents"
agent=local.j1r.JobIndex.daily.plist
plutil -lint "assets/$agent"
install -m 644 "assets/$agent" "$app/Contents/Library/LaunchAgents/$agent"
install -m 644 assets/JobIndex.icns "$app/Contents/Resources/JobIndex.icns"
version=$(awk -F'"' '/^version =/ {print $2; exit}' Cargo.toml)
cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>local.j1r.JobIndex</string>
<key>CFBundleName</key><string>Job Index</string>
<key>CFBundleDisplayName</key><string>Job Index</string>
<key>CFBundleExecutable</key><string>j1r</string>
<key>CFBundleIconFile</key><string>JobIndex.icns</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSRequiresAquaSystemAppearance</key><true/>
</dict></plist>
EOF
plutil -lint "$app/Contents/Info.plist"
# Optional development identity for builds using Service Management.
# Leave it unset for a local ad hoc build without an Apple account.
codesign --force --sign "${J1R_SIGN_IDENTITY:--}" --timestamp=none "$app"
codesign --verify --strict "$app"
echo "$PWD/$app"
