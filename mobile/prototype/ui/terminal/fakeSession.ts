// 假的「连接」:在手机上模拟桌面那头的 PTY 里跑着的 Claude Code。
// 真实版本里这些字节来自桌面 gtree 的终端(经中继推过来),输入原样写回 PTY;这里用定时器自己产。
//
// 它写的是 Claude Code 真会写的那些东西:备用屏(?1049)、鼠标上报(?1000 + SGR ?1006)、括号粘贴(?2004)、
// 同步更新(?2026 h/l 包住每一帧)、真彩 / 256 色、粗体 / 暗淡 / 斜体 / 下划线、diff 的红绿底、方框线、
// 中文(两格宽)、spinner 只重画一行。^C 退出到 shell(普通屏、关鼠标上报),在 shell 里敲 claude 再回来。
import type { Agent } from "../../data";
import { t as tx } from "../../i18n";
import type { TerminalConn } from "./Terminal";

type Seg = [sgr: string, text: string];
type Line = Seg[];

const E = "\x1b";
const DIM = "38;5;245";
const BOX = "38;5;244";
const ORANGE = "38;2;215;119;87"; // Claude Code 的品牌橙(程序自己写死的颜色)
const SPINNER = ["·", "✢", "✳", "✶", "✻", "✽", "✻", "✶", "✳", "✢"];

/** 东亚宽字符占两格(够这里用的近似 wcwidth)。 */
function cw(ch: string): number {
  const c = ch.codePointAt(0)!;
  if (c < 0x1100) return 1;
  if (
    c <= 0x115f ||
    (c >= 0x2e80 && c <= 0xa4cf && c !== 0x303f) ||
    (c >= 0xac00 && c <= 0xd7a3) ||
    (c >= 0xf900 && c <= 0xfaff) ||
    (c >= 0xfe30 && c <= 0xfe4f) ||
    (c >= 0xff00 && c <= 0xff60) ||
    (c >= 0xffe0 && c <= 0xffe6) ||
    (c >= 0x1f300 && c <= 0x1f64f) ||
    (c >= 0x1f900 && c <= 0x1f9ff) ||
    (c >= 0x20000 && c <= 0x3fffd)
  )
    return 2;
  return 1;
}
const widthOf = (s: string) => [...s].reduce((n, ch) => n + cw(ch), 0);

/** 一行(带样式)按列宽折成若干屏幕行,每段开头重新设样式。 */
function wrap(line: Line, cols: number): string[] {
  const rows: string[] = [];
  let cur = "";
  let used = 0;
  for (const [sgr, text] of line) {
    cur += `${E}[0${sgr ? `;${sgr}` : ""}m`;
    for (const ch of text) {
      const w = cw(ch);
      if (used + w > cols) {
        rows.push(`${cur}${E}[0m`);
        cur = `${E}[0${sgr ? `;${sgr}` : ""}m`;
        used = 0;
      }
      cur += ch;
      used += w;
    }
  }
  rows.push(`${cur}${E}[0m`);
  return rows;
}
/** 只取能放下的部分(不折行),返回内容和用了几格。 */
function clip(line: Line, cols: number): [string, number] {
  let out = "";
  let used = 0;
  for (const [sgr, text] of line) {
    out += `${E}[0${sgr ? `;${sgr}` : ""}m`;
    for (const ch of text) {
      const w = cw(ch);
      if (used + w > cols) return [`${out}${E}[0m`, used];
      out += ch;
      used += w;
    }
  }
  return [`${out}${E}[0m`, used];
}

export interface FakeSessionOptions {
  agent: Agent;
  /** 在终端里选了权限菜单的某一项(看懂模式的原生面板也走这里:它发的是同样的按键)。 */
  onAnswer?: (index: number, label: string) => void;
  log?: (msg: string) => void;
}

