#!/usr/bin/env bash
# 开发用:起一个常驻的调试窗口,源码一改就自动重新编译、原地重启。
# GPUI 是原生程序,没法在运行中替换代码 ——「热更新」= 自动编译 + 重启,一般几秒。
# 编译失败时保留旧窗口,不会让人对着空白。
#
#   scripts/dev.sh [gtree 启动参数…]     例:scripts/dev.sh --repo . --tab network
#   scripts/dev.sh snap <out.png>        让正在跑的窗口截下自己(不需要屏幕录制权限)
#
# 状态都在 target/dev/:pid、app.log、build.log、截图请求。
set -uo pipefail
# 有的开发机装的是分支版 cargo(huacnlee/cargo),对本地 crate 默认用 cranelift,编不过 vendor/gpui-base
# (`__mod_init_func` 段不支持)。强制走 llvm;官方 cargo 不认这个变量,不受影响。见 CLAUDE.md「踩过的坑」
export CARGO_DEV_CRANELIFT="${CARGO_DEV_CRANELIFT:-0}"
cd "$(dirname "$0")/.."
DEV_DIR="${GTREE_DEV_DIR:-$PWD/target/dev}"
mkdir -p "$DEV_DIR"

if [ "${1:-}" = "snap" ]; then
  out="${2:?用法: scripts/dev.sh snap <out.png>}"
  case "$out" in /*) ;; *) out="$PWD/$out" ;; esac
  rm -f "$DEV_DIR/snapshot.done"
  printf '%s' "$out" > "$DEV_DIR/snapshot.request"
  for _ in $(seq 1 50); do
    if [ -f "$DEV_DIR/snapshot.done" ]; then cat "$DEV_DIR/snapshot.done"; echo; exit 0; fi
    sleep 0.2
  done
  echo "超时:窗口没响应(scripts/dev.sh 在跑吗?)"; exit 1
fi

ARGS=("$@")
[ ${#ARGS[@]} -eq 0 ] && ARGS=(--repo "$PWD")
STAMP="$DEV_DIR/stamp"

start() {
  # 后台启动:每次重启都不抢用户正在用的窗口的焦点(GTREE_BACKGROUND=0 scripts/dev.sh 可改回前台)
  GTREE_BACKGROUND="${GTREE_BACKGROUND:-1}" GTREE_DEV_DIR="$DEV_DIR" GTREE_NO_UPDATE=1 ./target/debug/gtree "${ARGS[@]}" >"$DEV_DIR/app.log" 2>&1 &
  echo $! >"$DEV_DIR/pid"
}
stop() {
  local pid
  pid="$(cat "$DEV_DIR/pid" 2>/dev/null)" || return 0
  kill "$pid" 2>/dev/null || return 0
  for _ in $(seq 1 25); do kill -0 "$pid" 2>/dev/null || return 0; sleep 0.2; done
  kill -9 "$pid" 2>/dev/null
}
build() {
  cargo build -p gtree-ui >"$DEV_DIR/build.log" 2>&1
}
# 有 .rs / .svg / Cargo.toml 比上次编译新
changed() {
  find crates assets Cargo.toml -newer "$STAMP" \( -name '*.rs' -o -name '*.svg' -o -name 'Cargo.toml' \) -print -quit 2>/dev/null
}

trap 'stop; exit 0' INT TERM
touch "$STAMP"
if build; then echo "[dev] 编译完成,启动"; else echo "[dev] 首次编译失败,见 $DEV_DIR/build.log"; tail -20 "$DEV_DIR/build.log"; fi
start
while true; do
  sleep 1
  f="$(changed)"
  [ -n "$f" ] || continue
  # 防抖:一次保存常常连着改好几个文件,等安静 1 秒再编
  sleep 1
  touch "$STAMP"
  echo "[dev] $(date +%H:%M:%S) 改动:$f …重新编译"
  if build; then
    stop; start
    echo "[dev] $(date +%H:%M:%S) 已重启"
  else
    echo "[dev] $(date +%H:%M:%S) 编译失败,保留旧窗口:"; grep -E "^error" -A5 "$DEV_DIR/build.log" | head -20
  fi
done
