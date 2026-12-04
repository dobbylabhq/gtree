// 数据从哪来:演示(假数据)/ 真连桌面 gtree;以及连接本身的状态。独立一个文件,store 和 remote 都读它,免得互相引用。
import { signal } from "nsh";
import type { Reason } from "./remote/diagnose";

/** pending:连接码对、等电脑上点「允许」;denied:电脑拒绝了这台手机。
 *  boot:还在读地址 / 存的连接码;guide:没连过、也没选演示 → 引导页;badkey:连接码被电脑拒了;demo / remote:正常界面。 */
export type Screen = "boot" | "guide" | "badkey" | "desktop_old" | "phone_old" | "switch" | "pending" | "denied" | "demo" | "remote";
const screen = signal<Screen>("boot");
export const currentScreen = () => screen();
export const setScreen = (s: Screen) => screen.set(s);
export const isRemote = () => screen() === "remote";
export const isDemo = () => screen() === "demo";

/** 连接状态(只在 remote 下有意义):connecting 第一次接;online 通着;reconnecting 断了正在重连。 */
export type ConnState = "connecting" | "online" | "reconnecting";
const conn = signal<ConnState>("connecting");
export const connState = () => conn();
export const setConnState = (s: ConnState) => conn.set(s);
/** 连不上时探出的原因(一句话,连上后清空)。 */
const connReasonSig = signal("");
export const connReason = () => connReasonSig();
export const setConnReason = (s: string) => connReasonSig.set(s);

/** 连着时走的是哪条路(局域网 / Tailscale / 中继);没连上时空。 */
const routeSig = signal<"" | "lan" | "tailscale" | "relay">("");
export const connRoute = () => routeSig();
export const setConnRoute = (r: "" | "lan" | "tailscale" | "relay") => routeSig.set(r);

/** 电脑名(hello 给的);演示下是个假名字。 */
const computer = signal("MacBook Pro");
export const computerName = () => computer();
export const setComputerName = (n: string) => computer.set(n);

/** remote 下:第一份 agents 到了没有(没到之前不能显示「都处理完了」)。 */
const loaded = signal(false);
export const agentsLoaded = () => loaded();
export const setAgentsLoaded = (v: boolean) => loaded.set(v);

/** remote 下:现在显示的是上次存在手机上的状态(mobile.md 1c 首屏缓存),值是那份状态存下的时刻(ms);0 = 是电脑刚给的。
 *  用缓存时 agentsLoaded() 仍是 false(推送直达等「要真数据」的逻辑照旧等),界面按「有内容、但是旧的」画。 */
const cachedAtSig = signal(0);
export const cachedAt = () => cachedAtSig();
export const setCachedAt = (ms: number) => cachedAtSig.set(ms);
/** 有东西可画:电脑给的第一份到了,或者先用着缓存。 */
export const hasView = () => loaded() || cachedAtSig() > 0;

/** 当前时间(秒),真连时每 30 秒走一次,「等了几分钟」跟着它算。 */
const now = signal(Math.floor(Date.now() / 1000));
export const nowSec = () => now();
export const tickNow = () => now.set(Math.floor(Date.now() / 1000));

/** pending / denied 页上写的电脑名。 */
const pairComputer = signal("");
export const pairComputerName = () => pairComputer() || computerName();
export const setPairComputer = (n: string) => pairComputer.set(n);
/** 每条路为什么不通(连不上时探出来的;连上后清空)。顶部细提示点开看。 */
export type RouteReason = { kind: "lan" | "tailscale" | "relay"; reason: Reason };
const reasonsSig = signal<RouteReason[]>([]);
export const connReasons = () => reasonsSig();
export const setConnReasons = (l: RouteReason[]) => reasonsSig.set(l);

/** 能不能放心点回答按钮:回到前台还没确认通着、断着时是 false(按钮置灰)。演示里总是 true。 */
const linkOkSig = signal(true);
export const linkOk = () => screen() !== "remote" || (conn() === "online" && linkOkSig());
export const setLinkOk = (v: boolean) => linkOkSig.set(v);

/** 连上 / 换路时顶上那条细提示的字(几秒后清空)。 */
const routeNoteSig = signal("");
export const routeNote = () => routeNoteSig();
export const setRouteNote = (s: string) => routeNoteSig.set(s);

/** pending 页上的配对校验码(电脑给的 4 位数),和「电脑那边最近请求太多、这次没弹提示」。 */
const pairCheckSig = signal("");
const pairLimitedSig = signal(false);
export const pairCheck = () => pairCheckSig();
export const pairLimited = () => pairLimitedSig();
export const setPairInfo = (check: string, limited: boolean) => {
  pairCheckSig.set(check);
  pairLimitedSig.set(limited);
};
