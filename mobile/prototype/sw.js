// gtree 手机网页的 service worker:只管推送(B13 第 8 步),不缓存页面、不拦请求。
// 电脑上的 gtree 直接下发它(`gtree-remote` 把这份文件编进去,地址 = 页面所在目录/sw.js);m.dobbylab.com 的构建脚本也拷同一份。
// 推送内容(电脑用手机给的密钥加密,推送服务看不到):{ title, body, card, tab, tag }。
//   card = 那张卡(agent 的 id;委派卡片是 `d:<卡片 id>`),点通知 → 打开 / 切回网页,直达那张卡;没有 card → 去「等你」页。
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (e) => e.waitUntil(self.clients.claim()));

const str = (v, max) => (typeof v === "string" ? v.slice(0, max) : "");

self.addEventListener("push", (e) => {
  let m = {};
  try {
    m = e.data ? e.data.json() : {};
  } catch {
    m = {};
  }
  const card = str(m.card, 200);
  const tab = str(m.tab, 64);
  // 每条推送都必须弹出通知(userVisibleOnly):iOS / Chrome 对「收了推送不显示」会收回推送权限
  e.waitUntil(
    self.registration.showNotification(str(m.title, 120) || "gtree", {
      body: str(m.body, 300),
      // 同一张卡只留最新一条
      tag: str(m.tag, 120) || card || "gtree",
      renotify: true,
      data: { card, tab },
    }),
  );
});

self.addEventListener("notificationclick", (e) => {
  e.notification.close();
  const data = e.notification.data || {};
  const card = typeof data.card === "string" ? data.card : "";
  const tab = typeof data.tab === "string" ? data.tab : "";
  e.waitUntil(
    (async () => {
      const scope = self.registration.scope;
      const list = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
      for (const c of list) {
        if (!c.url.startsWith(scope)) continue;
        // 网页开着(在后台):告诉它去哪张卡,再切到前台
        c.postMessage({ t: "gtree-open", card, tab });
        try {
          await c.focus();
        } catch {
          /* 有的浏览器不许:消息已经送到了 */
        }
        return;
      }
      // 没开着:打开网页,地址里带上要去的卡(页面读完就从地址里抹掉)
      await self.clients.openWindow(`${scope}#open=${encodeURIComponent(card)}&tab=${encodeURIComponent(tab)}`);
    })(),
  );
});