export class FakeClaudeSession implements TerminalConn {
  private listeners = new Set<(d: string) => void>();
  private cols = 50;
  private rows = 30;
  private mode: "claude" | "shell" = "shell";
  private transcript: Line[] = [];
  private prompt = "";
  private working = false;
  private workStart = 0;
  private spin = 0;
  private verb = 0;
  private scrollOff = 0;
  private menu: { title: string; detail: string; reason: string; options: string[]; sel: number } | null = null;
  private shellLine = "";
  private script: Line[][] = [];
  private scriptAt = 0;
  private loop = 0;
  private timers: ReturnType<typeof setInterval>[] = [];
  private stressTimer: ReturnType<typeof setInterval> | undefined;
  private stressFrame = 0;
  /** 统计:发出去的字节、帧数(测量用)。 */
  stats = { bytes: 0, frames: 0, inputs: 0 };

  constructor(private o: FakeSessionOptions) {
    const a = o.agent;
    this.buildTranscript(a);
    if (a.ask) {
      const ask = a.ask;
      this.menu =
        ask.kind === "permission"
          ? {
              // 演示数据的标题按语言变:认「修改 / 編集 / edit」
              title: /修改|編集|edit/i.test(ask.title) ? "Edit file" : "Bash command",
              detail: ask.detail ?? "",
              reason: ask.reason ?? "",
              options: ["Yes", "Yes, and don't ask again", "No, and tell Claude what to do differently (esc)"],
              sel: 0,
            }
          : { title: ask.detail ?? "", detail: "", reason: ask.reason ?? "", options: ask.options.map((x) => x.label), sel: 0 };
    }
    if (a.status === "working") this.startWork();
    this.timers.push(setInterval(() => this.tick(), 110));
  }

  // ───────── TerminalConn ─────────

  subscribe(onOutput: (data: string) => void): () => void {
    this.listeners.add(onOutput);
    // 新接上的终端先拿到一整屏(真实现里是桌面发来的快照)
    onOutput(this.snapshot());
    return () => this.listeners.delete(onOutput);
  }

  resize(cols: number, rows: number) {
    if (cols === this.cols && rows === this.rows) return;
    this.cols = cols;
    this.rows = rows;
    this.o.log?.(`resize → ${cols}×${rows}`);
    if (this.mode === "claude") this.redraw();
  }

