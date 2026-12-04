// 点一个 agent 去哪(mobile.md 1c「入口统一走对话页」):Claude Code 的会话一律先进对话页(右上角有终端入口);
// 别的 agent 没有会话记录可读,进终端页。真连时不在 gtree 终端里的只能看状态,给一句话。
// 例外:「等你」卡片上的「去终端里回答」(那是只能在终端里答的问题)直接进终端,不走这里。
import type { Agent } from "../data";
import { t } from "../i18n";
import { nav } from "../nav";
import { isRemote } from "../source";
import { toast } from "../ui/toast";

/** 是不是 Claude Code(老电脑不给 `agent` 字段,按 Claude Code 算;演示数据也是)。 */
export const isClaude = (a: Pick<Agent, "program">) => !a.program || a.program === "claude";

/** 这个 agent 默认进哪一页。 */
export const pageFor = (a: Pick<Agent, "program">): "chat" | "terminal" => (isClaude(a) ? "chat" : "terminal");

export function openAgent(a: Agent | undefined) {
  if (!a) return;
  if (isRemote() && !a.tab) return void toast(t().home.notInGtree, { icon: "triangle-alert", ms: 2800 });
  nav.push({ name: pageFor(a), id: a.id });
}
