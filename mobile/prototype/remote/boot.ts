// 启动:决定数据从哪来(演示 / 真连 / 引导页),并把 Remote 接到 store 上。
//   ?demo=1 → 演示(优先)
//   地址里有 #k=<连接码> → 存下来、从地址抹掉、真连
//   存着上次的连接码 → 真连
// 连接配置(连接码、路线、电脑指纹)App 里存钥匙串、网页版存 Storage(secret.ts;老版本存在 Storage 里的第一次打开时搬进钥匙串)。
//   都没有 → 引导页「扫电脑上的二维码连接」+「先看看演示」
// App(iOS,nsh 打包)没有页面宿主:配对链接是 `gtree://pair?…`(系统相机扫电脑上的二维码打开 App),前后台走 nsh 的 `lifecycle()`;
// 网页版照旧读地址栏、听宿主的 visible / hidden。两边回到前台都走 `Remote.resume`(离开久了换新通道,不久就快速探活)。
import { host, Image, pixelRatio, UrlScheme, windowSize } from "nsh";
import { loadLangPref, setDesktopLang, setLangPref, t, tr } from "../i18n";
import { langOf } from "../i18n/lang";
import type { Agent } from "../data";
import { isImagePath } from "../images";
import { openViewer, type Rect } from "../ui/image-viewer";
import { agentById, allAgents, answerNow, applyLines, applyRemote, bringToFront, clearAgents, enterDemo, setRemoteFailure, setRemoteSender, setTaskStarter, waitingQueue } from "../store";
import { setTab } from "../tabs";
import { refreshPush } from "./push";
import { REASONS, type Reason } from "./diagnose";
import { agentsLoaded, currentScreen, setAgentsLoaded, setCachedAt, setComputerName, setPairComputer, setPairInfo, setConnReason, setConnReasons, setConnRoute, setConnState, setLinkOk, setRouteNote, setScreen, tickNow } from "../source";
import { nav } from "../nav";
import { openAgent } from "../pages/open";
import { toast } from "../ui/toast";
import { deviceId, deviceNameFromUA } from "./device";
import { migrateSecrets, secrets } from "./secret";
import { canDiscover, discoverComputer } from "./discover";
import { Remote, type RemoteConfig, RemoteError } from "./client";
import { DELEGATE_PREFIX, isDelegateId, mapAgents, mapDelegates, mapLines, mapStarters } from "./map";
import { isRelayBase, normalizeRoutes, type Route, type RouteKind } from "./route";
import { cacheScopeOf } from "./e2e";
import { addressHash, keepLinkInAddress, linkHash, pairFromPage, parsePairLink, type Pair } from "./link";
import { clearTermCache, RemoteTerm } from "./term";
import { RemoteConvo } from "./convo";
import { clearOtherSnapshots, clearSnapshot, flushSnapshot, loadSnapshot, saveSnapshot, viewOf } from "./snapshot";

const STORE_KEY = "gtree.remote";

interface Launch {
  ua?: string;
  origin: string;
  hash: string;
  search: string;
  /** iPhone / iPad;从主屏幕图标打开的(老的 host.js 不给,按否算) */
  ios?: boolean;
  standalone?: boolean;
}

/** 网页版从页面宿主(host.js)读地址;iOS 没有这个宿主,返回 null。 */
async function readLaunch(): Promise<Launch | null> {
  try {
    const r = (await host.call("launch.read", {})) as Launch | null;
    return r && typeof r === "object" ? r : null;
  } catch {
    return null;
  }
}
async function clearHash() {
  try {
    await host.call("launch.clear", {});
  } catch {
    /* 没有宿主就算了 */
  }
}
async function writeHash(hash: string) {
  try {
    await host.call("launch.write", { hash });
  } catch {
    /* 没有宿主 / 老宿主就算了 */
  }
}

/** 地址栏里的连接信息跟着当前连的电脑走:iPhone 的 Safari 里留着(写回),其余抹掉(见 link.ts)。 */
async function syncAddress(cfg: StoredConfig, launch: Launch | null) {
  if (!launch) return;
  if (!keepLinkInAddress(launch)) return clearHash();
  const h = addressHash(cfg, launch.origin);
  if (h) await writeHash(h);
  else await clearHash();
}

