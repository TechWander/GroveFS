#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Suite-count drift scanner (part of `doccheck.sh`, section 6).

Any number written into prose is a fragile assertion: adding an `ok` line to a
suite silently invalidates every document that restates its total (this has
misfired repeatedly in this repo - see the note at the bottom). So the truth is
never typed by hand: it is parsed from the per-stage logs of the last real board
run (`run_all.sh` writes `.build-bin/logs/<timestamp>/<stage>.log`).

A `SUMMARY: pass=N` line from a run that then went red is NOT a suite total - it
is the number of assertions reached before the run stopped - so the truth for
each suite is its `pass` in the NEWEST board run where that suite came out
`fail=0`. Suites that are red on the newest board are listed as unverified
rather than compared, so a half-finished run can never silently redefine a
documented count (nor let one pass by being compared against its own abort).

usage: suitenumbers.py [REPO_ROOT] [--selftest] [--renail] [--renail-selftest]
  BOARD_LOG_DIR=<dir>   compare against one specific run instead of scanning
                        `.build-bin/logs/*` for the newest GREEN run per suite
  --selftest            bump every restated number in a throwaway copy of the
                        docs and prove each of the three rules turns red
  --renail              WRITE the board truth back into the restated numbers.
                        Digits only: a run that would have to touch a single
                        non-digit character aborts, because the docs also carry
                        a rule forbidding change narration. Refuses to touch the
                        tree when there is no board log, when two rules claim
                        overlapping spans of one number, or when the rewrite
                        does not by itself reach drift 0.
  --renail-selftest     inject +1 into a throwaway copy, renail it, require the
                        numbers to come back to truth, drift to reach 0 and the
                        per-line diff to be digits-only; also require a missing
                        board log to make renail refuse to write anything.
