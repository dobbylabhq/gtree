#!/usr/bin/env bash
# 把 gtree 打包成带图标的 macOS .app(零外部依赖,只用系统工具)。
#   用法: scripts/bundle-macos.sh [release|debug]   默认 release(指编译优化档,不是发布渠道)
# 产物: target/gtree.app,名字「gtree Dev」—— 预发布版,每做完一个功能就重新打包、重启它。
#
# 正式版走 scripts/release-macos.sh(装到 ~/Applications/gtree.app,只在手动发布时更新)。
# 两者 bundle id 不同,可以同时开着,Dock / Spotlight 里也分得开。
# 下面几个变量供 release-macos.sh 覆盖,平时不用管。
set -euo pipefail
cd "$(dirname "$0")/.."

PROFILE="${1:-release}"
APP="${GTREE_APP:-target/gtree.app}"
NAME="${GTREE_APP_NAME:-gtree Dev}"
BUNDLE_ID="${GTREE_BUNDLE_ID:-com.dobbylab.gtree.dev}"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' crates/gtree-ui/Cargo.toml | head -1)"
BUILD="$(git rev-parse --short HEAD 2>/dev/null || echo unknown)"
if [ -n "$(git status --porcelain 2>/dev/null)" ]; then BUILD="$BUILD-dirty"; fi

# 手机网页(远程访问时电脑自己提供给手机的那个页面):先构建,缺依赖就在漫长的 cargo build 之前失败。
# 正式版的 remote::web_root() 只认包里的 Contents/Resources/mobile-web/index.html(调试版用 GTREE_MOBILE_WEB),
# 包里没有的话手机打开只看到一行「the phone web page is not installed」—— 所以这里宁可打包失败,也不出没有网页的包。
if [ -z "${CC_wasm32_unknown_unknown:-}" ] && [ ! -x /opt/homebrew/opt/llvm/bin/clang ]; then
  echo "❌ 构建手机网页要能编 wasm 的 clang(Apple 自带的不行):brew install llvm,或设 CC_wasm32_unknown_unknown=<clang 路径>"
  exit 1
fi
WEB_TMP="$(mktemp -d "${TMPDIR:-/tmp}/gtree-mobile-web.XXXXXX")"
trap 'rm -rf "${WEB_TMP}"' EXIT
if ! scripts/build-mobile-web.sh "${WEB_TMP}"; then
  echo "❌ 手机网页构建失败(见上)。要 nsh:设 NSH=<路径>,或在 nsh 仓库(~/longbrides/nsh)里 cargo build -p nsh-cli"
  exit 1
fi
WEB_SITE="${WEB_TMP}/gtree"
[ -f "${WEB_SITE}/index.html" ] || { echo "❌ 手机网页构建结果里没有 index.html:${WEB_SITE}"; exit 1; }
rm -f "${WEB_SITE}/_headers"   # Cloudflare Pages 专用,包里用不上(电脑自己提供网页时由 gtree-remote 设响应头)
# 预压缩副本:gtree-remote 有 .br / .gz 就按 Accept-Encoding 给(`files::serve`)。build-mobile-web.sh 为 Pages 删掉了它们,
# 包里不补的话手机第一次打开要下 11MB 原文件 —— 局域网无感,Tailscale 走 DERP 中继时几分钟都加载不完(2026-11-11 用户报过)。
# br 最小(最高档 + 浏览器能解的最大窗口 24),Safari 走 http 也认;Chrome 只在 https 下声明 br,经 Tailscale / 局域网(http)拿的是 .gz。
command -v brotli >/dev/null 2>&1 || { echo "❌ 缺 brotli(手机网页要预压缩):brew install brotli"; exit 1; }
find "${WEB_SITE}" -type f -size +1k \( -name '*.wasm' -o -name '*.js' -o -name '*.mjs' -o -name '*.bin' -o -name '*.html' -o -name '*.css' -o -name '*.json' -o -name '*.svg' -o -name '*.txt' -o -name '*.webmanifest' \) | while read -r f; do
  brotli -q 11 -w 24 -k -f "${f}"
  if command -v zopfli >/dev/null 2>&1; then zopfli --i15 -c "${f}" > "${f}.gz"; else gzip -9 -k -n -f "${f}"; fi
