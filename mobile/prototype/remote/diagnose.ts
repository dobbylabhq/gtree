// 连不上电脑时说清原因(B13 第 7 步)。握手用的 WS 失败时浏览器拿不到任何细节,所以另探一下 `<基址>/healthz`:
// - 局域网 / Tailscale:网页就是电脑发的(同源),探得到 = 电脑在、只是加密连接没建起来;探不到 = 网络够不到电脑。
// - 中继:中继在电脑没连上来时回 502 + `x-relay-tunnel-offline`;探不到 = 连中继本身失败。电脑的 /healthz 带 CORS 头,跨源读得到。
// 纯判断(`reasonOf`)和发请求(`diagnose`)分开,前者好测。

export type Reason =
  | "phone_offline" // 手机自己没网
  | "computer_unreachable" // 局域网:够不到电脑
  | "tailscale_unreachable" // Tailscale 地址:够不到电脑
  | "relay_unreachable" // 连不上中继
  | "computer_offline" // 中继在,电脑没连上中继
  | "computer_slow" // 电脑没及时回应
  | "computer_up"; // 电脑能探到,但加密连接没建起来

export interface Probe {
  online: boolean;
  relay: boolean;
  /** 电脑 / 中继的地址主机名(认 Tailscale 的 100.64/10) */
  host: string;
  /** 探 /healthz 的结果:undefined = 请求本身失败(网络 / 超时) */
  status?: number;
  relayOffline?: boolean;
}

export function isTailscaleHost(host: string): boolean {
  const m = /^100\.(\d+)\.\d+\.\d+$/.exec(host);
  return !!m && +m[1] >= 64 && +m[1] <= 127;
}

export function reasonOf(p: Probe): Reason {
  if (!p.online) return "phone_offline";
  if (p.status === undefined) {
    if (p.relay) return "relay_unreachable";
    return isTailscaleHost(p.host) ? "tailscale_unreachable" : "computer_unreachable";
  }
  if (p.relay && (p.relayOffline || p.status === 502)) return "computer_offline";
  if (p.status === 504) return "computer_slow";
  if (p.status >= 200 && p.status < 300) return "computer_up";
  return p.relay ? "computer_offline" : "computer_unreachable";
}

/** 全部原因(测试、演示参数核对用)。一句话的文案(说清原因 + 该怎么办)在 i18n/remote.ts 的 `reasons`,三语。 */
export const REASONS: readonly Reason[] = [
  "phone_offline",
  "computer_unreachable",
  "tailscale_unreachable",
  "relay_unreachable",
  "computer_offline",
  "computer_slow",
  "computer_up",
];

/** 探一下,返回原因。最多 5 秒。 */
export async function diagnose(base: string, relay: boolean): Promise<Reason> {
  let host = "";
  try {
    host = new URL(base).hostname;
  } catch {
    /* 地址不对:按够不到处理 */
  }
  const online = typeof navigator === "undefined" || navigator.onLine !== false;
  const p: Probe = { online, relay, host };
  if (online) {
    const ctl = new AbortController();
    const timer = setTimeout(() => ctl.abort(), 5000);
    try {
      const res = await fetch(`${base}/healthz`, { cache: "no-store", signal: ctl.signal });
      p.status = res.status;
      p.relayOffline = res.headers.get("x-relay-tunnel-offline") !== null;
    } catch {
      /* 网络错误 / 超时 / 跨源被挡:status 留空 */
    } finally {
      clearTimeout(timer);
    }
  }
  return reasonOf(p);
}