/** 存下来的:连接码 + 地址;relay = 经中继(页面和接口不同源,下次不能用当前页面地址顶替)。 */
type StoredConfig = RemoteConfig & {
  relay?: boolean;
  /** 所有路线(2026-12 起;老配置没有,只有 base)、钉住的电脑指纹:都在 RemoteConfig 里(routes / hostFp) */
  /** 电脑名(hello 给的,换电脑确认时显示) */
  name?: string;
  /** 换到这台之前连的那台(设置里「切回」用;只留一层) */
  prev?: StoredConfig;
  /** 连上时地址 # 后面的连接信息(`#k=…`,经静态站还有 r / t):iPhone 的 Safari 里写回地址栏用(link.ts) */
  link?: string;
};

/** 带 `#k=` 的链接 / 粘贴的地址要把手机换到**另一台**电脑(连接码不同)时,先问一声,别静默覆盖
 *  (安全审查 M4:别人发来的链接能让手机悄悄改连到他的电脑,给你看假的授权框、收你在终端里打的字)。 */
let pendingSwitch: { next: StoredConfig; old: StoredConfig } | undefined;
export const switchInfo = () =>
  pendingSwitch ? { oldName: pendingSwitch.old.name || t().guide.oldComputer, via: hostOf(pendingSwitch.next.base), relay: !!pendingSwitch.next.relay } : undefined;
const hostOf = (base: string) => {
  try {
    return new URL(base).host;
  } catch {
    return base;
  }
};
/** 同一台电脑(连接码一样,只是换了条路 / 换了页面)不用问。 */
const sameComputer = (a: StoredConfig, b: StoredConfig) => a.key === b.key;

/** 用新链接里的配置连:有已存的另一台电脑就先去确认页。 */
async function adoptLink(cfg: StoredConfig, launch: Launch | null) {
  const saved = await loadConfig();
  if (saved && !sameComputer(saved, cfg)) {
    pendingSwitch = { next: cfg, old: saved };
    setScreen("switch");
    return;
  }
  // 同一台电脑换了个链接(换了路 / 电脑上开了新的方式):路线用新链接的;新链接没带指纹的话沿用记下的
  const merged: StoredConfig = { ...cfg, name: saved?.name, prev: saved?.prev, hostFp: cfg.hostFp ?? (saved && sameComputer(saved, cfg) ? saved.hostFp : undefined) };
  await saveConfig(merged);
  await syncAddress(merged, launch);
  startRemote({ ...merged, device: await deviceId(), deviceName: deviceNameFromUA(launch?.ua), secureOnly: secureOnlyOf(launch) });
}

/** 确认页:「改连到新电脑」(旧的留作「切回」)/「保持原来的」。 */
export async function resolveSwitch(accept: boolean) {
  const p = pendingSwitch;
  pendingSwitch = undefined;
  if (!p) return;
  const launch = await readLaunch();
  const cfg: StoredConfig = accept ? { ...p.next, prev: { ...p.old, prev: undefined } } : p.old;
  if (accept) await saveConfig(cfg);
  await syncAddress(cfg, launch);
  startRemote({ ...cfg, device: await deviceId(), deviceName: deviceNameFromUA(launch?.ua), secureOnly: secureOnlyOf(launch) });
}

/** 上一台电脑(设置里「切回」用)。 */
export async function previousComputer(): Promise<string | undefined> {
  const s = await loadConfig();
  return s?.prev ? s.prev.name || t().remote.prevComputer : undefined;
}
/** 切回上一台电脑(两台互换,当前这台变成「上一台」)。 */
export async function switchBack() {
  const s = await loadConfig();
  if (!s?.prev) return;
  const cfg: StoredConfig = { ...s.prev, prev: { ...s, prev: undefined } };
  await saveConfig(cfg);
  const launch = await readLaunch();
  await syncAddress(cfg, launch);
  startRemote({ ...cfg, device: await deviceId(), deviceName: deviceNameFromUA(launch?.ua), secureOnly: secureOnlyOf(launch) });
}

