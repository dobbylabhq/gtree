#!/usr/bin/env bash
# 手机对话视图端到端:临时 HOME + 临时仓库起调试版 gtree(开远程、自动允许手机),标签里跑假 claude,
# 打印手机连接地址。之后用 phone.mjs 让无头 Chrome 当手机点;假 claude 收到的东西在 $OUT/fake.log。
# 用法: scripts/e2e/convo.sh <构建好的手机网页目录(…/dist-web/gtree)> [输出目录]
# 用完: kill $(cat $OUT/pid)
set -euo pipefail
ROOT="$(cd "$(dirname "${0}")/../.." && pwd)"
WEB="${1:?手机网页目录:先跑 scripts/build-mobile-web.sh <目录>,传 <目录>/gtree}"
OUT="${2:-$(mktemp -d "${TMPDIR:-/tmp}/gtree-e2e.XXXX")}"
mkdir -p "${OUT}"
# 临时 HOME 放短路径(Unix socket 路径上限 104 字节)
TH="$(mktemp -d "${TMPDIR:-/tmp}/gth.XXXX")"
REPO="$(mktemp -d "${TMPDIR:-/tmp}/ghr.XXXX")"
(cd "${REPO}" && git init -q && echo "# e2e" > README.md && git add . && git -c user.email=t@t -c user.name=t commit -qm init)
mkdir -p "${TH}/.gtree" && echo '{"onboarding":1}' > "${TH}/.gtree/settings.json"
: > "${OUT}/fake.log"
(cd "${ROOT}" && CARGO_DEV_CRANELIFT=0 cargo build -p gtree-ui >/dev/null 2>&1)
cd "${ROOT}"
HOME="${TH}" GTREE_REMOTE=1 GTREE_DEBUG_ALLOW_DEVICES=1 GTREE_MOBILE_WEB="${WEB}" GTREE_NO_UPDATE=1 GTREE_DB="${TH}/gtree.db" \
  PATH="${ROOT}/scripts/e2e/fakebin:${PATH}" FAKE_GTREE="${ROOT}/target/debug/gtree" FAKE_LOG="${OUT}/fake.log" \
  GTREE_DEBUG_PANES="wait:2;claude" nohup ./target/debug/gtree --repo "${REPO}" > "${OUT}/app.log" 2>&1 &
echo $! > "${OUT}/pid"
for _ in $(seq 1 40); do
  URL="$(sed 's/\x1b\[[0-9;]*m//g' "${OUT}/app.log" | grep -o 'url=http[^ ]*' | head -1 | sed 's/^url=//')" || true
  [ -n "${URL:-}" ] && break
  sleep 0.5
done
echo "${URL:-}" > "${OUT}/url.txt"
echo "输出目录: ${OUT}"
echo "临时 HOME: ${TH}  临时仓库: ${REPO}"
echo "手机地址已写进 ${OUT}/url.txt(含连接码,别外传)"
echo "例: node scripts/e2e/phone.mjs \"\$(cat ${OUT}/url.txt)\" ${OUT}/a.png 12000 '[[\"tap\",\"tab-all\"],[\"wait\",1500],[\"tap\",\"row-*\"],[\"wait\",3500],[\"type\",\"chat-input\",\"你好\"],[\"tap\",\"chat-send\"],[\"wait\",3000]]'"
