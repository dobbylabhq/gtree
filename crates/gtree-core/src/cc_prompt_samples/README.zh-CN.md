# Claude Code 授权提示的真实屏幕样本

`cc_prompt.rs` 的测试用。每个文件是一整屏(终端模拟器渲染后的文字,行尾空白已去掉),文件名带 Claude Code 版本。

| 文件 | 内容 |
|---|---|
| `bash_2_1_319.txt` | Bash 授权,100×40,命令夹在虚线之间、选项 4 项 |
| `long_heredoc_2_1_319.txt` | 60 行 heredoc,70×24:顶框线滚出屏幕(要标 `truncated`),选项折行 |
| `write_2_1_319.txt` | Write 新建文件,80×30,选项折行 |

## 怎么抓(Claude Code 升级后格式变了就重抓一份)

没有 tmux 时用 `capture.py`(Python + pyte,在伪终端里起 `claude --permission-mode default`,自动答「信任这个目录」,
发一句会触发授权的话,等出现 `❯ 1.` 后把整屏写出来,再按 Esc 退出):

```sh
mkdir -p /tmp/ccsample/repo && git -C /tmp/ccsample/repo init
python3 -m venv /tmp/ccsample/venv && /tmp/ccsample/venv/bin/pip install pyte
/tmp/ccsample/venv/bin/python -I capture.py "<让它跑一条命令的话>" <列> <行> <输出文件>
```

脚本会清掉 `CLAUDE*` / `GTREE*` 环境变量并设 `GTREE_FORK=1`(gtree 的全局 hook 不记这个会话)。会真的调一次模型,
别在用户的仓库里跑。
