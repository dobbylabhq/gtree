// 浮层栈:纯键盘也能关(Esc / ⌘W 先关最上面那一层)。每个浮层打开时登记一个「关掉自己」的函数,
// 全局的 Esc 只调最上面那个。终端获得焦点、没有浮层时 Esc 不走这里,仍然发给终端(网页那头只在有浮层时才把 Esc 交上来)。
import { cleanup, effect, keymap, signal } from "nsh";

const stack: { id: number; close: () => void }[] = [];
let seq = 0;
const depth = signal(0);
/** 现在有没有浮层开着(终端据此决定 Esc 归谁)。 */
export const overlayOpen = () => depth() > 0;

/** 登记一个浮层;返回撤销函数(浮层关掉 / 组件卸载时调)。 */
export function pushOverlay(close: () => void): () => void {
  const id = ++seq;
  stack.push({ id, close });
  depth.set(stack.length);
  return () => {
    const i = stack.findIndex((o) => o.id === id);
    if (i >= 0) stack.splice(i, 1);
    depth.set(stack.length);
  };
}

/** 关掉最上面那一层;有浮层返回 true。 */
export function closeTopOverlay(): boolean {
  const top = stack[stack.length - 1];
  if (!top) return false;
  top.close();
  return true;
}

/** 跟着「开着没有」登记:给 Sheet 这类由 open 属性控制的浮层用。 */
export function trackOverlay(isOpen: () => boolean, close: () => void) {
  let off: (() => void) | undefined;
  effect(() => {
    const o = isOpen();
    if (o && !off) off = pushOverlay(close);
    else if (!o && off) {
      off();
      off = undefined;
    }
  });
  cleanup(() => off?.());
}

/** App 根上调一次:Esc / ⌘W 关最上层。 */
export function bindOverlayKeys() {
  keymap.bind({ escape: () => void closeTopOverlay(), "mod+w": () => void closeTopOverlay() }, { when: "always" });
}