done
du -sk "${WEB_SITE}" | awk '{print "  手机网页(含预压缩副本):" $1 "K"}'

if [ "$PROFILE" = "release" ]; then
  cargo build --release -p gtree-ui
else
  cargo build -p gtree-ui
fi

BIN="target/$PROFILE/gtree"
ICNS="assets/icons/gtree.icns"

[ -f "$BIN" ]  || { echo "❌ 找不到二进制 $BIN"; exit 1; }
[ -f "$ICNS" ] || { echo "❌ 找不到图标 $ICNS(先生成图标)"; exit 1; }

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN"  "$APP/Contents/MacOS/gtree"
cp "$ICNS" "$APP/Contents/Resources/gtree.icns"
cp -R "${WEB_SITE}" "$APP/Contents/Resources/mobile-web"   # 要在签名之前,签名才封得进去

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key>               <string>$NAME</string>
  <key>CFBundleDisplayName</key>        <string>$NAME</string>
  <key>CFBundleIdentifier</key>         <string>$BUNDLE_ID</string>
  <key>CFBundleVersion</key>            <string>$BUILD</string>
  <key>CFBundleShortVersionString</key> <string>$VERSION</string>
  <key>CFBundleExecutable</key>         <string>gtree</string>
  <key>CFBundleIconFile</key>           <string>gtree</string>
  <key>CFBundlePackageType</key>        <string>APPL</string>
  <key>LSMinimumSystemVersion</key>     <string>10.15</string>
  <key>NSHighResolutionCapable</key>    <true/>
  <!-- Finder「打开方式」/ 拖到 Dock 图标 / open -a gtree <路径>:文件夹和文本类文件。
       Alternate = 只出现在「打开方式」里,不抢任何类型的默认程序。收到的路径走 app.rs 的 on_open_urls -->
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key>       <string>Folder</string>
      <key>CFBundleTypeRole</key>       <string>Editor</string>
      <key>LSHandlerRank</key>          <string>Alternate</string>
      <key>LSItemContentTypes</key>     <array><string>public.folder</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>       <string>Text</string>
      <key>CFBundleTypeRole</key>       <string>Editor</string>
      <key>LSHandlerRank</key>          <string>Alternate</string>
      <key>LSItemContentTypes</key>
      <array>
        <string>public.text</string>
        <string>public.plain-text</string>
        <string>public.source-code</string>
        <string>public.script</string>
        <string>public.json</string>
        <string>public.xml</string>
        <string>public.yaml</string>
        <string>net.daringfireball.markdown</string>
      </array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>       <string>Document</string>
      <key>CFBundleTypeRole</key>       <string>Viewer</string>
      <key>LSHandlerRank</key>          <string>Alternate</string>
      <key>LSItemContentTypes</key>     <array><string>public.data</string></array>
    </dict>
  </array>
</dict></plist>
PLIST

# 给整个 .app 签一次 ad-hoc 名(封进 Info.plist 和资源)。链接器只签了可执行文件本身,
# 包没封:curl 装的没有隔离属性、不查,能用;浏览器下载的有隔离属性,Gatekeeper 一查
# 签名对不上包,报「已损坏,应移到废纸篓」—— 连「仍要打开」都不给。签全了之后,浏览器
# 下载的会变成「无法验证开发者」,可在「系统设置 → 隐私与安全性」里放行。
# (彻底不弹要 Developer ID 签名 + 公证,需要付费的 Apple 开发者账号。)
codesign --force --sign - "$APP"
codesign --verify --strict "$APP" || { echo "❌ 签名校验失败"; exit 1; }
[ -f "$APP/Contents/Resources/mobile-web/index.html" ] || { echo "❌ 包里没有手机网页(Contents/Resources/mobile-web/index.html)"; exit 1; }

touch "$APP"                 # 刷新 Finder 图标缓存
echo "✅ 打包完成: $APP($NAME $VERSION · $BUILD)"
echo "   运行:  open \"$APP\""