Exit code: 0 = every restated number matches; 1 = at least one drift.
"""
import io
import os
import re
import sys

SELFTEST = "--selftest" in sys.argv
RENAIL = "--renail" in sys.argv
RENAIL_SELFTEST = "--renail-selftest" in sys.argv
argv = [a for a in sys.argv[1:] if not a.startswith("--")]
ROOT = argv[0] if argv else "."
FILES = ["README.md", "README.zh.md", "USAGE.md", "USAGE.en.md",
         "docs/docs.md", "docs/docs.en.md", "docs/deploy.md", "docs/deploy.en.md"]

def is_run(d):
    return os.path.isdir(d) and any(f.endswith(".log") for f in os.listdir(d))


# BOARD_LOG_DIR may name ONE run directory or the logs root (the default); the
# logs root is what the `--selftest` pass below reuses, so injection is judged
# against exactly the same truth set as the real comparison.
src = os.environ.get("BOARD_LOG_DIR") or os.path.join(ROOT, ".build-bin", "logs")


def is_worktree(root):
    """`.git` 是文件而不是目录 = 这是一个 `git worktree` 检出。"""
    return os.path.isfile(os.path.join(root, ".git"))


def bail(what):
    """没有板子日志时的两种形状，退出码不一样。

    原来这里一律 `skip` + 退 0，于是在 worktree 里 §6 与它的 `--selftest` 都成了
    空转：日志永远不会有（`.build-bin/` 与 `.bneck/` 在 gitignore 的 dot 目录里，
    不随 worktree 生成），而「skip」被打成绿的一个分支 —— 报告维度 3 那条 Low
    说的就是这个「绿灯假象」。

    判红与自测之外，`--renail` 也走这条路并且**在主检出里也退 1**：读不到真值时
    回写无事可做，退出 0 就等于对着一个没改动过的树说「已钉回」。
    """
    if is_worktree(ROOT):
        print("[需处理] %s，而且这是一个 git worktree：" % what)
        print("           板子资产（.build-bin/、.bneck/）被 gitignore 的 /.*/ 排除，不随 worktree 生成，")
        print("           所以这个检出**永远**没有整板日志 —— 在它里面跑整板给出的绿灯是假的，")
        print("           它跑的套件数远少于主检出。去主检出跑这一项，")
        print("           或设 BOARD_LOG_DIR=<主检出>/.build-bin/logs 让真值可读回来。")
        sys.exit(1)
    print("skip: %s" % what)
    if SELFTEST:
        print("[需处理] --selftest 需要板子日志当注入目标；没有日志时这一项没有验证过任何东西")
        sys.exit(1)
    if RENAIL or RENAIL_SELFTEST:
        print("[需处理] %s 没有真值可回写，拒绝改动任何文档"
              % ("--renail-selftest" if RENAIL_SELFTEST else "--renail"))
        sys.exit(1)
    sys.exit(0)


if not os.path.isdir(src):
    bail("no board run found (%s 不存在；先跑 .build-bin/run_all.sh)" % src)
if is_run(src):
    runs = [src]
else:
    runs = [os.path.join(src, d) for d in sorted(os.listdir(src)) if is_run(os.path.join(src, d))]
    if not runs:
        bail("no board run found (%s 下没有整板目录)" % src)


def read_run(d):
    """-> {stage: (pass, fail)} plus the unit lib-test total."""
    got, lib = {}, None
    for name in sorted(os.listdir(d)):
        if not name.endswith(".log"):
            continue
        txt = io.open(os.path.join(d, name), encoding="utf-8",
                      errors="replace").read()
        m = re.search(r"SUMMARY: pass=(\d+) fail=(\d+)", txt)
        if not m:
            m = re.search(r"SUMMARY \w+: (\d+) passed(?:, (\d+) failed)?", txt)
        if m:
            got[name[:-4]] = (int(m.group(1)), int(m.group(2) or 0))
            continue
        m = re.search(r"test result: ok\. (\d+) passed", txt)
        if m and name[:-4] == "unit":
            lib = int(m.group(1))
    return got, lib


# Walk runs oldest -> newest: a suite's truth is its `pass` in the newest run
# where it came out `fail=0`; a later RED run never redefines the total.
truth, stages, unit, red_newest = {}, [], None, {}
newest = runs[-1]
for run in runs:
    got, lib = read_run(run)
    unit = lib if lib is not None else unit
    for stage, (p, f) in got.items():
        if stage not in stages:
            stages.append(stage)
        if f == 0:
            truth[stage] = p
        elif run == newest:
            red_newest[stage] = (p, f)

print("board runs: %d   比对基准: 每套件最近一次 fail=0 的实跑%s"
      % (len(runs), "(BOARD_LOG_DIR 指定单次)" if len(runs) == 1 else ""))
print("newest run: %s" % newest)
print("stages: %d   suites with a SUMMARY: %d   assertions: %d%s"
      % (len(stages), len(truth), sum(truth.values()),
         "   unit lib tests: %s" % unit if unit else ""))
if red_newest:
    print("最新板上未绿的套件(%d): %s"
          % (len(red_newest),
             ", ".join("%s pass=%d fail=%d" % (s, p, f)
                       for s, (p, f) in sorted(red_newest.items()))))
    print("  -> 红板的 pass 只数到中断处,不是总数: 上述套件的文档计数取自它们最"
          "后一次 GREEN 的实跑,未被最新板复验。")

EXTRA = ["forksrv", "gcremote", "pg_parallel"]
NAMES = "|".join(sorted([re.escape(s) for s in truth] + EXTRA))
# A suite that SELF-SKIPs in this build (an optional feature that is off) reports
# pass=0, which is not a truth to compare against; its documented numbers came
# from a run with the feature on. Reported separately, never as drift.
UNVERIFIABLE = set(s for s, n in truth.items() if n == 0)
TOTAL = re.compile(r"`(%s)`[^`\n]{0,20}?(?:套件|suite)?[^0-9\n]{0,24}(\d{1,4})\s*"
                   r"(?:条断言|断言|assertions?)" % NAMES)
DETAIL = re.compile(r"\b(%s) (\d{1,4})\b" % NAMES)
# `TOTAL` needs the name NEXT TO the number, which is exactly what a long
# single-line paragraph does not do: README's "full regression" bullet packs
# every suite into one line, each with its own "(…; 42 assertions)" tail. So a
# second pass attributes EVERY "N 条断言 / N assertions" to the LAST suite name
# quoted before it on that line - the reading a human would give it.
NAMEPOS = re.compile(r"`(%s)`|<code>(%s)</code>" % (NAMES, NAMES))
LOOSE = re.compile(r"(\d{1,4})\s*(?:条断言|断言|assertions?)\b")
ANYTOK = re.compile(r"`([^`\n]+)`|<code>([^<\n]+)</code>")
SUBSET = r"第\s*\d+(?:/\d+)?\s*节|sections? \d"

def in_tag(line, s):
    """Is offset `s` inside a `<...>`? The 明细 rule used to strip tags first, which
    destroys the offsets a write-back needs; scanning the original line and
    skipping tag interiors keeps one attribution for both modes. Proven
    equivalent on the six docs: 14 (name, number) pairs, identical either way."""
    return "<" in line[:s].rsplit(">", 1)[-1]


def read_docs(root):
    """{相对路径: 文本} —— 缺的文件不报错，判红与回写都只比在场的。"""
    out = {}
    for f in FILES:
        path = os.path.join(root, f)
        if os.path.exists(path):
            out[f] = io.open(path, encoding="utf-8").read()
    return out


def scan(docs):
    """-> (drift 行, 未被复验的说明, 回写点)。

    三条归属规则(挨着名字 / 行内最近套件名 / 明细行)的判定顺序与豁免一字未改；
    只是同时把每处被复述的数字连同**原行偏移**记下来。生成与判红必须共用这一份
    归属结果：拆成两份实现就是本轮 H3 刚合掉的那类债（一处改、一处不改）。
    """
    bad, unverified, reported, targets = [], set(), set(), []
    for f in FILES:
        text = docs.get(f)
        if text is None:
            continue
        for i, line in enumerate(text.split("\n"), 1):
            for m in TOTAL.finditer(line):
                name, num = m.group(1), m.group(2)
                reported.add((f, i, num))
                if name in UNVERIFIABLE:
                    unverified.add("%s:%d  %s: doc=%s (stage SELF-SKIP in this build)"
                                   % (f, i, name, num))
                    continue
                # "`layout` 套件第 10/11 节 29 条断言" is a SUBSET claim, not a restatement
                # of the suite total; comparing it would be a false red. The marker has to
                # sit between the name and the number, or a line that merely mentions
                # another section would hide real drift.
                if re.search(SUBSET, line[max(0, m.start(2) - 18):m.start(2)]):
                    continue
                if name in truth:
                    targets.append((f, i, m.span(2), name, num))
                    if int(num) != truth[name]:
                        bad.append("%s:%d  %s: doc=%s truth=%s" % (f, i, name, num, truth[name]))
            for m in LOOSE.finditer(line):
                num = m.group(1)
                if (f, i, num) in reported:
                    continue          # the adjacent rule already judged this one
                # "49 assertions = 39 OK + 10 SKIP + 0 FAIL" is a breakdown of one
                # claim into three answers, not a restatement of a stage total.
                if re.match(r"\s*=", line[m.end():]):
                    continue
                # Nearest quoted thing wins: `.bneck/pg_view_teardown.sh` (44
                # assertions) is a standalone script's own count, so the suite name
                # two clauses back is not its owner.
                quoted_any = [x for x in ANYTOK.finditer(line) if x.start() < m.start()]
                if quoted_any:
                    last = quoted_any[-1].group(1) or quoted_any[-1].group(2)
                    if last.endswith(".sh"):
                        continue
                quoted = [x for x in NAMEPOS.finditer(line) if x.start() < m.start()]
                if not quoted:
                    continue
                name = quoted[-1].group(1) or quoted[-1].group(2)
                if name in UNVERIFIABLE or re.search(SUBSET, line[max(0, m.start() - 18):m.start()]):
                    continue
                if name in truth:
                    targets.append((f, i, m.span(1), name, num))
                    if int(num) != truth[name]:
                        bad.append("%s:%d  %s (行内最近套件名): doc=%s truth=%s"
                                   % (f, i, name, num, truth[name]))
            # the compact "name NN / name NN" form only where the line says what it is
            if "断言明细" in line or re.search(r"assertion (breakdown|details)", line):
                for m in DETAIL.finditer(line):
                    if in_tag(line, m.start()):
                        continue
                    name, num = m.group(1), m.group(2)
                    if name in truth:
                        targets.append((f, i, m.span(2), name, num))
                        if int(num) != truth[name]:
                            bad.append("%s:%d  %s (明细): doc=%s truth=%s"
                                       % (f, i, name, num, truth[name]))
    return bad, unverified, targets

def _copy_injected(tag):
    """六份文档的副本，每个被复述的数字 +1 -> (临时目录, {文件: 注入后的文本})。

    两套自测共用这一份注入：`--selftest` 要的是「闸门必须红」，`--renail-selftest`
    要的是「回写必须把它改回真值」。两边注入同一个形状，就不会出现「某种形状被
    一个自测抓到、另一个自测看不见」。调用方负责 rmtree。
    """
    import tempfile
    tmp = tempfile.mkdtemp(prefix="suitenumbers-%s-" % tag)
    injected = {}
    for f in FILES:
        p = os.path.join(ROOT, f)
        if not os.path.exists(p):
            continue
        txt = io.open(p, encoding="utf-8").read()
        txt = re.sub(r"(\d{1,4})(\s*(?:条断言|断言|assertions))",
                     lambda m: "%d%s" % (int(m.group(1)) + 1, m.group(2)), txt)
        out = []
        for line in txt.split("\n"):
            if "断言明细" in line or re.search(r"assertion (breakdown|details)", line):
                line = re.sub(r"\b(%s) (\d{1,4})\b" % NAMES,
                              lambda m: "%s %d" % (m.group(1), int(m.group(2)) + 1), line)
            out.append(line)
        inj = "\n".join(out)
        injected[f] = inj
        dst = os.path.join(tmp, f)
        if os.path.dirname(dst):
            os.makedirs(os.path.dirname(dst), exist_ok=True)
        io.open(dst, "w", encoding="utf-8").write(inj)
    return tmp, injected


def _selftest(base):
    """Prove the gate can fire: copy the six docs, bump EVERY restated number by
    one, and require all three rules (adjacent / in-line attribution / 明细) to
    report drift. Without this the scanner's exemptions (subset markers, `.sh`
    owners, `= 39 OK + 10 SKIP` breakdowns) are one over-broad regex away from a
    permanently green check that checks nothing."""
    import shutil
    import subprocess
    tmp, _ = _copy_injected("selftest")
    proc = subprocess.run([sys.executable, os.path.abspath(__file__), tmp],
                          env=dict(os.environ, BOARD_LOG_DIR=base),
                          stdout=subprocess.PIPE)
    got = proc.stdout.decode("utf-8", "replace")
    shutil.rmtree(tmp, ignore_errors=True)
    missing = []
    if proc.returncode == 0:
        missing.append("注入后仍退出 0")
    for label, probe in (("挨着名字", re.compile(
            r"\n  \S+:\d+  [a-z_]+: doc=\d+ truth=\d+", re.M)),
                         ("行内最近名", "行内最近套件名"),
                         ("明细行", "(明细)")):
        hit = probe.search(got) if hasattr(probe, "search") else probe in got
        if not hit:
            missing.append(label)
    print("selftest: %s" % ("OK — 三条归属规则都对注入红了" if not missing
                            else "失败 — 没触发: %s" % ", ".join(missing)))
    if missing:
        for l in got.split("\n"):
            if l.strip().startswith(("drift", "board")):
                print("  " + l.strip())
    return 1 if missing else 0


def _renail_selftest(base):
    """证明生成这一半真的是闸门，而不是一台会改文档的机器：

    ① 注入 +1 → `--renail` 必须至少改一处（改 0 处 = 锚点没命中，自测空转）；
    ② 改完的副本再过一遍判红必须是 0 drift；
    ③ 逐行对比注入前后，**抹掉数字后必须一字不差**、行数不得变；
    ④ 板子日志不可读时 `--renail` 必须退 1，且一个字节都不写。
    """
    import shutil
    import subprocess
    missing = []
    tmp, injected = _copy_injected("renail")
    me = os.path.abspath(__file__)

    def run(mode, logs):
        cmd = [sys.executable, me, tmp] + ([mode] if mode else [])
        return subprocess.run(cmd, env=dict(os.environ, BOARD_LOG_DIR=logs),
                              stdout=subprocess.PIPE)

    p = run("--renail", base)
    out = p.stdout.decode("utf-8", "replace")
    m = re.search(r"renail: 回写 (\d+) 处", out)
    fixed = int(m.group(1)) if m else 0
    if p.returncode != 0:
        missing.append("renail 自己退出了 %d" % p.returncode)
    if fixed == 0:
        missing.append("回写 0 处(注入没落到任何锚点上，这一项是空转)")
    p2 = run(None, base)
    if p2.returncode != 0:
        missing.append("renail 之后判红仍不为 0")
    after = read_docs(tmp)
    changed = 0
    for f, text in injected.items():
        a, b = text.split("\n"), after.get(f, "").split("\n")
        if len(a) != len(b):
            missing.append("%s 的行数被改动" % f)
            continue
        for x, y in zip(a, b):
            if x == y:
                continue
            changed += 1
            if re.sub(r"\d", "", x) != re.sub(r"\d", "", y):
                missing.append("%s 的改动越过了数字" % f)
    if changed == 0:
        missing.append("注入与回写之间没有任何一行变过")
    before = dict(after)
    p3 = run("--renail", os.path.join(tmp, "no-such-log-dir"))
    if p3.returncode == 0:
        missing.append("缺板子日志时 renail 退出 0")
    if read_docs(tmp) != before:
        missing.append("缺板子日志时 renail 仍然写了文档")
    shutil.rmtree(tmp, ignore_errors=True)
    verdict = ("OK — 注入的 %d 处被钉回真值，句子一字未动，无日志时拒绝落盘" % fixed
               if not missing else "失败 — %s" % "; ".join(missing))
    print("renail-selftest: %s" % verdict)
    if missing:
        for l in out.split("\n"):
            if l.strip().startswith(("renail", "drift", "[需处理]")):
                print("  " + l.strip())
    return 1 if missing else 0


def do_renail():
    """--renail：把被复述的数字回写成板子真值，只动数字不动句子。

    四种情况拒绝落盘：回写点里有 pass=0 的 SELF-SKIP 阶段（那个数不是真值）、两个
    规则把同一个数字归给不同套件、回写要动到数字以外的字符、回写后内存里重扫仍
    不为 0。拒绝都在写盘之前，所以不存在「改了一半」。
    """
    if not truth:
        print("[需处理] renail 没有抓到任何套件真值(板子日志是空的?)，拒绝落盘")
        sys.exit(1)
    docs = read_docs(ROOT)
    _, _, targets = scan(docs)
    ops = {}
    for (f, i, span, name, num) in targets:
        want = str(truth[name])
        if num == want:
            continue
        if name in UNVERIFIABLE:
            print("[需处理] %s:%d %s 在最新板上 SELF-SKIP(pass=0)，它的 pass 数不是真值，"
                  "拒绝回写(要人工钉)" % (f, i, name))
            sys.exit(1)
        slot = ops.setdefault(f, {}).setdefault(i, {})
        prev = slot.get(span)
        if prev is not None and prev[0] != want:
            print("[需处理] %s:%d 同一个数字被两条规则归给不同套件(%s 与 %s)，"
                  "语义含糊，拒绝回写" % (f, i, prev[1], name))
            sys.exit(1)
        slot[span] = (want, name, num)
    new_docs, ledger = {}, []
    for f in FILES:
        if f not in ops:
            continue
        lines = docs[f].split("\n")
        for i in sorted(ops[f]):
            items = sorted((s, e, w, n, o) for (s, e), (w, n, o) in ops[f][i].items())
            for a, b in zip(items, items[1:]):
                if a[1] > b[0]:
                    print("[需处理] %s:%d 两条归属规则指到重叠的数字片段(%s 与 %s)，拒绝回写"
                          % (f, i, a[3], b[3]))
                    sys.exit(1)
            old = lines[i - 1]
            new = old
            for (s, e, want, name, num) in reversed(items):
                new = new[:s] + want + new[e:]
            if re.sub(r"\d", "", old) != re.sub(r"\d", "", new):
                print("[需处理] %s:%d 回写要动到数字以外的字符，拒绝落盘" % (f, i))
                sys.exit(1)
            lines[i - 1] = new
            for (s, e, want, name, num) in items:
                ledger.append("%s:%d  %s: doc=%s -> truth=%s" % (f, i, name, num, want))
        new_docs[f] = "\n".join(lines)
    if not new_docs:
        print("renail: 回写 0 处 —— 文档里的复述已经全部等于板子真值")
        sys.exit(0)
    merged = dict(docs)
    merged.update(new_docs)
    still, _, _ = scan(merged)
    if still:
        print("[需处理] renail 回写后仍判红 %d 处，说明回写点与判定不一致，拒绝落盘："
              % len(still))
        for x in still:
            print("  " + x)
        sys.exit(1)
    for f, text in new_docs.items():
        io.open(os.path.join(ROOT, f), "w", encoding="utf-8").write(text)
    print("renail: 回写 %d 处数字，句子一字未动；内存里重扫 drift=0 后才落盘" % len(ledger))
    for x in ledger:
        print("  " + x)
    sys.exit(0)


if SELFTEST:
    sys.exit(_selftest(src))
if RENAIL_SELFTEST:
    sys.exit(_renail_selftest(src))
if RENAIL:
    do_renail()

bad, unverified, _ = scan(read_docs(ROOT))
print("drift: %d" % len(bad))
for b in bad:
    print("  " + b)
for u in sorted(set(unverified)):
    print("  note: " + u)
print("判据: 文档里每句「X 套件 N 条断言」都必须等于该套件最近一次 GREEN 实跑的 pass 数"
      "(红板的 pass 只数到中断处); "
      "名字不挨着也算(归给行内它前面最近的那个套件名)；\n"
      "      改套件计数的那次改动必须同时改文档并重跑整板。")
sys.exit(1 if bad else 0)