async function loadConfig(): Promise<StoredConfig | null> {
  try {
    const raw = await secrets.get(STORE_KEY);
    if (!raw) return null;
    const c = JSON.parse(raw) as StoredConfig;
    return c && c.base && c.key ? c : null;
  } catch {
    return null;
  }
}
async function saveConfig(c: StoredConfig) {
  try {
    await secrets.set(STORE_KEY, JSON.stringify(c));
  } catch {
    /* 存不下也能这次用 */
  }
}
async function rememberName(key: string, name: string) {
  const s = await loadConfig();
  if (s && s.key === key && s.name !== name) await saveConfig({ ...s, name });
}
async function forgetConfig() {
  try {
    await secrets.remove(STORE_KEY);
  } catch {
    /* 没存过 */
  }
}

const param = (s: string, k: string): string | null => {
  const m = new RegExp(`[?#&]${k}=([^&#]*)`).exec(s);
  return m ? decodeURIComponent(m[1]) : null;
};

let remote: Remote | undefined;
let tickTimer: ReturnType<typeof setInterval> | undefined;
const terms = new Set<RemoteTerm>();
const convos = new Set<RemoteConvo>();

export const remoteConfig = () => remote?.cfg;
/** 当前连着的电脑(设置页开 / 关推送用)。 */
export const currentRemote = () => remote;

/** 点了推送通知要去的那张卡(agents 还没到时先记着,到了再去)。 */
let pendingOpen: { card: string; tab: string } | undefined;

/** 点推送通知:直达那张卡。还在等你 → 「等你」页把它挪到最前(委派卡片也是,card = `d:<id>`);已经不等了 → 打开它的终端;
 *  找不到 → 「等你」页。 */
export function openCard(card: string, tab: string) {
  pendingOpen = { card, tab };
  tryOpen();
}
function tryOpen() {
  const p = pendingOpen;
  // 第一份状态到了才找得到那张卡
  if (!p || currentScreen() !== "remote" || !agentsLoaded()) return;
  const all = [...allAgents()];
  pendingOpen = undefined;
  const a = (p.card && agentById(p.card)) || (p.tab ? all.find((x) => x.tab === p.tab) : undefined);
  nav.popToRoot();
  setTab(0);
  if (a?.ask) bringToFront(a.id);
  // 委派卡片已经不在了(电脑上批过 / 发起方不等了):留在「等你」页
  else if (isDelegateId(p.card)) toast(t().remote.delegateHandled, { icon: "check", ms: 2400 });
  else if (a) {
    toast(t().remote.notWaiting, { icon: "check", ms: 2400 });
    openAgent(a);
  }
}

/** 开一个终端连接(终端页用)。没连着电脑返回 undefined。 */
export function openTerm(tab: string): RemoteTerm | undefined {
  if (!remote) return undefined;
  const term = new RemoteTerm(remote.chan, tab);
  terms.add(term);
  return term;
}
export function closeTerm(term: RemoteTerm) {
  terms.delete(term);
  term.dispose();
}

/** 开一个对话连接(对话页用)。没连着电脑返回 undefined。 */
export function openConvo(tab: string): RemoteConvo | undefined {
  if (!remote) return undefined;
  const c = new RemoteConvo(remote.chan, tab);
  convos.add(c);
  return c;
}
export function closeConvo(c: RemoteConvo) {
  convos.delete(c);
  c.dispose();
}

/** 电脑不再允许这台手机 / 忘掉这台电脑:存在手机上的那台电脑的东西(终端内容、首屏缓存)都删掉。 */
function forgetComputer(key: string) {
  const scope = cacheScopeOf(key);
  clearTermCache(scope);
  void clearSnapshot(scope);
}

