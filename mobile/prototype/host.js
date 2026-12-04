// 网页版的页面宿主(origin 其实是「页面所在目录」:直连是 http://IP:端口,接口挂在它下面;经中继是 https://域名(页面地址带 ?r=<路由令牌>,接口在 /c/<令牌>),老中继上是 https://域名/c/<令牌>):让应用读到地址栏里的连接码(#k=…)和 ?demo=1,并在读走后把连接码从地址里抹掉;
// 切回前台时告诉应用一声(立刻重连)。只有网页版有这个宿主,iOS 上没有。
export async function createHost(player) {
  document.addEventListener("visibilitychange", () => {
    // hidden:告诉电脑「手机不在看了」,之后的「等你」走推送(B13 第 8 步)
    player.hostEvent(document.hidden ? "hidden" : "visible", {});
  });
  // 点了推送通知、网页本来就开着:service worker 发消息过来,交给应用去那张卡
  if ("serviceWorker" in navigator) {
    navigator.serviceWorker.onmessage = (e) => {
      const d = e.data;
      if (d && d.t === "gtree-open") player.hostEvent("push.open", { card: String(d.card || ""), tab: String(d.tab || "") });
    };
  }
  addEventListener("online", () => player.hostEvent("visible", {}));
  addEventListener("pageshow", () => player.hostEvent("visible", {}));
  // 看图器开着时:把滚轮 / 触控板转给应用做缩放(应用里没有滚轮事件)。按住 ⌘ / Ctrl 的滚轮不再让浏览器整页缩放
  let wheelOn = false;
  addEventListener(
    "wheel",
    (e) => {
      if (!wheelOn) return;
      e.preventDefault();
      player.hostEvent("wheel", { dx: e.deltaX, dy: e.deltaY, x: e.clientX, y: e.clientY, mod: e.ctrlKey || e.metaKey });
    },
    { passive: false },
  );
  return {
    call(name, args) {
      if (name === "launch.wheel") {
        wheelOn = !!(args && args.on);
        return true;
      }
      if (name === "launch.read") {
        return { origin: location.origin + location.pathname.slice(0, location.pathname.lastIndexOf("/") + 1).replace(/\/$/, ""), ua: navigator.userAgent, hash: location.hash, search: location.search, ios: isIOS(), standalone: isStandalone() };
      }
      if (name === "push.state") return pushState();
      if (name === "push.subscribe") return pushSubscribe(args && args.key);
      if (name === "push.unsubscribe") return pushUnsubscribe();
      if (name === "launch.write") {
        // iPhone 的 Safari 里把连接信息写回地址(「添加到主屏幕」记下的是当时的地址,见 remote/link.ts);只认 #k= 开头的连接信息
        const h = String((args && args.hash) || "");
        if (!/^#(?:[a-z]=[^&#]*&)*k=[^&#]+(?:&[a-z]=[^&#]*)*$/.test(h)) return false;
        history.replaceState(history.state, "", location.pathname + location.search + h);
        return true;
      }
      if (name === "launch.clear") {
        // 只抹掉地址里的连接码,别的(导航记录里 nsh 放的状态)原样保留
        history.replaceState(history.state, "", location.pathname + location.search);
        return true;
      }
      throw new Error("no host function " + name);
    },
  };
}

// ── Web Push(B13 第 8 步)────────────────────────────────────────────────
// service worker 在页面所在目录(直连是 /sw.js,经中继是中继根路径的 /sw.js;老中继上是 /c/<令牌>/sw.js),作用域就是这个目录。
const swUrl = () => new URL("sw.js", location.href.split("#")[0]).href;
const scopeUrl = () => new URL("./", location.href.split("#")[0]).href;
// 以前经中继打开时页面在 /c/<令牌>/ 下,service worker 也注册在那个作用域;现在页面挪到了中继根路径(安全审查 H1),
// 那份老注册(和它的推送订阅)还在、还能收推送。根路径的页面认它,直到这里重新订阅一次再把它注销。
const legacyRegs = async () => {
  if (scopeUrl() !== location.origin + "/") return [];
  try {
    const all = await navigator.serviceWorker.getRegistrations();
    return all.filter((r) => r.scope.startsWith(location.origin + "/c/"));
  } catch {
    return [];
  }
};
/** 这台手机的推送订阅:先看本页作用域的,没有再看老作用域的。 */
const currentSub = async () => {
  const reg = await navigator.serviceWorker.getRegistration(scopeUrl());
  const sub = reg && reg.scope === scopeUrl() ? await reg.pushManager.getSubscription() : null;
  if (sub) return sub;
  for (const r of await legacyRegs()) {
    const s = await r.pushManager.getSubscription();
    if (s) return s;
  }
  return null;
};
const isIOS = () => /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
const isStandalone = () => navigator.standalone === true || matchMedia("(display-mode: standalone)").matches;

/** 这台手机能不能收推送、开没开。support:ok / insecure(不是 https:局域网直连)/ ios-home(iPhone 要先添加到主屏幕)/ none(浏览器不支持)。 */
async function pushState() {
  const base = { ios: isIOS(), standalone: isStandalone() };
  if (!window.isSecureContext) return { ...base, support: "insecure" };
  if (!("serviceWorker" in navigator) || !("PushManager" in window) || !("Notification" in window)) {
    return { ...base, support: base.ios && !base.standalone ? "ios-home" : "none" };
  }
  let sub = null;
  try {
    sub = await currentSub();
  } catch {
    sub = null;
  }
  return { ...base, support: "ok", permission: Notification.permission, sub: sub ? sub.toJSON() : null };
}

const b64urlBytes = (s) => {
  const b = atob(String(s).replace(/-/g, "+").replace(/_/g, "/") + "===".slice((String(s).length + 3) % 4));
  return Uint8Array.from(b, (c) => c.charCodeAt(0));
};
const sameBytes = (a, b) => {
  if (!a || !b) return false;
  const x = new Uint8Array(a);
  return x.length === b.length && x.every((v, i) => v === b[i]);
};

/** 开推送:问通知权限 → 注册 service worker → 用电脑的 VAPID 公钥订阅。返回 { sub } 或 { error }。 */
async function pushSubscribe(key) {
  if (typeof key !== "string" || !key) return { error: "no-key" };
  if (!window.isSecureContext || !("serviceWorker" in navigator) || !("PushManager" in window)) return { error: "unsupported" };
  // 先问权限(要趁着这次点按还算「用户操作」)
  const perm = Notification.permission === "granted" ? "granted" : await Notification.requestPermission();
  if (perm !== "granted") return { error: perm === "denied" ? "denied" : "dismissed" };
  const reg = await navigator.serviceWorker.register(swUrl(), { scope: scopeUrl() });
  await navigator.serviceWorker.ready;
  const want = b64urlBytes(key);
  let sub = await reg.pushManager.getSubscription();
  // 订阅是按「哪台电脑的公钥」来的:换了电脑 / 电脑换了密钥,旧订阅作废重订
  if (sub && !sameBytes(sub.options && sub.options.applicationServerKey, want)) {
    await sub.unsubscribe().catch(() => {});
    sub = null;
  }
  if (!sub) sub = await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: want });
  // 新订阅交给电脑之后老作用域的就收不到推送了:注销掉,免得一条推送弹两次
  for (const r of await legacyRegs()) await r.unregister().catch(() => {});
  return { sub: sub.toJSON() };
}

async function pushUnsubscribe() {
  try {
    const sub = await currentSub();
    if (sub) await sub.unsubscribe();
    for (const r of await legacyRegs()) await r.unregister().catch(() => {});
  } catch {
    /* 本来就没有 */
  }
  return true;
}