  send(data: string) {
    this.stats.inputs++;
    this.o.log?.(`→ 桌面 ${JSON.stringify(data).slice(0, 80)}`);
    let s = data.replace(/\x1b\[20[01]~/g, "");
    while (s.length) {
      const m = /^\x1b\[<(\d+);(\d+);(\d+)([Mm])/.exec(s);
      if (m) {
        this.mouse(Number(m[1]));
        s = s.slice(m[0].length);
        continue;
      }
      const k = /^(\x1b\[[ABCDZ]|\x1bO[ABCD]|\x1b\[[0-9;]*~)/.exec(s);
      if (k) {
        this.key(k[0].replace("\x1bO", "\x1b["));
        s = s.slice(k[0].length);
        continue;
      }
      const ch = String.fromCodePoint(s.codePointAt(0)!);
      s = s.slice(ch.length);
      if (ch < " " || ch === "\x7f") this.key(ch);
      else this.text(ch);
    }
  }

  /** 停掉定时器(页面离开时)。 */
  dispose() {
    this.timers.forEach(clearInterval);
    if (this.stressTimer) clearInterval(this.stressTimer);
    this.listeners.clear();
  }

  /** 测量用:按 fps 整屏重画(每帧每行都变,比真 Claude Code 重得多)。0 = 停。 */
  stress(fps: number) {
    if (this.stressTimer) clearInterval(this.stressTimer);
    this.stressTimer = undefined;
    if (fps > 0) this.stressTimer = setInterval(() => {
        this.stressFrame++;
        this.redraw(true);
      }, 1000 / fps);
  }

  // ───────── 输出 ─────────

  private emit(d: string) {
    this.stats.bytes += d.length;
    this.stats.frames++;
    for (const l of this.listeners) l(d);
  }

  private snapshot(): string {
    if (this.mode === "shell") {
      // 一开始在 shell 里:先有一段普通屏的历史(回滚区里能翻),再进 claude
      const out = this.shellHistory() + this.shellPrompt() + "claude --resume\r\n";
      this.mode = "claude";
      return out + this.enterClaude();
    }
    return `${E}[?1049h${E}[?1000h${E}[?1006h${E}[?2004h` + this.frame();
  }

  private enterClaude() {
    this.mode = "claude";
    this.scrollOff = 0;
    return `${E}[?1049h${E}[?1000h${E}[?1006h${E}[?2004h${E}[?25l` + this.frame();
  }

  private redraw(stress = false) {
    if (this.mode === "claude") this.emit(this.frame(stress));
  }

  /** 整屏:上面是对话记录(从底往上排),下面是 spinner + 输入框 / 权限菜单 + 状态行。 */
  private frame(stress = false): string {
    const { cols, rows } = this;
    const bottom: string[] = [];
    let cursor: [number, number] | null = null;
    if (this.menu) {
      bottom.push(...this.menuRows());
    } else {
      bottom.push(this.working ? this.spinnerRow() : "");
      bottom.push("");
      const inner = Math.max(4, cols - 2);
      const p = this.prompt;
      // 输入框里只显示放得下的尾巴
      let shown = p;
      while (widthOf(shown) > inner - 3) shown = [...shown].slice(1).join("");
      const used = 2 + widthOf(shown);
      bottom.push(`${E}[${BOX}m╭${"─".repeat(inner)}╮${E}[0m`);
      bottom.push(`${E}[${BOX}m│${E}[0m > ${shown}${" ".repeat(Math.max(0, inner - 1 - used))}${E}[${BOX}m│${E}[0m`);
      bottom.push(`${E}[${BOX}m╰${"─".repeat(inner)}╯${E}[0m`);
      cursor = [rows - 2, 5 + widthOf(shown)];
    }
    bottom.push(this.statusRow());

    const avail = Math.max(1, rows - bottom.length);
    let all: string[];
    if (stress) {
      all = [];
      const base = this.stressFrame;
      for (let i = 0; i < avail; i++) {
        const src = this.transcript[(base + i) % this.transcript.length] ?? [["", ""]];
        all.push(clip([...src, [DIM, ` #${base + i}`]], cols)[0]);
      }
    } else {
      all = this.transcript.flatMap((l) => wrap(l, cols));
    }
    const maxOff = Math.max(0, all.length - avail);
    if (this.scrollOff > maxOff) this.scrollOff = maxOff;
    const end = all.length - this.scrollOff;
    const top = all.slice(Math.max(0, end - avail), end);
    while (top.length < avail) top.unshift("");

    let out = `${E}[?2026h${E}[?25l${E}[H`;
    const lines = [...top, ...bottom].slice(0, rows);
    lines.forEach((l, i) => {
      out += l + `${E}[0m${E}[K`;
      if (i < lines.length - 1) out += "\r\n";
    });
    out += `${E}[J`;
    if (cursor && !this.scrollOff) out += `${E}[${cursor[0]};${cursor[1]}H${E}[?25h`;
    out += `${E}[?2026l`;
    return out;
  }

  private spinnerRow(): string {
    const secs = Math.floor((Date.now() - this.workStart) / 1000);
    const tokens = (0.4 + secs * 0.09).toFixed(1);
    return clip(
      [
        [ORANGE, `${SPINNER[this.spin % SPINNER.length]} ${tx().term.demo.verbs[this.verb % tx().term.demo.verbs.length]}… `],
        ["2", `(${secs}s · ↑ ${tokens}k tokens · ${tx().term.demo.interrupt})`],
      ],
      this.cols,
    )[0];
  }

  private statusRow(): string {
    const d = tx().term.demo;
    const right = this.scrollOff ? d.scrolled(this.scrollOff) : this.menu ? d.waiting : d.autoAccept;
    const color = this.scrollOff ? "38;5;110" : this.menu ? "38;2;248;113;113" : "38;5;114";
    return clip([["2", d.shortcuts], [color, right]], this.cols)[0];
  }

  private menuRows(): string[] {
    const m = this.menu!;
    const inner = Math.max(6, this.cols - 4);
    const row = (line: Line) => {
      const [s, used] = clip(line, inner);
      return `${E}[${BOX}m│${E}[0m ${s}${" ".repeat(Math.max(0, inner - used))} ${E}[${BOX}m│${E}[0m`;
    };
    const rows = [`${E}[${BOX}m╭${"─".repeat(inner + 2)}╮${E}[0m`, row([["1", m.title]])];
    if (m.detail) rows.push(row([["", `  ${m.detail}`]]));
    if (m.reason) rows.push(row([[DIM, `  ${m.reason}`]]));
    rows.push(row([["", ""]]));
    rows.push(row([["", "Do you want to proceed?"]]));
    m.options.forEach((o, i) =>
      rows.push(row(i === m.sel ? [["38;5;110", `❯ ${i + 1}. ${o}`]] : [["", `  ${i + 1}. ${o}`]])),
    );
    rows.push(`${E}[${BOX}m╰${"─".repeat(inner + 2)}╯${E}[0m`);
    return rows;
  }

  /** spinner 一跳:只重画 spinner 那一行(同步更新包住),不整屏。 */
  private tick() {
    if (this.mode !== "claude" || this.stressTimer) return;
    if (this.working && !this.menu) {
      this.spin++;
      const r = this.rows - 5;
      const back = !this.scrollOff ? `${E}[${this.rows - 2};${5 + widthOf(this.shownPrompt())}H${E}[?25h` : "";
      this.emit(`${E}[?2026h${E}[?25l${E}[${r};1H${this.spinnerRow()}${E}[K${back}${E}[?2026l`);
      // 隔一会儿往记录里加一行(流式输出)
      if (this.spin % 9 === 0) this.advance();
    }
  }

  private shownPrompt() {
    let shown = this.prompt;
    while (widthOf(shown) > Math.max(4, this.cols - 2) - 3) shown = [...shown].slice(1).join("");
    return shown;
  }

  private startWork() {
    this.working = true;
    this.workStart = Date.now();
    this.verb++;
  }

  /** 按剧本往记录里加下一段;剧本放完就换个计数接着放(在干活的 agent 一直有输出)。 */
  private advance() {
    if (!this.script.length) return;
    const chunk = this.script[this.scriptAt % this.script.length];
    this.scriptAt++;
    if (this.scriptAt % this.script.length === 0) this.loop++;
    const n = this.loop;
    this.transcript.push(...chunk.map((l) => l.map(([s, t]) => [s, t.replace("{n}", String(n * 7 + this.scriptAt))] as Seg)));
    if (this.transcript.length > 2000) this.transcript.splice(0, this.transcript.length - 2000);
    if (this.scrollOff) this.scrollOff += chunk.length; // 正在往上翻时别把人拽回底部
    this.redraw();
  }

  // ───────── 输入 ─────────

  private mouse(btn: number) {
    if (this.mode !== "claude") return;
    if (btn === 64) this.scrollOff += 3;
    else if (btn === 65) this.scrollOff = Math.max(0, this.scrollOff - 3);
    else return;
    this.redraw();
  }

  private key(k: string) {
    if (this.mode === "shell") return this.shellKey(k);
    const m = this.menu;
    if (m) {
      if (k === `${E}[A`) m.sel = (m.sel + m.options.length - 1) % m.options.length;
      else if (k === `${E}[B` || k === "\t") m.sel = (m.sel + 1) % m.options.length;
      else if (k === "\r") return this.choose(m.sel);
      else if (k === E) return this.choose(m.options.length - 1);
      this.redraw();
      return;
    }
    switch (k) {
      case "\r": {
        const text = this.prompt.trim();
        this.prompt = "";
        this.scrollOff = 0;
        if (text) {
          this.transcript.push([], [["48;5;236;38;5;252", `> ${text}`]], []);
          this.startWork();
          setTimeout(() => {
            this.transcript.push([["1", "⏺"], ["", tx().term.demo.gotIt], ["4", "crates/gtree-net/src/relay.rs:84"], ["", tx().term.demo.gotItTail]], []);
            if (this.o.agent.status !== "working") this.working = false;
            this.redraw();
          }, 1600);
        }
        break;
      }
      case "\x7f":
        this.prompt = [...this.prompt].slice(0, -1).join("");
        break;
      case E:
        if (this.working) {
          this.working = false;
          this.transcript.push([[DIM, "  ⎿  "], ["38;2;248;113;113", "Interrupted by user"]], []);
        }
        break;
      case "\x03":
        if (this.prompt) this.prompt = "";
        else return this.exitClaude();
        break;
      case `${E}[Z`:
        this.transcript.push([[DIM, tx().term.demo.modeSwitched]]);
        break;
      default:
        return;
    }
    this.redraw();
  }

  private text(ch: string) {
    if (this.mode === "shell") {
      this.shellLine += ch;
      this.emit(ch);
      return;
    }
    const m = this.menu;
    if (m) {
      const i = Number(ch) - 1;
      if (i >= 0 && i < m.options.length) this.choose(i);
      return;
    }
    this.prompt += ch;
    this.scrollOff = 0;
    this.redraw();
  }

  private choose(i: number) {
    const m = this.menu!;
    const label = m.options[i].replace(/ \(esc\)$/, "");
    this.menu = null;
    this.transcript.push([["38;5;110", `  ❯ ${i + 1}. ${label}`]], []);
    if (m.title === "Bash command" && i < 2) {
      this.transcript.push([["1", "⏺ Bash"], ["", `(${m.detail})`]], [[DIM, "  ⎿  Running…"]], []);
      this.startWork();
    } else if (i === m.options.length - 1 && m.title.includes(" ")) {
      this.transcript.push([["1", "⏺"], ["", tx().term.demo.holdOff]], []);
      this.working = false;
    } else {
      this.transcript.push([["1", "⏺"], ["", tx().term.demo.goWith(label)]], []);
      this.startWork();
    }
    this.o.onAnswer?.(i, label);
    this.redraw();
  }

  // ───────── shell(普通屏,回滚区) ─────────

  private shellPrompt() {
    const a = this.o.agent;
    return `${E}[38;5;110m~/${a.project}/.worktrees/${a.worktree}${E}[0m ${E}[2m(${a.branch})${E}[0m $ `;
  }

  private shellHistory(): string {
    const a = this.o.agent;
    let out = this.shellPrompt() + "git log --oneline --stat -20\r\n";
    const files = a.changes.length ? a.changes.map((c) => c.path) : ["src/main.rs"];
    for (let i = 0; i < 20; i++) {
      const hash = ((0x9e3779b1 * (i + 7)) >>> 0).toString(16).slice(0, 7);
      out += `${E}[33m${hash}${E}[0m ${tx().term.demo.commits[i % 5]} (#${120 - i})\r\n`;
      out += ` ${files[i % files.length]} | ${(i * 7) % 40 + 2} ${E}[32m${"+".repeat((i % 5) + 1)}${E}[31m${"-".repeat(i % 3)}${E}[0m\r\n`;
    }
    return out;
  }

  private exitClaude() {
    this.mode = "shell";
    this.working = false;
    this.emit(
      `${E}[?2004l${E}[?1006l${E}[?1000l${E}[?1049l${E}[?25h` +
        `\r\n${E}[2mResume this session with:\r\nclaude --resume 3f2a9c1e-…${E}[0m\r\n` +
        this.shellPrompt(),
    );
  }

  private shellKey(k: string) {
    if (k === "\r") {
      const cmd = this.shellLine.trim();
      this.shellLine = "";
      this.emit("\r\n");
      if (cmd === "claude" || cmd.startsWith("claude ")) {
        this.emit(this.enterClaude());
        return;
      }
      if (cmd.startsWith("git log")) this.emit(this.shellHistory().split("\r\n").slice(1).join("\r\n"));
      else if (cmd === "ls") this.emit("Cargo.toml  README.md  crates  docs  mobile  scripts\r\n");
      else if (cmd) this.emit(`zsh: command not found: ${cmd}\r\n`);
      this.emit(this.shellPrompt());
    } else if (k === "\x7f") {
      if (this.shellLine) {
        const ch = [...this.shellLine].pop()!;
        this.shellLine = [...this.shellLine].slice(0, -1).join("");
        this.emit(cw(ch) === 2 ? "\b\b  \b\b" : "\b \b");
      }
    } else if (k === "\x03") {
      this.shellLine = "";
      this.emit("^C\r\n" + this.shellPrompt());
    }
  }

  // ───────── 剧本 ─────────

  private buildTranscript(a: Agent) {
    const t = this.transcript;
    const box = (s: string): Line => [[DIM, s]];
    t.push(
      box("╭───────────────────────────────────────────╮"),
      [[DIM, "│ "], [ORANGE, "✻ "], ["1", "Welcome to Claude Code!"]],
      [[DIM, "│   "], [DIM, `cwd: ~/${a.project}/.worktrees/${a.worktree}`]],
      box("╰───────────────────────────────────────────╯"),
      [],
      [["48;5;236;38;5;252", `> ${a.doing.split(" · ")[0]}`]],
      [],
    );
    for (const f of a.changes) {
      t.push(
        [["1", "⏺ Read"], ["", "("], ["", f.path], ["", ")"]],
        [[DIM, "  ⎿  Read "], [`${DIM};1`, String(f.added * 3 + 40)], [DIM, " lines (ctrl+r to expand)"]],
        [],
        [["1", "⏺ Update"], ["", "("], ["", f.path], ["", ")"]],
        [[DIM, "  ⎿  Updated "], ["", f.path], [DIM, " with "], ["32", String(f.added)], [DIM, " additions and "], ["31", String(f.removed)], [DIM, " removals"]],
      );
      const hunk = f.diff.find((d) => d.startsWith("@"));
      const start = hunk ? Number(/\+(\d+)/.exec(hunk)?.[1] ?? 1) : 1;
      let ln = start;
      for (const d of f.diff.filter((x) => !x.startsWith("@")).slice(0, 7)) {
        const sign = d[0];
        const body = d.slice(1);
        const num = String(ln).padStart(4);
        if (sign === "+") t.push([["38;2;220;220;220;48;2;30;80;40", `    ${num} +${body}`]]);
        else if (sign === "-") t.push([["38;2;220;220;220;48;2;90;30;30", `    ${num} -${body}`]]);
        else t.push([[DIM, `    ${num}  ${body}`]]);
        if (sign !== "-") ln++;
      }
      t.push([]);
    }
    const first = a.changes[0]?.path ?? "src/main.rs";
    t.push(
      [["1", "⏺"], ["", tx().term.demo.focus], ["", `${first}:${84}`], ["", tx().term.demo.focusTail]],
      [],
    );
    if (a.ask) {
      const said = a.ask.said ?? [a.ask.reason ?? tx().term.demo.confirm];
      said.forEach((l, i) => t.push([["1", i === 0 ? "⏺" : " "], ["", ` ${l}`]]));
      t.push([]);
    }
    // 在干活的 agent 一直往下放的剧本
    this.script = [
      [[["1", "⏺ Bash"], ["", "(cargo build -p gtree-net)"]]],
      [[[DIM, "  ⎿  "], ["1", "Compiling"], [DIM, " gtree-net v0.3.14 (crates/gtree-net) [{n}/412]"]]],
      [[["3;38;5;110", tx().term.demo.thinking]]],
      [[["1;33", "⚠"], ["", " warning: unused variable `cols` → "], ["9", "remove it"], ["", tx().term.demo.handled]]],
      [[["1", "⏺ Update"], ["", `(${first})`]], [[DIM, "  ⎿  "], ["", `${first}:{n}`], [DIM, tx().term.demo.added]]],
      [[["38;2;220;220;220;48;2;30;80;40", "     {n} +        .max_delay(Duration::from_secs(30))"]]],
      [[["1", "⏺ Bash"], ["", "(cargo test -p gtree-net relay)"]], [[DIM, "  ⎿  "], ["38;5;250", "✓ 128 passed"], [DIM, ", 0 failed, {n} ms"]]],
      [[["48;5;236;38;5;81", " ▌ TODO "], ["", tx().term.demo.todo], ["1", "\\e[<64;x;yM"], ["", tx().term.demo.todoTail]], []],
    ];
  }
}