function startRemote(cfg: RemoteConfig) {
  stopRemote();
  lastCfg = cfg;
  setScreen("remote");
  setConnState("connecting");
  setAgentsLoaded(false);
  setCachedAt(0);
  const scope = cacheScopeOf(cfg.key);
  remote = new Remote(cfg, {
    onAgents: (d) => {
      applyRemote(mapAgents(d), mapDelegates(d));
      applyLines(mapLines(d), mapStarters(d));
      setCachedAt(0);
      setAgentsLoaded(true);
      saveSnapshot(scope, d);
      tryOpen();
    },
    onState: (s) => {
      setConnState(s);
      if (s === "online") hintHomeScreen();
      setConnRoute(s === "online" ? (remote?.chan.active?.kind ?? "") : "");
    },
    onRoute: (kind, switched) => {
      setConnRoute(kind);
      showRouteNote(kind, switched);
    },
    onLink: (ok) => setLinkOk(ok),
    // 局域网自动发现(App 里;网页版没有):局域网地址连不上 / 回到前台 / 走着中继时浏览几秒,找这台电脑的新地址
    discover: canDiscover() ? () => discoverComputer(cfg.key) : undefined,
    onRoutes: (routes) => void rememberRoutes(cfg.key, routes),
    onPinned: (fp) => void rememberRoutes(cfg.key, undefined, fp),
    onHello: (h) => {
      setDesktopLang(h.lang);
      setComputerName(h.name || t().common.computer);
      // 记下电脑名:以后换电脑的确认页、「切回」里显示
      if (h.name) void rememberName(cfg.key, h.name);
      setPairComputer("");
    },
    onAllowed: () => {
      void refreshPush(remote);
      // 被允许后自动进入:从等待页回到正常界面
      const s = currentScreen();
      if (s === "pending" || s === "denied") setScreen("remote");
    },
    onPending: (c, check, limited) => {
      if (c) setPairComputer(c);
      setPairInfo(check ?? "", !!limited);
      // 等确认 = 这台手机(还)没被允许:被移除过的话,之前缓存的终端内容 / 首屏状态不该留着
      forgetComputer(cfg.key);
      if (currentScreen() !== "pending") {
        stopTerms();
        nav.popToRoot();
        setScreen("pending");
      }
    },
    onDenied: (c) => {
      if (c) setPairComputer(c);
      forgetComputer(cfg.key);
      stopTerms();
      nav.popToRoot();
      setScreen("denied");
    },
    onReason: (list) => {
      setConnReasons(list);
      setConnReason(list.length ? t().remote.reasons[list[0].reason] : "");
    },
    onIncompatible: (which) => {
      stopRemote();
      nav.popToRoot();
      clearAgents();
      setScreen(which === "desktop" ? "desktop_old" : "phone_old");
    },
    onBadKey: () => {
      // 连接码作废了(电脑上换过):这台电脑的旧缓存也作废
      forgetComputer(cfg.key);
      stopRemote();
      nav.popToRoot();
      clearAgents();
      setScreen("badkey");
    },
  });
  setRemoteSender(async (id, key, fp) => {
    // 委派卡片:电脑上的 gtree 去做(护栏照查),手机只是另一个按按钮的地方
    if (isDelegateId(id)) {
      if (!remote) throw new RemoteError(503, undefined, "offline");
      await remote.decideDelegate(id.slice(DELEGATE_PREFIX.length), key === "approve");
      return;
    }
    const tab = agentById(id)?.tab;
    if (!tab || !remote) throw new RemoteError(409, undefined, "not_embedded");
    await remote.answer(tab, key, fp);
  });
  setTaskStarter(async (path, agent, prompt, rid) => {
    if (!remote) throw new RemoteError(503, undefined, "offline");
    return remote.startTask(path, agent, prompt, rid);
  });
  setRemoteFailure((_id, status, code, who) => {
    // 电脑上的画面已经换了(在电脑上答过了 / 换成下一个授权):什么都没按,刷新后看新的
    if (status === 409 && code === "gone") toast(t().remote.delegateHandledOnComputer, { icon: "check", ms: 2800 });
    else if (status === 409 && code === "prompt_changed") toast(t().remote.promptChanged, { icon: "rotate-ccw", ms: 3200 });
    else if (status === 409) toast(t().remote.notInGtree, { icon: "triangle-alert", ms: 3200 });
    else if (status === 401) toast(t().remote.badKey, { icon: "triangle-alert" });
    // 连着答几张时要点名是哪一张没送到;卡片随后重新对一遍状态放回来
    else toast(t().home.notDelivered(who), { icon: "triangle-alert", ms: 3200 });
    void remote?.refresh();
  });
  remote.start();
  // 首屏:电脑的第一份到之前,先画上次存在手机上的(mobile.md 1c)。只留这台电脑的,换下来的那台的删掉
  const me = remote;
  void clearOtherSnapshots(scope);
  void loadSnapshot(scope).then((snap) => {
    if (!snap || remote !== me || agentsLoaded() || currentScreen() !== "remote") return;
    const d = viewOf(snap, Date.now());
    applyRemote(mapAgents(d), mapDelegates(d));
    applyLines(mapLines(d), mapStarters(d));
    setCachedAt(snap.at);
  });
  tickTimer = setInterval(tickNow, 30000);
  if (!listening && !isApp) {
    listening = true;
    try {
      // 网页版:页面宿主的 visible / hidden(App 走 nsh 的 lifecycle(),见 onLifecycle)
      host.on("visible", () => foreground(true));
      host.on("hidden", () => foreground(false));
      host.on("push.open", (d: { card?: string; tab?: string }) => openCard(String(d?.card ?? ""), String(d?.tab ?? "")));
    } catch {
      /* 没有页面宿主 */
    }
  }
}
let listening = false;
/** 是 App(没有页面宿主)还是网页。 */
let isApp = false;
export const runningInApp = () => isApp;

