#!/bin/bash
# 构建「手机网页」静态站(m.dobbylab.com 用,B13 第 5 步):nsh 打包 web 版 → 生成 Cloudflare Pages 的 _headers(带 CSP)。
#
# **只构建,不部署。** 部署步骤见 docs/mobile.md「m.dobbylab.com 部署」,上线前要用户点头。
#
# 用法:scripts/build-mobile-web.sh [输出目录]   (默认 mobile/prototype/dist-web/gtree,已在 .gitignore 里)
# 环境:NSH=<nsh 命令>(默认 PATH 里的 nsh,其次 ~/longbrides/nsh/target/debug/nsh)
#       RELAY_ORIGIN=<中继>(默认 relay.dobbylab.com;CSP 的 connect-src 只放它)
set -euo pipefail

ROOT="$(cd "$(dirname "${0}")/.." && pwd)"
APP="${ROOT}/mobile/prototype"
OUT="${1:-${APP}/dist-web}"
RELAY="${RELAY_ORIGIN:-relay.dobbylab.com}"

NSH_BIN="${NSH:-}"
if [ -z "${NSH_BIN}" ]; then
  if command -v nsh >/dev/null 2>&1; then
    NSH_BIN="$(command -v nsh)"
  elif [ -x "${HOME}/longbrides/nsh/target/debug/nsh" ]; then
    NSH_BIN="${HOME}/longbrides/nsh/target/debug/nsh"
  else
    echo "找不到 nsh:设 NSH=<路径>,或在 nsh 仓库里 cargo build -p nsh-cli" >&2
    exit 1
  fi
fi

# Apple 自带的 clang 没有 wasm 目标(web 运行时里的 zstd 要用 C 编译器编成 wasm),有 Homebrew 的 llvm 就用它
if [ -z "${CC_wasm32_unknown_unknown:-}" ] && [ -x /opt/homebrew/opt/llvm/bin/clang ]; then
  export CC_wasm32_unknown_unknown=/opt/homebrew/opt/llvm/bin/clang
  export AR_wasm32_unknown_unknown=/opt/homebrew/opt/llvm/bin/llvm-ar
fi

# App 自带的 Rust 模块(mobile/prototype/native:钥匙串、局域网发现;网页版里编成 wasm、报「不可用」)用哪份 nsh 源码:
# 按 NSH 所在的 nsh 仓库写 .cargo/config.toml(见 mobile-native-setup.sh)。NSH 不是从仓库编出来的就照 crates.io 上同版本的编
NSH="${NSH_BIN}" "${ROOT}/scripts/mobile-native-setup.sh" || echo "  (没找到 nsh 源码,native 模块按 crates.io 上的 nsh 编)"
# 这台开发机的 cargo 默认用 cranelift 编本地 crate,有的 crate 编不过(见 CLAUDE.md「踩过的坑」)
export CARGO_DEV_CRANELIFT="${CARGO_DEV_CRANELIFT:-0}"

rm -rf "${OUT}/gtree"
(cd "${APP}" && "${NSH_BIN}" package --target web -o "${OUT}" .)
SITE="${OUT}/gtree"
[ -f "${SITE}/index.html" ] || { echo "打包结果里没有 index.html:${SITE}" >&2; exit 1; }

# 推送的 service worker(nsh 打包不带它;电脑自己提供网页时由 gtree-remote 内置的同一份下发)
cp "${APP}/sw.js" "${SITE}/sw.js"

# 预压缩的 .br / .gz 副本 Pages 用不上(它自己按请求压缩),删掉省得占文件数
find "${SITE}" -type f \( -name '*.br' -o -name '*.gz' \) -delete

# _headers = pages-headers.txt + CSP(2026-11-07 用 Chrome 实测:按这份策略打开 ?demo=1 没有任何 CSP 报错、页面正常)
/usr/bin/python3 -I - "${SITE}/index.html" "${APP}/pages-headers.txt" "${SITE}/_headers" "${RELAY}" <<'PY'
import re, sys
index, base, out, relay = sys.argv[1:5]
html = open(index, encoding="utf-8").read()
if re.search(r"\son\w+=", html):
    sys.exit("index.html 里有内联事件处理(onclick= 之类),CSP 会挡掉:先改打包产物")
csp = "; ".join([
    "default-src 'none'",
    # 只许本站的脚本,外站一个都不许。三处不得不放宽(nsh 的 web 运行时这么写的):
    # - 'unsafe-inline':运行时在同源 iframe 里**动态**建 <script type="importmap">,内容带绝对地址(随域名变),算不了哈希;
    #   试过 'strict-dynamic' + 哈希 —— 内联入口静态 import 的 nsh.*.js 会被挡(实测)。以后 nsh 改成外链 importmap 就能收紧
    # - blob::模块按 Blob 地址 import;'wasm-unsafe-eval':运行时是 wasm(只放行 WebAssembly 编译,不放行 eval)
    "script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval' blob:",
    # nsh 用 JS 改元素样式;内联 <style> 一段。样式注入风险低,放行 'unsafe-inline'
    "style-src 'self' 'unsafe-inline'",
    "img-src 'self' data: blob:",
    "font-src 'self' data:",
    "media-src 'self' data: blob:",
    "worker-src 'self' blob:",
    "manifest-src 'self'",
    # 只连中继(页面里的加密通道、/healthz 自检都走它);自建中继的人用电脑自己提供的网页
    "connect-src 'self' https://%s wss://%s" % (relay, relay),
    # 运行时给 iframe 设 <base href=本页>
    "base-uri 'self'",
    "form-action 'none'",
    "frame-ancestors 'none'",
    "object-src 'none'",
])
lines = [l for l in open(base, encoding="utf-8").read().splitlines() if not l.startswith("#")]
# 加到 /* 那一组里
outl = []
for l in lines:
    outl.append(l)
    if l.strip() == "/*":
        outl.append("  Content-Security-Policy: " + csp)
open(out, "w", encoding="utf-8").write("\n".join(outl) + "\n")
print("CSP:", csp)
PY

du -sh "${SITE}" | awk '{print "✓ 手机网页:" $2 " → " $1}'
echo "  部署(要先问用户):见 docs/mobile.md「m.dobbylab.com 部署」"
