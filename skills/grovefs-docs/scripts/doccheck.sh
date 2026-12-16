#!/usr/bin/env bash
# GroveFS 文档口径检查 —— 改过 README.md / README.zh.md / USAGE.md / USAGE.en.md / docs/*.md 后跑一遍。
# 用法: bash skills/grovefs-docs/scripts/doccheck.sh [仓库根目录]
#   GROVEFS_BIN=/path/to/grovefs  指定用来跑 --help 的二进制(默认 target/release/grovefs)
# 退出码: 0=干净; 1=有需处理的命中或结构错误。
# 检查项: 1 变更叙述 / 2 参数集合对账 / 2b 示例参数按子命令对账 / 3 Markdown 结构 /
#   4 新增用字 / 5 mount 坐标 / 6 套件断言数(+ 判红自测 + 回写自测)。
set -uo pipefail

# 用 readlink -f 解链:.qoder/skills/ 下是符号链,不解会算错仓库根
ROOT="${1:-$(cd "$(dirname "$(readlink -f "$0")")/../../.." && pwd)}"
DOCS=("$ROOT/README.md" "$ROOT/README.zh.md" "$ROOT/USAGE.md" "$ROOT/USAGE.en.md" "$ROOT/docs/docs.md" "$ROOT/docs/docs.en.md" "$ROOT/docs/deploy.md" "$ROOT/docs/deploy.en.md")
BIN="${GROVEFS_BIN:-$ROOT/target/release/grovefs}"
rc=0
say() { printf '\n== %s ==\n' "$1"; }

# ---------- 1. 变更史叙述 / 已移除开关名 ----------
# 规矩:文档只陈述当前版本。白名单只放行三类合法内容——当前版本内的真实回退语义、
# 运维回滚动作、「未实现(诚实标注)」负空间清单,以及口径条款本身。
HIST='已从代码|已从 CLI|已移除|已被移除|不再支持|不再提供|strict-view|ALLOW_LAZY_VIEW|改造前|改造后|旧版本|与旧版|旧行为|退回旧|新增了|现已支持|已落地|已经落地|gained|now also|now travel|fall back to the old'
WL='未实现|回滚|老服务端|不含该能力位|退化为独立拷贝|退回全量列表|退回通用|招魂|变更叙述|文档口径|不会注入|快照'
say "1. 变更史叙述扫描(应为 0 需处理项)"
hit=0
while IFS= read -r line; do
  [ -n "$line" ] || continue
  if printf '%s' "$line" | grep -qE "$WL"; then
    printf '  [放行] %s\n' "${line:0:140}"
  else
    printf '  [需处理] %s\n' "${line:0:140}"; hit=1
  fi
done < <(grep -nE "$HIST" "${DOCS[@]}" 2>/dev/null)
[ "$hit" = 1 ] && rc=1

# 前后对比数字只能靠启发式,且「两种当前档位的差别」(async RPO≈500ms vs --sync-repl 0)
# 属合法行为描述 —— 因此本项不影响退出码,只列出来供人逐条判断。
say "1b. 疑似前后对比数字(逐条人工确认,不影响退出码)"
grep -nE '[0-9](\.[0-9]+)?(s|ms|分钟|倍)[^a-zA-Z]{0,3}(→|->|降到|提到)|降到[ ]?[0-9]|倍提升|基线' "${DOCS[@]}" 2>/dev/null \
  | grep -vE '未实现|文档口径' | sed 's/^/  /'