/** 切到后台的时刻(回到前台时按离开多久决定换新通道还是快速探活)。 */
let hiddenAt = 0;
/** 前后台:App 的 lifecycle() 和网页的 visible / hidden 都走这里,和断线重连、后台探直连共用 Remote 那一套状态。 */
function foreground(on: boolean) {
  if (!on) {
    if (!hiddenAt) hiddenAt = Date.now();
    remote?.setVisible(false);
    // 下次打开先画的那份:切后台时就写下(App 在后台可能被系统直接杀掉)
    void flushSnapshot();
    // 锁屏 / 切后台:用着手机尺寸的终端还给电脑(docs/mobile.md 第八节)
    for (const term of terms) term.pause();
    return;
  }
  const away = hiddenAt ? Date.now() - hiddenAt : 0;
  hiddenAt = 0;
  remote?.setVisible(true);
  void remote?.resume(away);
}

/** App.tsx 里 effect 读 lifecycle() 调这里(只在 App 里起作用;网页版的 lifecycle 和宿主事件重复,用宿主的)。 */
export function onLifecycle(state: "active" | "inactive" | "background") {
  if (!isApp) return;
  // inactive(控制中心、来电盖住)不算离开:连接还在
  if (state === "background") foreground(false);
  else if (state === "active" && hiddenAt) foreground(true);
}

/** 连上 / 换路时顶上一条细提示「直连 · 局域网」「经中继」,几秒后自己收起(第 9 条:不弹框)。 */
let noteTimer: ReturnType<typeof setTimeout> | undefined;
let lastRoute: RouteKind | "" = "";
function showRouteNote(kind: RouteKind, switched: boolean) {
  if (!switched && kind === lastRoute) return;
  lastRoute = kind;
  setRouteNote(switched ? t().remote.switchedTo(kind) : t().remote.via(kind));
  if (noteTimer) clearTimeout(noteTimer);
  noteTimer = setTimeout(() => setRouteNote(""), switched ? 3000 : 2200);
}

/** 电脑给了新的路线 / 第一次记下电脑指纹:存进配置(同一台电脑才存)。 */
async function rememberRoutes(key: string, routes?: Route[], fp?: string) {
  const s = await loadConfig();
  if (!s || s.key !== key) return;
  await saveConfig({ ...s, ...(routes ? { routes } : {}), ...(fp && !s.hostFp ? { hostFp: fp } : {}) });
}

/** iPhone 的 Safari 里连上了:提示一次「添加到主屏幕」(之后从图标打开就直接连上,还能收推送)。 */
let launchEnv: Launch | null = null;
let hinted = false;
function hintHomeScreen() {
  if (hinted || !keepLinkInAddress(launchEnv)) return;
  hinted = true;
  toast(t().remote.homeScreenHint, { icon: "share", ms: 6000 });
}

function stopTerms() {
  for (const term of terms) term.dispose();
  terms.clear();
  for (const c of convos) c.dispose();
  convos.clear();
}

