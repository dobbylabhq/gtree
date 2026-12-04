# Monospace CJK font for the terminal

> 中文版: [README.zh-CN.md](README.zh-CN.md)

`sarasa-mono-sc-subset.woff2`: a subset of Sarasa Mono SC v1.0.43 Regular, SIL Open Font License 1.1 (see
`Sarasa-OFL.txt`). Latin is half-width and CJK exactly double-width, so it lines up with the terminal grid (Chinese no
longer looks loosely spaced). It also includes symbols Claude Code uses, such as ⏺ ✻ ⎿ (so they don't fall back to color
emoji).

Subset: ASCII, Latin-1, punctuation, arrows, box drawing, geometric shapes, miscellaneous symbols, CJK punctuation,
fullwidth forms, plus GB2312 level-1 characters and symbols (about 4,400 glyphs); about 590 KB as woff2. Characters not
included fall back to the system font (`gtree-cjk` in page.css, PingFang scaled up 12%).

To regenerate:
```
pyftsubset SarasaMonoSC-Regular.ttf --text-file=chars.txt \
  --unicodes="U+0020-007E,U+00A0-00FF,U+2010-2027,U+2030-205E,U+2190-21FF,U+2200-22FF,U+2300-23FF,U+2500-259F,U+25A0-25FF,U+2600-26FF,U+2700-27BF,U+3000-303F,U+FF00-FFEF" \
  --flavor=woff2 --layout-features='' --no-hinting --desubroutinize --output-file=sarasa-mono-sc-subset.woff2
```
`chars.txt` = GB2312 0xB0A1–0xD7FE (level-1 characters) and 0xA1A1–0xA9FE (symbols).
