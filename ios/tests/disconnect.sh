#!/bin/bash
# 在 macOS 上执行弹窗回调测试，额外用真实的 iOS SDK 检查原生层。无需启动模拟器。
set -euo pipefail
cd "$(dirname "$0")/../.."
tmp=$(mktemp -d)
trap 'for file in "$tmp"/*; do [[ ! -f "$file" ]] || unlink "$file"; done; rmdir "$tmp"' EXIT
xcrun --sdk iphoneos clang -isysroot "$(xcrun --sdk iphoneos --show-sdk-path)" \
    -target arm64-apple-ios15.0 -fobjc-arc -fsyntax-only desktop/src/ios_native.m
# 只替换 UIKit，保留实际的弹窗代码、关联对象、ARC 和按钮回调。
sed -n '/^\/\/ MARK: Disconnect$/,/^\/\/ MARK: End disconnect$/p' desktop/src/ios_native.m > "$tmp/Disconnect.inc"
test -s "$tmp/Disconnect.inc" || { echo "缺少断线提示实现" >&2; exit 1; }
xcrun --sdk macosx clang -isysroot "$(xcrun --sdk macosx --show-sdk-path)" \
    -fobjc-arc -framework Foundation -I "$tmp" ios/tests/disconnect.m -o "$tmp/test"
"$tmp/test"