/** 「重新请求」:被拒后再来一次(同一个设备 id)。 */
export function retryPairing() {
  if (lastCfg) startRemote(lastCfg);
}
let lastCfg: RemoteConfig | undefined;

function stopRemote() {
  remote?.stop();
  remote = undefined;
  setConnReason("");
  setConnReasons([]);
  lastRoute = "";
  if (tickTimer) clearInterval(tickTimer);
  tickTimer = undefined;
  for (const term of terms) term.dispose();
  terms.clear();
  for (const c of convos) c.dispose();
  convos.clear();
}

/** 引导页的「先看看演示」。 */
export function startDemo() {
  stopRemote();
  nav.popToRoot();
  enterDemo();
  setScreen("demo");
}

/** 走查 / 截图用(只在 `?demo=1&screen=<名字>` 下):把演示停在某一屏,不连任何电脑。
 *  引导 / 配对 / 换电脑这些页面平时要真连才看得到;`remote` 系列用演示数据假装已连上,看真连时才有的样子(设置、连不上的提示)。 */
function previewScreen(shot: string) {
  const [name, arg] = shot.split(":");
  switch (name) {
    case "guide":
    case "badkey":
    case "desktop_old":
    case "phone_old":
    case "denied":
      return setScreen(name);
    case "pending":
    case "limited":
      setPairComputer(t().settings.demoComputer);
      setPairInfo(name === "pending" ? "4821" : "", name === "limited");
      return setScreen("pending");
    case "switch":
      pendingSwitch = {
        old: { base: "http://192.168.1.20:7788", key: "a", name: t().settings.demoComputer },
        next: { base: "https://relay.dobbylab.com/c/x", key: "b", relay: true },
      };
      return setScreen("switch");
    case "empty":
      // 「都处理完了」:演示里的卡一张张答掉
      for (const a of [...waitingQueue()]) answerNow(a.id, tr({ en: "Allow", ja: "許可", zh: "允许" }));
      return;
    case "long": {
      // 长名字 / 长命令 / 长路径 / 没提交的长提问:看截断和折行
      const now = Math.floor(Date.now() / 1000);
      const long: Agent = {
        id: "long",
        tab: "t1",
        project: "api-monorepo",
        worktree: "fix-settlement-cutoff-exception-retry-with-backoff",
        branch: "fix/settlement",
        status: "waiting",
        doing: "",
        changes: [{ path: "services/settlement/src/cutoff/exceptions/retry_policy_with_exponential_backoff.rs", added: 1234, removed: 987, diff: [] }],
        ask: {
          kind: "permission",
          title: tr({ en: "Run a command", ja: "コマンドを実行", zh: "要执行命令" }),
          detail: "cd services/settlement && RUST_LOG=debug cargo test -p settlement-cutoff --features integration -- --nocapture --test-threads=1 exceptions::retry::",
          risk: "low",
          options: [
            { id: "allow", label: tr({ en: "Allow", ja: "許可", zh: "允许" }), key: "1" },
            {
              id: "always",
              label: tr({ en: "Always allow this kind", ja: "今後この種類は許可", zh: "以后这类都允许" }),
              hint: tr({ en: "Won't ask about “cargo test -p settlement-cutoff” again", ja: "「cargo test -p settlement-cutoff」は今後確認しません", zh: "「cargo test -p settlement-cutoff」以后不用问" }),
              key: "2",
            },
            { id: "deny", label: tr({ en: "Deny", ja: "拒否", zh: "拒绝" }), key: "esc" },
          ],
          minutes: 0,
          since: now - 30 * 60,
          said: [
            tr({
              en: "A long sentence to check wrapping: retries for settlement cutoff exceptions used a fixed interval; I switched to exponential backoff capped at 5 minutes, and I'll run the integration tests to make sure nothing else broke.",
              ja: "折り返しを確認するための長い一文です。決済日次締めの例外リトライは固定間隔だったので、上限 5 分の指数バックオフに変えました。ほかのテストを壊していないか、結合テストを一通り流して確認します。",
              zh: "这条很长的一句话用来看折行:结算日切的异常重试现在是固定间隔,我改成了指数退避,上限 5 分钟,下面跑一遍集成测试确认没有把别的用例弄坏。",
            }),
          ],
        },
      };
      setComputerName(`${t().settings.demoComputer} (2)`);
      setAgentsLoaded(true);
      setScreen("remote");
      setConnState("online");
      setConnRoute("lan");
      applyRemote([long, ...allAgents().map((a) => ({ ...a, tab: a.id }))]);
      bringToFront("long");
      return;
    }
    case "stale":
      // 打开时先画的缓存(mobile.md 1c):3 小时前的样子、还在接电脑,回答按钮灰着
      setComputerName(t().settings.demoComputer);
      setScreen("remote");
      setConnState("connecting");
      applyRemote(allAgents().map((a) => ({ ...a, tab: a.id })));
      setCachedAt(Date.now() - 3 * 3600_000);
      return;
    case "chat":
      // 对话页(演示数据)
      nav.push({ name: "chat", id: allAgents()[0].id });
      return;
    case "remote":
    case "reconnect": {
      setComputerName(t().settings.demoComputer);
      setAgentsLoaded(arg !== "loading");
      setScreen("remote");
      // 真连时 agent 都带着终端标签(没有的只能看);演示数据补上,卡片上才是真连时的按钮
      applyRemote(allAgents().map((a) => ({ ...a, tab: a.id })));
      if (name === "remote") {
        setConnState("online");
        setConnRoute((arg as "lan" | "tailscale" | "relay") || "relay");
      } else {
        setConnState("reconnecting");
        const r = arg && (REASONS as readonly string[]).includes(arg) ? (arg as Reason) : undefined;
        setConnReason(r ? t().remote.reasons[r] : "");
        // 走查:两条路都不通的样子(局域网够不到 + 后面那个原因)
        setConnReasons(r ? [{ kind: "lan", reason: "computer_unreachable" }, { kind: "relay", reason: r }] : []);
      }
      return;
    }
  }
}

