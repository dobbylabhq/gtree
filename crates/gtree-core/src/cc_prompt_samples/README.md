# Real screen samples of Claude Code permission prompts

> 中文版: [README.zh-CN.md](README.zh-CN.md)

Test fixtures for `cc_prompt.rs`. Each file is one full screen (text as rendered by a terminal emulator, trailing
whitespace stripped); the file name carries the Claude Code version.

| File | Contents |
|---|---|
| `bash_2_1_319.txt` | Bash permission, 100×40, command between dashed lines, 4 options |
| `long_heredoc_2_1_319.txt` | 60-line heredoc, 70×24: the top border has scrolled off screen (must be marked `truncated`), options wrap |
| `write_2_1_319.txt` | Write creating a new file, 80×30, options wrap |

## Capturing (re-capture when a Claude Code upgrade changes the format)

Without tmux, use `capture.py` (Python + pyte). It starts `claude --permission-mode default` in a pseudo-terminal,
answers the "trust this folder" prompt, sends a message that triggers a permission prompt, waits for `❯ 1.`, writes the
whole screen out, then presses Esc to exit:

```sh
mkdir -p /tmp/ccsample/repo && git -C /tmp/ccsample/repo init
python3 -m venv /tmp/ccsample/venv && /tmp/ccsample/venv/bin/pip install pyte
/tmp/ccsample/venv/bin/python -I capture.py "<a message that makes it run a command>" <cols> <rows> <output file>
```

The script clears `CLAUDE*` / `GTREE*` environment variables and sets `GTREE_FORK=1` (so gtree's global hooks ignore the
session). It makes a real model call — don't run it inside a real project repository.
