// 推送(B13 第 8 步):这台手机在电脑上开没开「有 agent 停下来等你就推送」,以及开 / 关。
// 订阅由页面宿主(host.js)向浏览器要,经加密通道交给电脑(电脑按设备存,用它直接给推送服务发,不经中继)。
// iPhone 上网页推送只对「添加到主屏幕」后从图标打开的网页生效;局域网直连(http)浏览器不给推送。
import { host, signal } from "nsh";
import type { Remote } from "./client";
import { RemoteError } from "./errors";
import { t } from "../i18n";

/** ok 能开;insecure 不是 https(局域网 / Tailscale 直连);ios-home iPhone 要先添加到主屏幕;none 浏览器不支持;
 *  nohost 不是网页版(iOS App 以后走 APNs);computer 电脑这边不提供推送(老版本)。 */
export type PushSupport = "ok" | "insecure" | "ios-home" | "none" | "nohost" | "computer" | "unknown";

export interface PushView {
  support: PushSupport;
  /** 电脑上开着(订阅存在电脑那边,而且这台手机自己也还有这份订阅) */
  on: boolean;
  /** 系统通知权限被关了 */
  denied: boolean;
  busy: boolean;
  /** 刚才开 / 关失败的一句话 */
  error: string;
}

const view = signal<PushView>({ support: "unknown", on: false, denied: false, busy: false, error: "" });
export const pushView = () => view();

interface HostState {
  support: PushSupport;
  permission?: string;
  sub?: { endpoint?: string } | null;
}

async function hostState(): Promise<HostState> {
  try {
    const r = (await host.call("push.state", {})) as HostState | null;
    return r && typeof r === "object" ? r : { support: "nohost" };
  } catch {
    return { support: "nohost" };
  }
}

/** 重新看一遍(进设置页、连上电脑时)。 */
export async function refreshPush(remote: Remote | undefined) {
  const h = await hostState();
  let on = false;
  let support = h.support;
  if (remote && support === "ok") {
    try {
      const info = await remote.pushInfo();
      // 电脑上关了(设置里点了「关推送」/ 移除过设备)就是关;手机这边订阅没了(清了网站数据)也是关
      on = info.on && !!h.sub;
    } catch (e) {
      if (e instanceof RemoteError && e.status === 501) support = "computer";
    }
  }
  view.set({ ...view(), support, on, denied: h.permission === "denied", busy: false });
}

const ERR: Record<string, () => string> = {
  denied: () => t().home.pushDenied,
  dismissed: () => t().home.pushDismissed,
  unsupported: () => t().home.pushUnsupported,
};

export async function setPushOn(remote: Remote | undefined, on: boolean) {
  if (!remote || view().busy) return;
  view.set({ ...view(), busy: true, error: "" });
  try {
    if (on) {
      const { key } = await remote.pushInfo();
      const r = (await host.call("push.subscribe", { key }, { timeout: 60000 })) as { sub?: unknown; error?: string };
      if (!r || !r.sub) throw new Error(ERR[r?.error ?? ""]?.() ?? t().home.pushFailed);
      await remote.setPush(r.sub);
    } else {
      // 先让电脑别发,再退订(退订失败也不要紧:电脑已经不发了)
      await remote.setPush(null);
      await host.call("push.unsubscribe", {}).catch(() => {});
    }
    await refreshPush(remote);
  } catch (e) {
    const msg = e instanceof RemoteError ? (e.status === 0 ? t().home.pushOffline : t().home.pushRejected) : e instanceof Error && e.message ? e.message : t().home.pushFailed;
    await refreshPush(remote);
    view.set({ ...view(), busy: false, error: msg });
  }
}