# ---------- 2. 参数对账 ----------
say "2. 参数对账(文档里的 --xxx 是否真存在于 --help)"
real=$(mktemp); docf=$(mktemp); seen=$(mktemp); dtxt=$(mktemp); neg=$(mktemp); recs=$(mktemp)
trap 'rm -f "$real" "$docf" "$seen" "$dtxt" "$neg" "$recs"' EXIT
orph=/tmp/grovefs-doc-orphan-flags.txt
: > "$seen"
# 递归走 help 树:根 → 每个子命令 → 孙命令(view create 之类)。
# 注意:子命令清单先读进数组再递归,否则递归会截断正在被循环读取的临时文件。
# 抽参数名统一用带后顾的 -P:`--` 前不能贴字母/数字/连字符,否则日志文件名
# `/tmp/grovefs-mount--mnt-a.log` 里的 `--mnt-a` 会被当成一个参数(它是挂载点名字)。
# 结尾的裸 `-` 也不要:`--pg-*-pool[-max]` 这类前缀简写会截出 `pg-`,而它展开的两个真名
# (--pg-write-pool/--pg-read-pool)本来就各自在文档里被单独核过。
walk() {
  local path="$1" out c
  out=$("$BIN" $path --help 2>&1) || return 0
  printf '%s\n' "$out" | grep -oP -- '(?<![A-Za-z0-9_-])--[a-z][a-z0-9-]*' | sed 's/^--//' | grep -v -- '-$' | sort -u >> "$real"
  local -a subs=()
  while IFS= read -r c; do [ -n "$c" ] && subs+=("$c"); done < <(
    printf '%s\n' "$out" | sed -n '/^Commands:/,/^\(Options\|Arguments\):/p' \
      | awk 'NR>1 && $1 ~ /^[a-z][a-z0-9-]*$/ {print $1}')
  for c in "${subs[@]:-}"; do
    [ -n "$c" ] || continue
    case " $(tr '\n' ' ' < "$seen") " in *" $path $c "*) continue ;; esac
    printf '%s %s\n' "$path" "$c" >> "$seen"
    walk "$path $c"
  done
}
if [ -x "$BIN" ]; then
  walk ""
  sort -u -o "$real" "$real"
  # 文档侧:先剥掉**讲运维配方那一行**——配方脚本(`.bneck/*.sh`)的选项(`--yes`/`--list`/
  # `--rebuild-ledger`/`--no-drop`…)是配方的接口,不是 grovefs 的接口,列进 FOREIGN
  # 白名单等于放行今后任何同名臆造参数(`yes`、`list` 都是通用词),按行识别比按名字豁免准确。
  # 识别按脚本 basename 而不是完整路径:散文里常只写短名(如「`pg_drop_views.sh --rebuild-ledger`
  # 的干跑预演」),写全路径的行只是多数情况。
  # 已知代价:与配方脚本同行的 grovefs 臆造参数不会被这条规则抓到(同一行才剥)。
  # 配方目录可覆盖:`.bneck/` 是 gitignore 的 dot 目录,不随 git worktree 生成,
  # 在 worktree 里跑时 glob 取不到文件,这条剥规则会**静默失效**——配方的
  # `--yes`/`--list` 于是被读成文档臆造参数。所以允许指到主检出,并在空集时自报降级。
  for s in "${GROVEFS_RECIPE_DIR:-$ROOT/.bneck}"/*.sh; do [ -e "$s" ] && basename "$s"; done > "$recs"
  degraded=0
  # 文档侧最先剥掉的是**链接目标**:`](…)` 里的页内锚点 slug 用 `--` 表示「两个连字符」
  # (GitHub slug 把空格换成 `-`,原文 `… —— the directory stays where it is` 于是长成
  # `#1411-…--the-directory-stays-where-it-is`),`--` 正则会把整条 slug 读成一个参数。
  # 锚点不是命令,所以只保留链接文字(那才是给读者看的措辞),目标一律换成占位。
  mdtext() { for f in "${DOCS[@]}"; do cat "$f"; done \
      | sed -E 's/\]\([^)]*\)/](LINK)/g'; }
  if [ -s "$recs" ]; then
    mdtext | grep -vF -f "$recs" > "$dtxt"
  else
    mdtext > "$dtxt"
    degraded=1
  fi
  # 同一条规矩用于**别家工具的命令行**:`cargo test --release --test meta_ledger -- --ignored
  # --nocapture` 里的 `--test`/`--ignored`/`--nocapture` 是 cargo 的接口。`--ignored`/`--nocapture`
  # 早前在 FOREIGN 里按名字放行,`--test` 一直没有——但 `test` 是通用词,豁免它在语义上等于
  # 放行今后任何叫 `--test` 的臆造参数。所以这里也按行剥离:含 `cargo test` 的行整行不看。
  # 已知代价同配方行:与 cargo 命令同行书写的 grovefs 臆造参数不再被这条规则抓到。
  # 同一个道理适用于**cargo 自己的其它子命令行**:`cargo clippy --release --all-targets -- -D
  # warnings` 里的 `--all-targets`/`--lib` 是 cargo/clippy 的接口(板子的 `build` 段按 feature 面
  # 跑这套 lint,文档必须能写出这些面),同一条整行剥离规则。
  sed -i -e '/cargo test/d' -e '/cargo clippy/d' "$dtxt"
  # 同理适用于**引擎 treedb 的命令行**:`treedb-server --dir`、`treedb-backup --primary/--out`、
  # `treedb-pitr --archive/--to-seq`、`treedb-standby --promote` 等都是别家二进制的接口,不是
  # grovefs 的。这里也按行剥离(含 `treedb-` 的行整段不看):这些行同时出现的 grovefs 参数只有
  # `--meta-store`/`--dry-run`,二者在别处文档里反复出现、核覆盖不受影响;代价同 cargo 行。
  sed -i '/treedb-/d' "$dtxt"
  # 同一个道理适用于**数据库工具自己的命令行**(`pg_dump -Fc --format=…`、
  # `pg_restore --clean`、`psql -c …`)。这里不能整行删——`pg_dump` 在散文里也大量出现,
  # 那些行同时带着真的 grovefs 参数(实测整行删会一并弄丢 18 处 `--meta-store`)。所以只把
  # 「工具名 + 它后面的那一段」截掉(要求工具名前是行首/;/&/|/$ 、名后紧跟空格,散文里的
  # `pg_dump` 在反引号里不匹配)。代价实测:文档参数集只少 `clean`(pg_restore 的)与
  # `format`(pg_dump 的),没有真的 grovefs 参数被连带截掉。
  sed -i -E 's/(^|[;&|]|[$] )(sudo( -u [a-z]+)? +)?(pg_dump|pg_restore|psql) .*/\1ext-tool-cmd/' "$dtxt"
  # 配方集为空 = 这一项量不准,与其交出一份把脚本自带参数读成臆造参数的差集让
  # 人逐条分诊,不如明说跳过并判红(worktree 里 .bneck 不存在是 git 行为,不判红
  # 就会被当噪声忽略 —— 而真正的臆造参数就混在同一片噪声里)。
  if [ "$degraded" = 1 ]; then
    printf '  [需处理] 配方目录 %s 无 .sh → 集合对账**跳过**\n' "${GROVEFS_RECIPE_DIR:-$ROOT/.bneck}"
    printf '           配方行没剥掉时,配方脚本自带的 --yes/--list 会被读成文档臆造参数,\n'
    printf '           真臆造参数也就一并被当噪声放过去。重跑时加 GROVEFS_RECIPE_DIR=<主检出>/.bneck。\n'
    rc=1
  else
    grep -oP -- '(?<![A-Za-z0-9_-])--[a-z][a-z0-9-]*' "$dtxt" | sed 's/^--//' | grep -v -- '-$' | sort -u > "$docf"
    # 负空间清单(明说「未实现」的那几行)里点名的参数不算臆造。同一个道理适用于**当场否定**的写法
    # ——「口令只走 --password-file，没有 `--password`」是在告诉读者这个 flag 不存在，不是臆造它。
    grep -hE '未实现|别在当前版本上期待|没有.{0,3}--|never a.{0,3}--' "${DOCS[@]}" 2>/dev/null \
      | grep -oP -- '(?<![A-Za-z0-9_-])--[a-z][a-z0-9-]*' | sed 's/^--//' | sort -u > "$neg"
    comm -23 "$docf" "$real" > "$orph"
    comm -23 "$orph" "$neg" > "${orph}.2" && mv "${orph}.2" "$orph"
    # 噪声两类:别家工具的参数(rsync/cargo/systemd/journalctl/firewalld/pg_dump…),
    # 以及文档里的占位与通配写法(--xxx、--bw-*)。运维配方的选项不在这里,见上面的按行剥离。
    FOREIGN='delete-after|delete-before|delete-during|exclude|include|inplace|info|progress|partial|times|whole-file|verbose|release|nocapture|bench|features|ignored|now|since|until|no-pager|reload|enable|disable|status|full|state|format|permanent|add-rich-rule|zone|type|set-profile|daemon-reload|json-pretty|exec|xxx|bw-|no-default-features'
    nf=$(grep -cvE "^($FOREIGN)$" "$orph" || true)
    printf '  真实参数 %d 个,文档参数 %d 个,差集 %d 项(其中非外部工具/非负空间 %d 项)\n' \
      "$(wc -l < "$real")" "$(wc -l < "$docf")" "$(wc -l < "$orph")" "$nf"
    printf '  非外部工具、非占位的差集需逐条定性(应为空;完整差集见 %s):\n' "$orph"
    grep -vE "^($FOREIGN)$" "$orph" | sed 's/^/    --/'
    printf '  判据:出现在「未实现(诚实标注)」清单里的名字 = 合法(负空间说明);\n'
    printf '  当前版本根本没有的 grovefs 参数名被当真的写 = 需删改。\n'
    [ "$nf" -gt 0 ] && rc=1
    [ "$(wc -l < "$real")" -lt 40 ] && { printf '  [警告] 真实参数过少,walker 可能没走全(检查 %s)\n' "$BIN"; rc=1; }
  fi
