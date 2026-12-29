#!/bin/bash
# 只在显式指定的、已启动的模拟器运行。使用随机测试应用和隔离钥匙串。
set -euo pipefail
cd "$(dirname "$0")/../.."
d=${1:?请传入专用模拟器的 UDID}
[[ "$d" =~ ^[0-9a-fA-F-]{36}$ ]] || exit 2
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
app="$T/Test.app";mkdir -p "$app"
bundle="org.moleruffle.qa.$(uuidgen)"
cat > "$T/qa.plist" <<EOF
<plist version="1.0"><dict><key>application-identifier</key><string>TESTQA0001.$bundle</string><key>keychain-access-groups</key><array><string>TESTQA0001.$bundle</string></array></dict></plist>
EOF
cat > "$app/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>$bundle</string><key>CFBundleExecutable</key><string>Test</string><key>CFBundleName</key><string>Test</string><key>CFBundleVersion</key><string>1</string><key>CFBundlePackageType</key><string>APPL</string><key>UIApplicationSceneManifest</key><dict><key>UISceneConfigurations</key><dict><key>UIWindowSceneSessionRoleApplication</key><array><dict><key>UISceneDelegateClassName</key><string>TestController</string></dict></array></dict></dict><key>UILaunchScreen</key><dict/></dict></plist>
EOF
xcrun --sdk iphonesimulator clang -isysroot "$(xcrun --sdk iphonesimulator --show-sdk-path)" -target arm64-apple-ios15.0-simulator -fobjc-arc -Wl,-sectcreate,__TEXT,__entitlements,"$T/qa.plist" -framework CoreGraphics -framework QuartzCore -framework Security -framework UIKit -framework Foundation -I desktop/src ios/tests/login.m -o "$app/Test" >"$T/testbuild" 2>&1 || { tail -15 "$T/testbuild" |cut -c1-130;exit 1; }
codesign -f -s - "$app"
xcrun simctl install "$d" "$app"
trap 'xcrun simctl uninstall "$d" "$bundle" >&2 || true; rm -rf "$T"' EXIT
xcrun simctl launch "$d" "$bundle"
path=$(xcrun simctl get_app_container "$d" "$bundle" data)
for i in {1..40}; do
    [[ -s "$path/Documents/test.plist" ]] && break
    sleep 0.5
done
cp "$path/Documents/test.plist" "$T/report.plist"
plutil -p "$T/report.plist"
python3 - "$T/report.plist" <<'PYTHON'
import plistlib, sys
with open(sys.argv[1], "rb") as f:
    report = plistlib.load(f)
if len(report) < 20 or not all(item.endswith(" ok") for item in report):
    sys.exit(1)
PYTHON
