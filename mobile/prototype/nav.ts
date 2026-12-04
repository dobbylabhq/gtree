// 导航栈:根页面是带底部标签栏的三个分区,其余页面压在上面。
import { createNavStack } from "nsh/base";

export type Route =
  | { name: "home" }
  | { name: "chat"; id: string }
  | { name: "terminal"; id: string }
  | { name: "changes"; id: string }
  | { name: "diff"; id: string; path: string }
  | { name: "conflict"; id: string }
  | { name: "simulator"; id: string };

export const nav = createNavStack<Route>([{ name: "home" }]);
