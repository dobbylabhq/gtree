#!/bin/bash
# 手机 App 自带的 Rust 模块(mobile/prototype/native)用哪份 nsh 源码:写 mobile/prototype/.cargo/config.toml 的 [patch.crates-io],
# 把 nsh 的每个 crate 指到本机的 nsh 仓库(和你用的 nsh 命令同一份,版本必须一致)。不进 git。
#
# 用法:scripts/mobile-native-setup.sh [nsh 仓库]
#   不给时按 NSH_SRC,其次按 NSH(nsh 命令,<仓库>/target/{debug,release}/nsh)推出仓库,其次 PATH 里的 nsh。
# 为什么不在 Cargo.toml 里直接写 path:nsh 仓库在每台机器上的位置不同;软链进仓库又会让 cargo 按软链路径往上找工作区、
# 找到 gtree 根工作区,报「继承不到 edition」。
set -euo pipefail

ROOT="$(cd "$(dirname "${0}")/.." && pwd)"
APP="${ROOT}/mobile/prototype"

SRC="${1:-${NSH_SRC:-}}"
if [ -z "${SRC}" ]; then
  BIN="${NSH:-$(command -v nsh 2>/dev/null || true)}"
  if [ -n "${BIN}" ]; then
    BIN="$(cd "$(dirname "${BIN}")" && pwd)/$(basename "${BIN}")"
    # <仓库>/target/debug/nsh → <仓库>
    CAND="$(cd "$(dirname "${BIN}")/../.." 2>/dev/null && pwd || true)"
    [ -f "${CAND}/crates/nsh-core/Cargo.toml" ] && SRC="${CAND}"
  fi
fi
if [ -z "${SRC}" ] || [ ! -f "${SRC}/crates/nsh-core/Cargo.toml" ]; then
  echo "找不到 nsh 源码:scripts/mobile-native-setup.sh <nsh 仓库>,或设 NSH_SRC / NSH(nsh 仓库里编出来的命令)" >&2
  exit 1
fi
SRC="$(cd "${SRC}" && pwd)"

mkdir -p "${APP}/.cargo"
OUT="${APP}/.cargo/config.toml"
{
  echo "# scripts/mobile-native-setup.sh 生成(nsh 源码:${SRC}),不进 git"
  echo "[patch.crates-io]"
  for m in "${SRC}"/crates/*/Cargo.toml; do
    name="$( (grep -m1 '^name *=' "${m}" || true) | sed 's/^name *= *"\(.*\)".*/\1/')"
    case "${name}" in
      nsh-*) echo "${name} = { path = \"$(dirname "${m}")\" }" ;;
    esac
  done
} >"${OUT}"
echo "✓ ${OUT} → ${SRC}"