/** 设置里的「断开这台电脑」:忘掉连接码,回引导页。 */
export async function disconnect(forget = true) {
  // 忘掉这台电脑时,存在手机上的终端内容、首屏缓存一起清掉(安全审查 L4)
  const key = remote?.cfg.key;
  if (forget && key) forgetComputer(key);
  stopRemote();
  if (forget) {
    await forgetConfig();
    // iPhone 的 Safari 里留在地址栏的连接信息也抹掉,不然一刷新又连回去
    await clearHash();
  }
  nav.popToRoot();
  clearAgents();
  setScreen("guide");
}


/** 链接里读出来的 → 要存的配置。 */
function configOf(p: Pair): StoredConfig {
  return { base: p.base, key: p.key, relay: p.relay, link: p.link, routes: p.routes, hostFp: p.fp };
}

/** 页面是 https 的网页:浏览器不许它连 http / ws 地址(混合内容),局域网 / Tailscale 那几条路不试。App(没有宿主地址)不受限。 */
const secureOnlyOf = (launch: Launch | null) => !!launch && /^https:/i.test(launch.origin);

/** 引导页「粘贴连接地址」:电脑设置里「复制」的那个链接。iPhone 上从主屏幕图标打开的网页和 Safari 不共用存储,
 *  扫码又总是在 Safari 里打开 —— 只能这样把连接交给主屏幕上的那个(推送只对它有效)。返回是否认出了链接。 */
export async function connectFromLink(text: string): Promise<boolean> {
  const p = parsePairLink(text);
  if (!p) return false;
  await adoptLink(configOf(p), await readLaunch());
  return true;
}