else
  printf '  [跳过] 找不到可执行 %s(用 GROVEFS_BIN 指定)\n' "$BIN"
fi

# ---------- 2b. 示例参数按子命令对账 ----------
# 上面那项是全局集合成员检查:名字在整棵 help 树里存在就放过。所以「参数写在了不
# 接它的子命令示例里」这类错它一律放过(实测抓到一条:`apikey` 的示例里写了只有
# `web` 才接受的 `--api-key-file`,clap 当场报 unexpected argument);反过来,
# 配方脚本自带的参数它又只能误报。这里逐条示例取它自己那条命令的 `--help`
# Options 段做成员比对(参 flagcheck.py 的 doc),并自带注入自测。
say "2b. 示例参数按子命令对账(参数写在不接它的子命令上 = 需处理)"
GROVEFS_BIN="$BIN" python3 "$(dirname "$(readlink -f "$0")")/flagcheck.py" "$ROOT" || rc=1
# 闸门得证明自己拉得响:注入「拿别的子命令的参数写在本子命令示例里」的误配,要求
# 全报红、同时正确归属的那几条全不报红。
GROVEFS_BIN="$BIN" python3 "$(dirname "$(readlink -f "$0")")/flagcheck.py" "$ROOT" --selftest || rc=1

# ---------- 3. Markdown 结构(四份页:围栏闭合 + 页内锚点 + 跨页引用) ----------
say "3. docs/*.md 结构(围栏 / 锚点 / 断链 / .html 残留)"
python3 "$(dirname "$(readlink -f "$0")")/mdcheck.py" "${DOCS[@]: -4}" || rc=1

