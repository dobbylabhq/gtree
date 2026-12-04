// 演示模式的对话(`?demo=1`):编的一段对话,接口和 RemoteConvo 一样,发话后假装它回一句。
import { signal } from "nsh";
import type { ConvoState, Ev, Pending, Status } from "../remote/convo";
import { tr } from "../i18n";

/** 对话页要的数据源(真连是 RemoteConvo,演示是 DemoConvo)。 */
export interface ConvoSource {
  readonly state: () => ConvoState;
  readonly events: () => Ev[];
  readonly status: () => Status | null;
  readonly pending: () => Pending[];
  readonly moreBefore: () => boolean;
  readonly loadingBefore: () => boolean;
  readonly skills: () => [string, string][];
  say(text: string, files?: File[]): void | Promise<void>;
  key(k: "esc" | "shift-tab"): void;
  loadBefore(): void;
  retryPending(cid: string): void;
  dismissPending(cid: string): void;
  dispose(): void;
}

const T0 = Date.UTC(2026, 10, 10, 2, 0, 0);
const ts = (s: number) => new Date(T0 + s * 1000).toISOString();
let n = 0;
const id = () => `d${n++}`;

function sample(): Ev[] {
  const q = tr({
    en: "How should the input avoid the keyboard?",
    ja: "入力欄をキーボードからどう避けますか?",
    zh: "用哪种方式让输入框避开键盘?",
  });
  const o1 = tr({ en: "Shrink the page with the keyboard (recommended)", ja: "キーボードに合わせてページを縮める(推奨)", zh: "跟着键盘缩页面(推荐)" });
  return [
    { k: "user", id: id(), off: 1, ts: ts(0), text: tr({ en: "On phones the keyboard covers the login page's input. Please fix it.", ja: "スマホでログイン画面の入力欄がキーボードに隠れます。直してください", zh: "登录页在手机上输入框被键盘挡住了,帮我修一下" }), images: 1, queued: false },
    { k: "think", id: id(), off: 2, ts: ts(3), ms: 4200 },
    { k: "tool", id: id(), off: 3, ts: ts(4), call: "c1", tool: "Grep", title: "keyboard", detail: "src/pages" },
    { k: "end", id: id(), off: 4, ts: ts(5), call: "c1", ok: true, preview: "src/pages/Login.tsx:42\nsrc/pages/Signup.tsx:37", lines: 2 },
    { k: "tool", id: id(), off: 5, ts: ts(6), call: "c2", tool: "Read", title: "src/pages/Login.tsx", detail: "" },
    { k: "end", id: id(), off: 6, ts: ts(6), call: "c2", ok: true, preview: "", lines: 120 },
    {
      k: "text",
      id: id(),
      off: 7,
      ts: ts(12),
      md: tr({
        en: "Found it: the login form uses a fixed height of `100vh`, so the page doesn't shrink when the keyboard appears and the input ends up underneath it.\n\nThere are two ways to fix it:",
        ja: "原因がわかりました。ログインフォームが固定の高さ `100vh` を使っているため、キーボードが出てもページが縮まず、入力欄がキーボードの下に隠れます。\n\n直し方は 2 つあります:",
        zh: "找到原因了:登录页的表单用了固定高度 `100vh`,键盘弹出时页面不会缩,输入框被推到键盘下面。\n\n有两种改法:",
      }),
    },
    {
      k: "tool",
      id: id(),
      off: 8,
      ts: ts(13),
      call: "c3",
      tool: "AskUserQuestion",
      title: "",
      detail: "",
      q: [
        {
          q,
          h: tr({ en: "Fix", ja: "直し方", zh: "改法" }),
          o: [
            [
              o1,
              tr({
                en: "Reserve the keyboard's height at the bottom with env(keyboard-inset-height); fix the sign-up page too",
                ja: "env(keyboard-inset-height) で下にキーボード分の余白を取る。登録画面も一緒に直す",
                zh: "用 env(keyboard-inset-height) 给底部留出键盘的高度,注册页一起改",
              }),
            ],
            [
              tr({ en: "Scroll to the input when it opens", ja: "表示時に入力欄までスクロール", zh: "弹出时滚到输入框" }),
              tr({
                en: "Only scroll the input into view on focus. Smaller change, but it jumps when switching inputs",
                ja: "フォーカス時だけ入力欄を表示範囲にスクロール。変更は小さいが、入力欄を切り替えると画面が跳ねる",
                zh: "只在获得焦点时把输入框滚进可见区,改动小,但切换输入框时会跳",
              }),
            ],
          ],
        },
      ],
    },
    { k: "end", id: id(), off: 9, ts: ts(40), call: "c3", ok: true, preview: "", lines: 0, ans: [[q, o1]] },
    { k: "tool", id: id(), off: 10, ts: ts(42), call: "c4", tool: "Edit", title: "src/pages/Login.tsx", detail: "" },
    { k: "end", id: id(), off: 11, ts: ts(43), call: "c4", ok: true, preview: "", lines: 0 },
    { k: "tool", id: id(), off: 12, ts: ts(43), call: "c5", tool: "Edit", title: "src/pages/Signup.tsx", detail: "" },
    { k: "end", id: id(), off: 13, ts: ts(44), call: "c5", ok: true, preview: "", lines: 0 },
    { k: "tool", id: id(), off: 14, ts: ts(45), call: "c6", tool: "Bash", title: tr({ en: "Run the login tests", ja: "ログイン関連のテストを実行", zh: "跑登录相关的测试" }), detail: "npm test -- login" },
    { k: "end", id: id(), off: 15, ts: ts(71), call: "c6", ok: true, preview: "PASS src/pages/Login.test.tsx\nPASS src/pages/Signup.test.tsx\n\nTests: 14 passed, 14 total", lines: 9 },
    {
      k: "text",
      id: id(),
      off: 16,
      ts: ts(75),
      md: tr({
        en: "Done:\n\n- **Login and sign-up pages**: removed the fixed `100vh` and reserved `env(keyboard-inset-height)` at the bottom\n- All 14 tests pass\n\n| Page | Change |\n|---|---|\n| Login.tsx | Form height follows the visible area |\n| Signup.tsx | Same |\n\nShould I check the password reset page too?",
        ja: "直しました:\n\n- **ログイン画面・登録画面**:固定の `100vh` をやめ、下に `env(keyboard-inset-height)` の余白を確保\n- テスト 14 件すべて成功\n\n| 画面 | 変更 |\n|---|---|\n| Login.tsx | フォームの高さを表示範囲に合わせる |\n| Signup.tsx | 同上 |\n\nついでにパスワード再設定画面も見ましょうか?",
        zh: "改好了:\n\n- **登录页、注册页**:去掉固定的 `100vh`,底部留出 `env(keyboard-inset-height)`\n- 测试 14 个全部通过\n\n| 页面 | 改动 |\n|---|---|\n| Login.tsx | 表单高度跟着可见区 |\n| Signup.tsx | 同上 |\n\n要不要我顺便看一下找回密码页?",
      }),
    },
    { k: "turn", id: id(), off: 17, ts: ts(76), ms: 76000 },
  ];
}

