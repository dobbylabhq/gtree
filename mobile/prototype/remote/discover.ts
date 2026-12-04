// 局域网里找自己那台电脑(规则在 mdns.ts):iOS App 里用原生模块的 Bonjour 浏览,网页版没有这个能力,返回空。
import { Bonjour } from "gtree/native";
import type { Route } from "./route";
import { BROWSE_MS, MDNS_SERVICE, mdnsMarker, routesFromFound } from "./mdns";

/** 这台设备能不能浏览局域网(iOS App 里能;网页版不能)。 */
export function canDiscover(): boolean {
  try {
    return Bonjour.available();
  } catch {
    return false;
  }
}

/** 浏览几秒,找连接码 `code` 那台电脑的局域网地址。找不到 / 没权限 / 不支持都返回空(只是线索,不报错)。 */
export async function discoverComputer(code: string, ms = BROWSE_MS): Promise<Route[]> {
  if (!canDiscover()) return [];
  const marker = mdnsMarker(code);
  try {
    const found = await Bonjour.browse(MDNS_SERVICE, [marker], ms);
    const routes = routesFromFound(found, marker);
    console.log(`[mdns] browse: ${found.length} found, ${routes.length} usable`);
    return routes;
  } catch (e) {
    // policy_denied = 没给本地网络权限(局域网直连本来也连不上,设置里那条原因会说)
    console.log(`[mdns] browse failed: ${String(e)}`);
    return [];
  }
}
