# iOS 构建公共环境(被 build-device.sh / make-testflight.sh 用 `source` 引入,不单独执行)。
#
# 在 Xcode 27 上使用真实的 SDK 声明。启动时由 MoleSceneDelegate 接入 UIScene。
# 可通过 DEVELOPER_DIR 选择其他正式版 Xcode，不改变系统默认设置。

export PATH="$HOME/.cargo/bin:$PATH"
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"
if [ ! -d "$DEVELOPER_DIR" ]; then
  echo "✗ 找不到 Xcode:$DEVELOPER_DIR(需要正式版 Xcode)" >&2
  exit 1
fi

IOS_SDK_VER=$(xcrun --sdk iphoneos --show-sdk-version)
IOS_SDK_MAJOR=${IOS_SDK_VER%%.*}
if [ "$IOS_SDK_MAJOR" -lt 26 ]; then
  echo "⚠ iOS SDK $IOS_SDK_VER < 26:可以侧载,但 App Store Connect 会拒收上传。" >&2
fi

# cargo 链接 iOS 二进制时必须显式给 iOS SDK,否则 clang 用 macOS sysroot → "framework 'UIKit' not found"。
export SDKROOT=$(xcrun --sdk iphoneos --show-sdk-path)
# 与 Info.plist 的 MinimumOSVersion 保持一致(rustc 默认 10.0,会写出过时的 LC_VERSION_MIN 载入命令)。
export IPHONEOS_DEPLOYMENT_TARGET=15.0

# ruffle_core 的构建脚本要调 Java 编译 AS3 的 playerglobal。系统 /usr/bin/java 只是个桩,
# Homebrew 的 JDK 默认不链接到系统路径 → "Unable to locate a Java Runtime"。自动找一个。
if ! java -version >/dev/null 2>&1; then
  for v in openjdk@21 openjdk@17 openjdk; do
    J="/opt/homebrew/opt/$v/libexec/openjdk.jdk/Contents/Home"
    if [ -x "$J/bin/java" ]; then
      export JAVA_HOME="$J"
      export PATH="$J/bin:$PATH"
      break
    fi
  done
  java -version >/dev/null 2>&1 || { echo "✗ 找不到 Java(ruffle_core 构建需要):brew install openjdk@21" >&2; exit 1; }
fi

echo "构建环境:$(xcodebuild -version | head -1)(iOS SDK $IOS_SDK_VER)| $(java -version 2>&1 | head -1)"

# 老脚本会原地改写 Cargo 产物的 SDK 声明。拒绝复用这种旧缓存，始终保留链接器写入的值。
check_binary_sdk() {
  local bin="$1"
  local sdk
  sdk=$(xcrun vtool -show-build "$bin" 2>/dev/null | awk '/ sdk /{print $2; exit}')
  if [ -z "$sdk" ] || [ "$sdk" != "$IOS_SDK_VER" ]; then
    echo "✗ $bin 声明的 SDK 为 ${sdk:-未知}，当前工具链为 $IOS_SDK_VER。请重新链接 iOS 可执行文件。" >&2
    return 1
  fi
  echo "✓ 二进制 SDK 声明 $sdk($(basename "$bin"))"
}