export class DemoConvo implements ConvoSource {
  readonly state = signal<ConvoState>("online");
  readonly events = signal<Ev[]>(sample());
  readonly status = signal<Status | null>({ phase: "idle", mode: "auto", since: Math.floor(Date.now() / 1000), detail: "" });
  readonly pending = signal<Pending[]>([]);
  readonly moreBefore = signal(false);
  readonly loadingBefore = signal(false);
  readonly skills = signal<[string, string][]>([
    ["review", tr({ en: "Review the current changes", ja: "現在の変更をレビュー", zh: "审查当前改动" })],
    ["security-review", tr({ en: "Security review", ja: "セキュリティレビュー", zh: "安全审查" })],
    ["simplify", tr({ en: "Simplify the changed code", ja: "変更したコードを簡潔に", zh: "精简改过的代码" })],
  ]);
  private timers: ReturnType<typeof setTimeout>[] = [];

  say(text: string, files: File[] = []) {
    const now = Date.now();
    const push = (e: Ev) => this.events.set([...this.events(), e]);
    push({ k: "user", id: id(), off: 0, ts: new Date(now).toISOString(), text, images: files.length, queued: this.status()?.phase !== "idle" });
    this.status.set({ phase: "working", mode: this.status()?.mode ?? null, since: Math.floor(now / 1000), detail: "" });
    this.timers.push(
      setTimeout(() => push({ k: "think", id: id(), off: 0, ts: new Date().toISOString(), ms: 2600 }), 1200),
      setTimeout(() => {
        push({ k: "text", id: id(), off: 0, ts: new Date().toISOString(), md: tr({ en: "OK, let me take a look. (This is a demo; no real agent is answering.)", ja: "了解です、見てみます。(デモなので、実際のエージェントは応答していません)", zh: "好的,我来看一下。(这是演示,没有真的 agent 在回答)" }) });
        push({ k: "turn", id: id(), off: 0, ts: new Date().toISOString(), ms: 4000 });
        this.status.set({ phase: "idle", mode: this.status()?.mode ?? null, since: Math.floor(Date.now() / 1000), detail: "" });
      }, 4000),
    );
  }

  key(k: "esc" | "shift-tab") {
    const s = this.status();
    if (!s) return;
    if (k === "shift-tab") {
      const order = ["auto", "manual", "accept_edits", "plan"];
      this.status.set({ ...s, mode: order[(order.indexOf(s.mode ?? "auto") + 1) % order.length] });
    } else if (s.phase !== "idle") {
      for (const t of this.timers) clearTimeout(t);
      this.events.set([...this.events(), { k: "notice", id: id(), off: 0, ts: new Date().toISOString(), what: "interrupted" }]);
      this.status.set({ ...s, phase: "idle", since: Math.floor(Date.now() / 1000) });
    }
  }

  loadBefore() {}
  retryPending() {}
  dismissPending() {}
  dispose() {
    for (const t of this.timers) clearTimeout(t);
  }
}