# ---------- 4. 新增用字校验(抓自打错字) ----------
say "4. 新增用字校验(文档历史上没出现过的汉字 = 逐个确认是否错字)"
if command -v git >/dev/null 2>&1 && git -C "$ROOT" rev-parse --git-dir >/dev/null 2>&1; then
  python3 - "$ROOT" <<'PY' || rc=1
import subprocess, sys, re
root = sys.argv[1]
files = ["README.md", "README.zh.md", "USAGE.md", "USAGE.en.md",
         "docs/docs.md", "docs/docs.en.md", "docs/deploy.md", "docs/deploy.en.md"]
diff = subprocess.run(["git", "-C", root, "diff", "-U0", "--"] + files,
                      capture_output=True, text=True).stdout
added = [l[1:] for l in diff.splitlines() if l.startswith("+") and not l.startswith("+++")]
if not added:
    print("  无文档改动,跳过")
    sys.exit(0)
new = set()
for a in added:
    new |= set(re.findall(r"[\u4e00-\u9fff]", a))
old = set()
for f in files:
    r = subprocess.run(["git", "-C", root, "show", f"HEAD:{f}"], capture_output=True, text=True)
    if r.returncode == 0:
        old |= set(re.findall(r"[\u4e00-\u9fff]", r.stdout))
