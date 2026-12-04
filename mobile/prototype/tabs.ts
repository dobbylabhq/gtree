// 底部标签栏选中的分区:0 等你、1 全部、2 设置。
import { signal } from "nsh";

const tab = signal(0);
export const currentTab = () => tab();
export const setTab = (i: number) => tab.set(i);
