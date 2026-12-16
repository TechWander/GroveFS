#!/usr/bin/env python3
"""GroveFS 文档 Markdown 结构检查 —— 围栏闭合 + 页内锚点 + 跨文件引用。

用法:
  python3 skills/grovefs-docs/scripts/mdcheck.py            # 查 docs/ 下四份 MD
  python3 skills/grovefs-docs/scripts/mdcheck.py a.md …      # 查指定文件
退出码: 0=干净; 1=有结构问题(围栏不闭合 / 悬空 #锚点 / 断链的兄弟页 / 残留 .html 引用)。

为什么锚点也要查:手册的目录、章间导航、速查表跳转全是 `[文字](#slug)` 手工配对,
改标题时最容易改出「点下去没反应」——围栏配平衡量不出这种错。slug 规则与 GitHub
一致:小写、空格转 `-`、只留字母数字下划线与非 ASCII 字符,重名按出现顺序加 `-1`/`-2`。
"""
import os
import re
import sys

LINK = re.compile(r"\]\(([^)\s]+)\)")
FENCE = re.compile(r"^\s*```")
HEAD = re.compile(r"^(#{1,6}) (.+)$")
# 已改成 Markdown 的那几页的名字。链到的 `.html` 上面那条规则会抓,但**散文里**光写
# 「见 docs.html §x」不留括号也算残留引用(文件已删),所以按名字而非按 `.html` 结尾扫
# 整行——网页管理台的 `index.html` 是二进制内嵌产物,不在退役名单里,不能误判。
STALE = re.compile(r"\b(?:docs|deploy|usage|manual)\.html\b")


def gh_slug(text):
    s = text.lower()
    out = []
    for ch in s:
        if ch in " \t\n":
            out.append("-")
        elif ch in "-_":
            out.append(ch)
        elif ch.isalnum() or ord(ch) > 127:
            out.append(ch)
    return "".join(out)


def parse(path):
    """返回 (slug 有序列表, 链接列表[(行号, href)], 围栏数)。"""
    slugs, links, fences, raw = [], [], 0, []
    owner, incode = {}, False
    for ln, line in enumerate(open(path, encoding="utf-8").read().split("\n"), 1):
        if FENCE.match(line):
            incode = not incode
            fences += 1
            continue
        if incode:
            continue
        m = HEAD.match(line)
        if m:
            s = gh_slug(m.group(2))
            raw.append(s)
            n = owner.get(s, 0)
            owner[s] = n + 1
            slugs.append(s if n == 0 else f"{s}-{n}")
        for href in LINK.findall(line):
            links.append((ln, href))
    return slugs, links, fences, raw


def check(path, cache):
    slugs, links, fences, raw = parse(path)
    here = os.path.dirname(path)
    own = set(slugs)
    dangling, broken, stale, malformed = [], [], [], []
    for ln, href in links:
        if href.startswith(("http://", "https://", "mailto:", "#")):
            if "#(" in href:
                malformed.append((ln, href))
            if href.startswith("#") and "(" not in href and href[1:] not in own:
                dangling.append((ln, href))
            continue
        f, _, frag = href.partition("#")
        if f.endswith(".html"):
            stale.append((ln, href))
        target = f if os.path.isabs(f) else os.path.normpath(os.path.join(here, f))
        if not os.path.exists(target):
            broken.append((ln, href))
            continue
        if frag and target.endswith(".md"):
            if target not in cache:
                cache[target] = set(parse(target)[0])
            if frag not in cache[target]:
                dangling.append((ln, href))
        if "(" in href:
            malformed.append((ln, href))
    for ln, line in enumerate(open(path, encoding="utf-8").read().split("\n"), 1):
        for m in STALE.finditer(line):
            stale.append((ln, m.group(0)))
    dupes = sorted({s for s in raw if raw.count(s) > 1})
    print(f"{path}: lines={len(open(path, encoding='utf-8').read().splitlines())} "
          f"headings={len(slugs)} fences={fences} dangling_anchors={len(dangling)} "
          f"broken_links={len(broken)} html_refs={len(stale)} malformed={len(malformed)} "
          f"repeated_heading_slugs={len(dupes)}")
    if fences % 2:
        print("  FENCE not balanced")
    for ln, h in dangling[:20]:
        print(f"  DANGLING line {ln}: {h}")
    for ln, h in broken[:20]:
        print(f"  BROKEN LINK line {ln}: {h}")
    for ln, h in stale[:20]:
        print(f"  STALE HTML REF line {ln}: {h}")
    for ln, h in malformed[:20]:
        print(f"  MALFORMED line {ln}: {h}")
    for d in dupes[:10]:
        print(f"  INFO repeated heading slug #{d} (links must use the -1/-2 suffixed form)")
    return len(dangling) + len(broken) + len(stale) + len(malformed) + (fences % 2)


def main(argv):
    if len(argv) > 1:
        targets = argv[1:]
    else:
        # realpath: .qoder/skills/ 下是符号链,不解会算错仓库根(同 doccheck.sh)
        here = os.path.dirname(os.path.realpath(__file__))
        root = os.path.dirname(os.path.dirname(os.path.dirname(here)))
        targets = [os.path.join(root, "docs", f)
                   for f in ("docs.md", "docs.en.md", "deploy.md", "deploy.en.md")]
    cache = {}
    bad = 0
    for t in targets:
        if not os.path.exists(t):
            print(f"  MISSING {t}")
            bad += 1
            continue
        bad += check(t, cache)
    print("OK" if bad == 0 else f"需处理: {bad} 处结构问题")
    return 0 if bad == 0 else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