export async function boot() {
  await loadLangPref();
  // App:老版本存在 Storage(明文文件)里的连接码、设备钥匙先搬进钥匙串(搬不成的留着,下次再搬)
  await migrateSecrets();
  // App:系统相机扫电脑上的二维码 → `gtree://pair?k=…&v=2&…` 打开 App(启动时的那一个也会排队交过来)
  UrlScheme.on("open", ({ url }) => {
    void connectFromLink(url).then((ok) => {
      if (!ok) toast(t().guide.linkUnknown, { icon: "triangle-alert" });
    });
  });
  const launch = await readLaunch();
  const search = launch?.search ?? "";
  // 走查截图用:`&lang=en|ja|zh` 只这一次换语言(不存)
  const forced = langOf(param(search, "lang"));
  if (forced) setLangPref(forced, false);
  if (param(search, "demo") === "1") {
    startDemo();
    const shot = param(search, "screen");
    if (shot) previewScreen(shot);
    return;
  }

  const device = await deviceId();
  const deviceName = deviceNameFromUA(launch?.ua);
  // 点推送通知打开的(网页原来没开着):#open=<卡>&tab=<标签>,连上后直达那张卡
  const open = launch ? param(launch.hash, "open") : null;
  if (open !== null) {
    pendingOpen = { card: open, tab: param(launch!.hash, "tab") ?? "" };
    // 一次性的 open / tab 去掉;连接信息照 syncAddress 的规矩(iPhone 的 Safari 里留着)
    const keep = keepLinkInAddress(launch) ? linkHash(launch!.hash) : "";
    if (keep) await writeHash(keep);
    else await clearHash();
  }
  launchEnv = launch;
  isApp = !launch;
  const fromPage = launch ? pairFromPage(launch.origin, launch.hash, search) : null;
  if (fromPage) {
    const cfg = configOf(fromPage);
    // 其他浏览器 / 主屏幕上的:读到就抹(换电脑确认页期间也别留着);iPhone 的 Safari 里留着,连上后 syncAddress 再对一遍
    if (!keepLinkInAddress(launch)) await clearHash();
    return adoptLink(cfg, launch);
  }
  const saved = await loadConfig();
  if (saved) {
    // iPhone 的 Safari 里从存的配置连(地址里没有连接码):写回去,这时「添加到主屏幕」也带得上
    await syncAddress(saved, launch);
    // 网页版:页面本来就是电脑给的,地址以当前页面为准(电脑换了 IP 也不会连到旧地址)。
    // 接口是中继的 `/c/<令牌>` 时不换:以前由电脑经中继下发的页面存的就是它(当时页面和接口同在 `/c/<令牌>/`,没标 relay),
    // 现在页面挪到了中继根路径(同源,存的配置还在),拿页面地址顶替就连不上了
    const keep = !launch || saved.relay || isRelayBase(saved.base);
    const cfg: StoredConfig = keep ? saved : { ...saved, base: launch.origin, routes: normalizeRoutes([{ base: launch.origin }, ...(saved.routes ?? []).filter((r) => r.kind !== "lan")]) };
    return startRemote({ ...cfg, device, deviceName, secureOnly: secureOnlyOf(launch) });
  }
  setScreen("guide");
}

/** 终端里点了路径(真连):图片按屏幕宽取缩好的版本、放大才取原图;不是图片 / 取不到给一句人话。 */
export async function openRemotePath(tab: string, path: string, from: Rect | null) {
  if (!remote) return;
  if (!isImagePath(path)) return void toast(t().remote.fileUnsupported, { icon: "triangle-alert" });
  const w = Math.min(2048, Math.round(windowSize().width * pixelRatio()));
  try {
    const { url: preview, type } = await remote.file(tab, path, w);
    const size = await Image.getSize(preview).catch(() => ({ width: 0, height: 0 }));
    const name = path.split("/").pop() ?? path;
    const ag = [...allAgents()].find((a) => a.tab === tab);
    void openViewer(
      [
        {
          key: `remote:${tab}:${path}`,
          name,
          path,
          preview,
          full: preview,
          // 放大才去取原图:同样经加密通道取回,转成 data: 地址
          loadFull: async () => (await remote!.file(tab, path)).url,
          width: size.width || w,
          height: size.height || w,
          format: (type.split("/")[1] ?? name.split(".").pop() ?? "").replace("svg+xml", "svg").toUpperCase(),
          from: ag ? `${ag.worktree} · ${ag.project}` : undefined,
        },
      ],
      0,
      from,
    );
  } catch (e) {
    const st = e instanceof RemoteError ? e.status : 0;
    toast(
      st === 403 ? t().remote.fileForbidden : st === 404 ? t().remote.fileNotFound : st === 415 ? t().remote.fileUnsupported : st === 0 ? t().remote.fileOffline : t().remote.fileFailed,
      { icon: "triangle-alert" },
    );
  }
}
