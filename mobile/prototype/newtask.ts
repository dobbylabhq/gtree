// 手机上新开任务(mobile.md 1b)的选线规则:默认选哪条、「最近」列哪几条、按项目分组、搜索。都是纯函数(newtask.test.mjs)。
import type { Line } from "./remote/map";

/** 「最近」最多几条 */
export const RECENT_MAX = 5;

/** 默认选哪条:①上次从手机派活用的那条,而且现在没人在干活、也没在等你;②最近有动静、现在没人的线;③最近那个项目的主目录;④第一条。
 *  故意避开正在干活的线:两个 agent 在同一个目录里会改到同一批文件。 */
export function pickDefault(lines: Line[], lastPath?: string | null): Line | undefined {
  if (!lines.length) return undefined;
  const free = (l: Line) => l.status === "idle";
  const last = lastPath ? lines.find((l) => l.path === lastPath) : undefined;
  if (last && free(last)) return last;
  const recent = lines.filter((l) => l.activeAt > 0 && free(l)).sort((a, b) => b.activeAt - a.activeAt);
  if (recent.length) return recent[0];
  const top = projectOrder(lines)[0];
  return lines.find((l) => l.project === top && l.main && free(l)) ?? lines.find(free) ?? lines[0];
}

/** 「最近」:有过动静的线,新的在前,最多 RECENT_MAX 条。 */
export function recentLines(lines: Line[]): Line[] {
  return lines
    .filter((l) => l.activeAt > 0)
    .sort((a, b) => b.activeAt - a.activeAt)
    .slice(0, RECENT_MAX);
}

/** 项目的顺序:最近有动静的项目在前,其余按名字。 */
export function projectOrder(lines: Line[]): string[] {
  const at = new Map<string, number>();
  for (const l of lines) at.set(l.project, Math.max(at.get(l.project) ?? 0, l.activeAt));
  return [...at.keys()].sort((a, b) => (at.get(b)! - at.get(a)!) || a.localeCompare(b));
}

/** 按项目分组(组内主目录在前,其余按最近动静、再按名字)。 */
export function groupLines(lines: Line[]): { project: string; lines: Line[] }[] {
  return projectOrder(lines).map((project) => ({
    project,
    lines: lines
      .filter((l) => l.project === project)
      .sort((a, b) => Number(b.main) - Number(a.main) || b.activeAt - a.activeAt || a.name.localeCompare(b.name)),
  }));
}

/** 搜索:项目名、线的名字、分支,不分大小写,空格分开的每个词都要命中。 */
export function matchLines(lines: Line[], q: string): Line[] {
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return lines;
  return lines.filter((l) => {
    const hay = `${l.project} ${l.name} ${l.branch}`.toLowerCase();
    return words.every((w) => hay.includes(w));
  });
}

/** 默认用哪个 agent:这台手机上次用的(电脑上还装着);没有就 Claude Code;再没有就第一个。 */
export function pickStarter<T extends { id: string }>(starters: T[], lastId?: string | null): T | undefined {
  return starters.find((s) => s.id === lastId) ?? starters.find((s) => s.id === "claude") ?? starters[0];
}

/** 一次请求的 id(断线重发、点了两下,电脑只开一个)。 */
export function newRid(): string {
  const b = crypto.getRandomValues(new Uint8Array(12));
  return Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
}
