#!/bin/bash
# 打 iOS 模拟器版的手机 App(nsh package --target ios-simulator),只打包,不装、不启动。
# 真机 / TestFlight 的签名打包见 docs/mobile-release-checklist.md。
#
# 用法:scripts/build-mobile-ios.sh [输出目录]   (默认 mobile/prototype/dist-ios,已在 .gitignore 里)
# 环境:NSH=<nsh 命令>(默认 PATH 里的 nsh);RUSTUP_TOOLCHAIN(默认 stable:App 自带 Rust 模块,要有 iOS 目标的工具链,
#       `rustup +stable target list --installed` 里要有 aarch64-apple-ios-sim)
# 装到模拟器:xcrun simctl install <设备> <输出目录>/gtree.app && xcrun simctl launch <设备> com.dobbylab.gtree
set -euo pipefail

ROOT="$(cd "$(dirname "${0}")/.." && pwd)"
APP="${ROOT}/mobile/prototype"
OUT="${1:-${APP}/dist-ios}"

NSH_BIN="${NSH:-$(command -v nsh 2>/dev/null || true)}"
[ -n "${NSH_BIN}" ] || { echo "找不到 nsh:设 NSH=<路径>" >&2; exit 1; }

NSH="${NSH_BIN}" "${ROOT}/scripts/mobile-native-setup.sh" || echo "  (没找到 nsh 源码,native 模块按 crates.io 上的 nsh 编)"
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-stable}"
export CARGO_DEV_CRANELIFT="${CARGO_DEV_CRANELIFT:-0}"

# nsh 打的模拟器包不带任何 entitlement(ad hoc 签名),钥匙串一写就失败(App 会退回 Storage,看不出钥匙串那条路通不通)。
# 照 Xcode 的做法把 application-identifier / keychain-access-groups 链进可执行文件的 __TEXT,__entitlements 段(模拟器认这里;
# 直接 codesign --entitlements 签进去的话模拟器拒绝启动)。真机包由描述文件给,不需要这个
mkdir -p "${APP}/target"
# 固定路径:RUSTFLAGS 不变,不会每次全量重编
ENT="${APP}/target/sim.entitlements"
cat >"${ENT}" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>application-identifier</key><string>5379S95LF7.com.dobbylab.gtree</string>
<key>keychain-access-groups</key><array><string>5379S95LF7.com.dobbylab.gtree</string></array>
</dict></plist>
PLIST
export CARGO_TARGET_AARCH64_APPLE_IOS_SIM_RUSTFLAGS="${CARGO_TARGET_AARCH64_APPLE_IOS_SIM_RUSTFLAGS:--C link-arg=-Wl,-sectcreate,__TEXT,__entitlements,${ENT}}"

(cd "${APP}" && "${NSH_BIN}" package --target ios-simulator -o "${OUT}" .)
ls -d "${OUT}"/*.app
