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

(cd "${APP}" && "${NSH_BIN}" package --target ios-simulator -o "${OUT}" .)
ls -d "${OUT}"/*.app
