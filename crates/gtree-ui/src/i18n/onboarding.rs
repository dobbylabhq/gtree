//! 首次启动引导(6 页)。动图里没有自然语言,说明文字全在这里 —— 一套动图三语通用。
//! 文案定稿见 marketing/onboarding/design.md §2。日文最长,按日文验收三行内不截断。

pub struct Page {
    pub title: &'static str,
    pub body: &'static str,
}

pub struct Onboarding {
    pub pages: [Page; 6],
    pub skip: &'static str,
    pub back: &'static str,
    pub next: &'static str,
    /// 最后一页的主按钮(已连上 Claude Code 时)
    pub done: &'static str,
    /// 最后一页、还没连上时:主按钮连上并关掉引导,次按钮先不连
    pub connect_done: &'static str,
    pub later: &'static str,
}

pub const EN: Onboarding = Onboarding {
    pages: [
        Page {
            title: "Welcome to gtree",
            body: "Open several worktrees of one repo and run a Claude Code in each — gtree keeps them working \
                   side by side without stepping on each other.",
        },
        Page {
            title: "See who needs you, at a glance",
            body: "Every worktree in the sidebar shows a live status: a spinner means working, a bell means \
                   it's waiting for your approval.",
        },
        Page {
            title: "No more collisions",
            body: "When two agents in the same worktree are about to edit the same file, they check in and \
                   agree who goes first. If different worktrees touch the same file, the sidebar flags it.",
        },
        Page {
            title: "Undo any turn",
            body: "\u{201c}AI turns\u{201d} in the Changes panel records every turn — what was asked, which files changed. \
                   Put files back to how any earlier turn left them, and find past conversations with ⌘Y.",
        },
        Page {
            title: "Every project on one map",
            body: "The Inbox shows who needs you across all your projects, with a map of how they connect. \
                   One AI can ask another for help — it answers in the background, so its own work keeps going.",
        },
        Page {
            title: "Last step: connect Claude Code",
            body: "Connecting lets gtree see what each session is doing and when it's waiting for you — that's what \
                   fills everything above — and notify you when an AI stops for you (you'll be asked once). It only adds \
                   a few entries of its own to Claude Code's settings; disconnect any time.",
        },
    ],
    skip: "Skip",
    back: "Back",
    next: "Next",
    done: "Get started",
    connect_done: "Connect and start",
    later: "Later",
};

pub const JA: Onboarding = Onboarding {
    pages: [
        Page {
            title: "gtree へようこそ",
            body: "ひとつのリポジトリに複数の worktree を作り、それぞれで Claude Code を動かす —— \
                   gtree なら互いに邪魔せず並行して進められます。",
        },
        Page {
            title: "誰が待っているか、ひと目で",
            body: "サイドバーの各 worktree に動くステータスが出ます。回転は作業中、ベルはあなたの許可待ち。",
        },
        Page {
            title: "ぶつからない",
            body: "同じ worktree の 2 つの agent が同じファイルを触ろうとすると、声をかけ合って\
                   順番を決めます。別の worktree 同士なら、サイドバーに印が付きます。",
        },
        Page {
            title: "どのターンも取り消せる",
            // 一行约 46 个全角字。GPUI 换行不懂日文禁则,换行位置(第 46 字附近)别放「、」「。」,否则标点落到行首
            body: "右の「変更」の「AI の各ターン」に、毎ターンの質問と変更が残ります。前のどのターンの\
                   状態にも戻せて、過去の会話は ⌘Y で探せます。",
        },
        Page {
            title: "全プロジェクトを一枚の図に",
            body: "「対応待ち」で、全プロジェクトのうち誰があなたを待っているかと、プロジェクト同士の\
                   つながりが分かります。AI 同士で相談でき、回答は裏で行うので作業は止まりません。",
        },
        Page {
            title: "最後に:Claude Code に接続",
            body: "接続すると、各セッションの様子とあなたを待っているときが gtree に届き、通知も送れます(許可を一度だけ確認します)。\
                   Claude Code の設定に gtree 用の項目を少し足すだけで、いつでも解除できます。",
        },
    ],
    skip: "スキップ",
    back: "戻る",
    next: "次へ",
    done: "はじめる",
    connect_done: "接続してはじめる",
    later: "あとで",
};

pub const ZH: Onboarding = Onboarding {
    pages: [
        Page {
            title: "欢迎使用 gtree",
            body: "一个仓库开几个 worktree,每个里面跑一个 Claude Code —— gtree 让它们并排干活、互不打扰。",
        },
        Page {
            title: "一眼看清谁在等你",
            body: "侧栏每个 worktree 都有会动的状态:转圈是在干活,铃铛是在等你授权。哪个需要你,一眼就知道。",
        },
        Page {
            title: "两个 AI 不撞车",
            body: "同一个 worktree 里的两个 agent 要改同一个文件时,会先互相打招呼、商量好谁先改;\
                   不同 worktree 改到同一个文件,侧栏会标出来。",
        },
        Page {
            title: "每一轮都能反悔",
            body: "右边「改动」里的「AI 每一轮」记下每一轮:问了什么、改了哪些文件。改坏了,\
                   把文件恢复到之前任意一轮结束时的样子;以前聊过的,⌘Y 随时搜得到。",
        },
        Page {
            title: "所有项目一张图",
            body: "「待处理」里能看到所有项目里谁在等你,还有项目之间的关系图。一个 AI 可以请教另一个,\
                   它在后台回答,不打断手上的活。",
        },
        Page {
            title: "最后一步:连上 Claude Code",
            body: "连上后,gtree 才看得到每个会话在干什么、什么时候在等你,前面说的这些才会有内容;\
                   AI 停下来等你时也会发通知(会问一次是否允许)。只在 Claude Code 的设置里加几条 gtree 自己的记录,随时能断开。",
        },
    ],
    skip: "跳过",
    back: "上一步",
    next: "下一步",
    done: "开始使用",
    connect_done: "连上并开始",
    later: "以后再说",
};