odd = sorted(new - old)
print("  本次新增行里的生面孔汉字:", "".join(odd) or "(无)")
if odd:
    print("  -> 命中不等于错字(新写的句子自然带新字),逐字看一眼再收工;确认无误即可忽略。")
PY
else
  printf '  [跳过] 不在 git 仓库内\n'
fi

# ---------- 5. mount 示例必须带坐标 ----------
# 没有坐标的挂载现在是硬失败，所以文档里少写一个 --meta-server 就等于写了一条跑不通的命令。
say "5. 文档里的 mount 示例是否带坐标(应为 0 违反)"
python3 "$(dirname "$(readlink -f "$0")")/mountcheck.py" "$ROOT" || rc=1

# ---------- 6. 套件断言数与实跑对账 ----------
# 「X 套件 N 条断言」这类复述在本仓库错过几次(改代码不会让文档变红)，所以真值只取
# .build-bin/logs/<整板>/ 里的 SUMMARY 行；每个套件各取其**最近一次 fail=0** 的那趟——
# 红板的 pass 只数到中断处，拿它当真值会把「跑失败的套件」的总数改小。
# 最新板上有几个套件红着，这一项会单独列出来(不影响退出码，但那些数字未被最新板复验)。
# 缺日志分两种形状：主检出 skip + 退 0(确实还没跑过整板)；worktree 判红 —— 板子资产是 gitignore 的
# dot 目录、不随 worktree 生成，那个检出永远跑不出整板日志，静默 skip 会给出一条只跑了主检出零头
# 套件的绿灯。自测同样 fail-closed：没有注入目标时它什么都没验过，不能报「注入自测 OK」。
say "6. 套件断言数对账(真值 = 每套件最近一次 GREEN 实跑)"
python3 "$(dirname "$(readlink -f "$0")")/suitenumbers.py" "$ROOT" || rc=1
# 闸门得证明自己拉得响:把八份文档里每个复述的数字 +1 注入一份临时副本,
# 三条归属规则(挨着名字 / 行内最近套件名 / 明细行)必须都红,否则这一项等于没检查。
if python3 "$(dirname "$(readlink -f "$0")")/suitenumbers.py" "$ROOT" --selftest > /tmp/doccheck-selftest.out 2>&1; then
  tail -1 /tmp/doccheck-selftest.out | sed 's/^/  /'
else
  rc=1; tail -3 /tmp/doccheck-selftest.out | sed 's/^/  [需处理]/'
fi
# 生成这一半同样要自证:`--renail` 把注入的假数字钉回真值后必须 0 drift,逐行只允许数字
# 在动(文档另有一条禁止变更叙事的规矩),而读不到板子日志时它必须拒绝写任何文件。
# 这一项只跑临时副本,不碰仓库里的文档。
if python3 "$(dirname "$(readlink -f "$0")")/suitenumbers.py" "$ROOT" --renail-selftest > /tmp/doccheck-renail.out 2>&1; then
  tail -1 /tmp/doccheck-renail.out | sed 's/^/  /'
else
  rc=1; tail -4 /tmp/doccheck-renail.out | sed 's/^/  [需处理]/'
fi

say "结论"
if [ "$rc" = 0 ]; then printf '  OK\n'; else printf '  需处理(见上面 [需处理] / 结构错误 / 参数差集 / 跨子命令误配 / 示例缺坐标 / 计数漂移)\n'; fi
exit "$rc"
