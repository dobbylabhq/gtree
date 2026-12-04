# 终端用的等宽中文字体

`sarasa-mono-sc-subset.woff2`:更纱黑体 Mono SC(Sarasa Mono SC)v1.0.43 Regular 的子集,SIL Open Font License 1.1(见 `Sarasa-OFL.txt`)。
拉丁字母半宽、汉字正好两倍宽,和终端的格子对得上(中文不再显得字距松),也带 ⏺ ✻ ⎿ 等 Claude Code 用的符号(不会落到彩色 emoji)。

子集:ASCII、Latin-1、标点、箭头、制表符、几何符号、杂项符号、CJK 标点、全角,以及 GB2312 一级字和符号区(约 4400 字),woff2 约 590 KB。
没收进来的字回退到系统字体(page.css 里的 gtree-cjk,PingFang 放大 12%)。

重新生成(scratchpad 里做过一次):
```
pyftsubset SarasaMonoSC-Regular.ttf --text-file=chars.txt \
  --unicodes="U+0020-007E,U+00A0-00FF,U+2010-2027,U+2030-205E,U+2190-21FF,U+2200-22FF,U+2300-23FF,U+2500-259F,U+25A0-25FF,U+2600-26FF,U+2700-27BF,U+3000-303F,U+FF00-FFEF" \
  --flavor=woff2 --layout-features='' --no-hinting --desubroutinize --output-file=sarasa-mono-sc-subset.woff2
```
`chars.txt` = GB2312 的 0xB0A1–0xD7FE(一级字)和 0xA1A1–0xA9FE(符号)。
