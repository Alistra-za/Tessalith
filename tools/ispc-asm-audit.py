"""Assembly audit of exact ISPC code (.claude/skills/ispc-kernels/references/assembly-audit.md).

  py -3.13 -I tools/ispc-asm-audit.py --ispc <ispc.exe> --scope <regex> [--scope <regex>...] --out <scratch dir>
      [--source <file.ispc>] [--base <git rev>]

  --ispc    ISPC 1.32.0, the compiler of tools/regen-ispc.ps1; any other version banner is refused (exit 2).
  --scope   Python regex searched in each assembly function name (mangled bodies such as `name___<types>_avx2` and
            C entry points such as `name_avx2`). Repeatable. The scope is every function a regex matches plus every
            function those reach by `call` or `jmp` in the same file; calls to code outside the file (`memset`,
            `__chkstk`) are listed, not counted. `inline` ISPC functions have no assembly function of their own, so
            select the exports they are inlined into.
  --out     Scratch folder for the assembly; each run overwrites its .s files. Keep it in .claude/scratch/.
  --source  The source to audit (default crates/encoders-sys/vendor/bc7e/bc7e.ispc, which includes
            ../ispctc/kernel.ispc). A copy for a mutation keeps the bc7e/ and ispctc/ folders side by side.
  --base    Also build the source at this git rev (`git show`, into <out>/base, never a checkout) and report, per
            target and class, the counts of the functions outside the scope (the inherited code) in both builds and
            every function whose count rose. --base builds the --source path when git tracks it, otherwise the default
            source. A rise is reported, not failed.

Each source compiles once from the repo root with tools/regen-ispc.ps1's flags plus `--emit-asm
--x86-asm-syntax=att`; ISPC writes one file per target (<stem>_sse2.s, <stem>_avx2.s, <stem>_avx512skx.s) and the
dispatcher <stem>.s, which is not audited. tools/ispc-asm-audit-stub.ispc compiles with the same flags as the
positive controls: export ctl_<class> holds one instance of each class.

Matchers. An instruction's mnemonic (its first token, after a lock or rep prefix) must match one regex whole.

  class   regex (fullmatch)                              stub hits, ISPC 1.32.0               control on
  fma     vf(n)?m(add|sub)\\w*                            vfmadd213ps, vfmsub231pd, ...       avx2, avx512skx
  rcp     v?rcp(14|28)?[ps][sd]                          rcpps, vrcpps, vrcp14ps, vrcp14pd   all
  rsqrt   v?rsqrt(14|28)?[ps][sd]                        rsqrtps, vrsqrtps, vrsqrt14ps/pd    all
  cvt64   v?cvttsd2si[lq]?, v?cvtt[ps][sd]2u?qq          cvttsd2si, vcvttsd2si, vcvttpd2qq   all
  fdiv    v?div[ps][sd]                                  none                                none
  sqrt    v?sqrt[ps][sd]                                 sqrtps, sqrtpd, vsqrtps, vsqrtpd    all
  idiv    i?div[bwlq]                                    idivl                               all

FMA does not exist on SSE2. The stub's varying float and double `/` (and a `1.0f / x`) compile under --opt=fast-math to
a reciprocal estimate plus Newton steps (rcp, and FMA on AVX2 and AVX-512), so the fdiv matcher has no control. Some
`/` still compile to a division: the vendored unit holds divps in `block_quant` and `bc6h_bracket_collapsed`. A `/`
in exact code can show up as either class, so grep the source for `/` too. On AVX2 a double rcp or rsqrt is a float estimate (vrcpps,
vrsqrtps) refined in double.

Exit 0 when every control hits on its targets and the scope is non-empty and counts 0 in every class on every
target; 1 when any of those fails; 2 on a usage, version or compile error.
"""
import argparse
import concurrent.futures
import pathlib
import posixpath
import re
import subprocess
import sys

REPO = pathlib.Path(__file__).resolve().parent.parent
DEFAULT_SOURCE = REPO / "crates/encoders-sys/vendor/bc7e/bc7e.ispc"
STUB = REPO / "tools/ispc-asm-audit-stub.ispc"
# tools/regen-ispc.ps1's flags, then the assembly output.
FLAGS = ["-O2", "--arch=x86-64", "--target-os=windows", "--target=sse2,avx2,avx512skx-x16", "--opt=fast-math",
         "--emit-asm", "--x86-asm-syntax=att"]
TARGETS = ("sse2", "avx2", "avx512skx")
ALL = frozenset(TARGETS)
# (class, regexes, targets whose stub must hit, stub function)
MATCHERS = [
    ("fma", [r"vf(n)?m(add|sub)\w*"], frozenset({"avx2", "avx512skx"}), "ctl_fma"),
    ("rcp", [r"v?rcp(14|28)?[ps][sd]"], ALL, "ctl_rcp"),
    ("rsqrt", [r"v?rsqrt(14|28)?[ps][sd]"], ALL, "ctl_rcp"),
    ("cvt64", [r"v?cvttsd2si[lq]?", r"v?cvtt[ps][sd]2u?qq"], ALL, "ctl_cvt64"),
    ("fdiv", [r"v?div[ps][sd]"], frozenset(), "ctl_fdiv"),
    ("sqrt", [r"v?sqrt[ps][sd]"], ALL, "ctl_sqrt"),
    ("idiv", [r"i?div[bwlq]"], ALL, "ctl_idiv"),
]
CLASSES = [m[0] for m in MATCHERS]
COMPILED = [(c, [re.compile(r) for r in rs]) for c, rs, _, _ in MATCHERS]
PREFIXES = {"lock", "rep", "repe", "repz", "repne", "repnz", "notrack", "data16", "{vex}", "{vex3}", "{evex}"}
FUNC_BEGIN = re.compile(r"^([^\s:#]+):\s+# @(\S+)\s*$")
INCLUDE = re.compile(rb'^\s*#\s*include\s+"([^"]+)"', re.M)


def fail_usage(msg):
    print(f"error: {msg}", file=sys.stderr)
    sys.exit(2)


def classify(mnemonic):
    for cls, regs in COMPILED:
        if any(r.fullmatch(mnemonic) for r in regs):
            return cls
    return None


def parse(path):
    """Returns {function: (class counts, call/jmp targets)} for one target's assembly."""
    funcs = {}
    cur = None
    begins = ends = 0
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            m = FUNC_BEGIN.match(line)
            if m and m.group(1) == m.group(2):
                begins += 1
                cur = m.group(1)
                funcs[cur] = (dict.fromkeys(CLASSES, 0), set())
                continue
            if "# -- End function" in line:
                ends += 1
                cur = None
                continue
            if cur is None or not line[:1].isspace():
                continue
            toks = line.split("#", 1)[0].split()
            while toks and toks[0] in PREFIXES:
                toks = toks[1:]
            if not toks or toks[0].startswith("."):
                continue
            mn = toks[0].lower()
            cls = classify(mn)
            if cls:
                funcs[cur][0][cls] += 1
            if (mn.startswith("call") or mn.startswith("j")) and len(toks) > 1 and not toks[1].startswith("*"):
                funcs[cur][1].add(toks[1].rstrip(","))
    if not funcs or begins != ends:
        fail_usage(f"{path}: parsed {begins} function starts and {ends} ends; not ISPC 1.32.0 AT&T assembly?")
    return funcs


def compile_asm(ispc, source, stem):
    stem.parent.mkdir(parents=True, exist_ok=True)
    outs = {t: stem.parent / f"{stem.name}_{t}.s" for t in TARGETS}
    for p in outs.values():
        p.unlink(missing_ok=True)
    try:
        src = source.relative_to(REPO).as_posix()
    except ValueError:
        src = str(source)
    r = subprocess.run([ispc, *FLAGS, src, "-o", str(stem) + ".s"], cwd=REPO, capture_output=True,
                       encoding="utf-8", errors="replace")
    missing = [str(p) for p in outs.values() if not p.is_file()]
    if r.returncode or missing:
        sys.stderr.write(r.stdout + r.stderr)
        fail_usage(f"ispc failed on {src} (exit {r.returncode}; missing {', '.join(missing) or 'nothing'})")
    return outs


def extract_rev(rev, rel, dest):
    """Writes rel and every file it #includes (relative, recursively) at rev under dest, keeping the layout."""
    todo, seen = [rel], set()
    while todo:
        p = todo.pop()
        if p in seen:
            continue
        seen.add(p)
        r = subprocess.run(["git", "-C", str(REPO), "show", f"{rev}:{p}"], capture_output=True)
        if r.returncode:
            fail_usage(f"git show {rev}:{p} failed: {r.stderr.decode(errors='replace').strip()}")
        out = dest / p
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_bytes(r.stdout)
        for inc in INCLUDE.findall(r.stdout):
            todo.append(posixpath.normpath(posixpath.join(posixpath.dirname(p), inc.decode())))
    return dest / rel


def select(funcs, scopes):
    """Returns (scope functions, the ones only reached by call/jmp, external call targets)."""
    picked = {n for n in funcs if any(s.search(n) for s in scopes)}
    seeds = set(picked)
    todo = list(picked)
    external = set()
    while todo:
        for t in funcs[todo.pop()][1]:
            if t in funcs:
                if t not in picked:
                    picked.add(t)
                    todo.append(t)
            elif not t.startswith(".L"):
                external.add(t)
    return picked, picked - seeds, external


def short(name, width=110):
    return name if len(name) <= width else name[:width - 3] + "..."


def table(title, rows):
    print(title)
    print(f"  {'class':<7}" + "".join(f"{t:>14}" for t in TARGETS))
    for cls in CLASSES:
        print(f"  {cls:<7}" + "".join(f"{rows[t][cls]:>14}" for t in TARGETS))


def main():
    ap = argparse.ArgumentParser(description="Assembly audit of exact ISPC code; see the header for the rules.")
    ap.add_argument("--ispc", required=True)
    ap.add_argument("--scope", action="append", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--source", default=str(DEFAULT_SOURCE))
    ap.add_argument("--base")
    a = ap.parse_args()
    scopes = [re.compile(s) for s in a.scope]
    source = pathlib.Path(a.source).resolve()
    if not source.is_file():
        fail_usage(f"no source at {source}")
    out = pathlib.Path(a.out).resolve()
    try:
        ver = subprocess.run([a.ispc, "--version"], capture_output=True, encoding="utf-8", errors="replace")
    except OSError as e:
        fail_usage(f"cannot run {a.ispc}: {e}")
    if "1.32.0" not in ver.stdout + ver.stderr:
        fail_usage(f"ISPC 1.32.0 required as --ispc; got: {(ver.stdout + ver.stderr).strip()}")

    jobs = {"src": (source, out / "src" / "unit"), "stub": (STUB, out / "stub" / "stub")}
    if a.base:
        rel = DEFAULT_SOURCE.relative_to(REPO).as_posix()
        if source.is_relative_to(REPO):
            cand = source.relative_to(REPO).as_posix()
            if subprocess.run(["git", "-C", str(REPO), "ls-files", "--error-unmatch", cand],
                              capture_output=True).returncode == 0:
                rel = cand
        jobs["base"] = (extract_rev(a.base, rel, out / "base" / "tree"), out / "base" / "unit")
        print(f"base: {a.base}:{rel}")
    print(f"source: {source}")
    with concurrent.futures.ThreadPoolExecutor(len(jobs)) as ex:
        futs = {k: ex.submit(compile_asm, a.ispc, s, stem) for k, (s, stem) in jobs.items()}
        built = {k: f.result() for k, f in futs.items()}

    failed = False
    print("\npositive controls (stub hits in ctl_<class>; '-' = no control on that target)")
    print(f"  {'class':<7}" + "".join(f"{t:>14}" for t in TARGETS))
    stub = {t: parse(built["stub"][t]) for t in TARGETS}
    for cls, _, want, fn in MATCHERS:
        cells = []
        for t in TARGETS:
            ctl = re.compile(rf"{fn}(___|_{t}$)")
            hits = sum(c[cls] for n, (c, _) in stub[t].items() if ctl.match(n))
            if t in want and hits == 0:
                failed = True
                cells.append("MISSED")
            else:
                cells.append(str(hits) if t in want else f"-({hits})" if hits else "-")
        print(f"  {cls:<7}" + "".join(f"{c:>14}" for c in cells))

    src = {t: parse(built["src"][t]) for t in TARGETS}
    counts, scope_sets = {}, {}
    for t in TARGETS:
        picked, reached, external = select(src[t], scopes)
        scope_sets[t] = picked
        print(f"\n{t}: {len(picked)} functions in scope ({len(reached)} reached by call/jmp)")
        if not picked:
            failed = True
            print("  EMPTY scope: no function matches --scope")
        for n in sorted(reached):
            print(f"  reached: {short(n)}")
        if external:
            print(f"  calls outside the file: {', '.join(sorted(external))}")
        counts[t] = dict.fromkeys(CLASSES, 0)
        for n in sorted(picked):
            c = src[t][n][0]
            for cls in CLASSES:
                counts[t][cls] += c[cls]
            hit = {k: v for k, v in c.items() if v}
            if hit:
                print(f"  {short(n)}: " + ", ".join(f"{k} {v}" for k, v in hit.items()))
    for s in scopes:
        if not any(s.search(n) for t in TARGETS for n in src[t]):
            print(f"note: --scope {s.pattern} matches no function")
    print()
    table("in scope (0 required)", counts)
    if any(v for t in TARGETS for v in counts[t].values()):
        failed = True

    if a.base:
        base = {t: parse(built["base"][t]) for t in TARGETS}
        print()
        rows = {t: {} for t in TARGETS}
        rises = []
        for t in TARGETS:
            base_scope, _, _ = select(base[t], scopes)
            names = (set(src[t]) | set(base[t])) - scope_sets[t] - base_scope
            for cls in CLASSES:
                b = sum(base[t][n][0][cls] for n in names if n in base[t])
                c = sum(src[t][n][0][cls] for n in names if n in src[t])
                rows[t][cls] = f"{b}->{c}"
            for n in sorted(names):
                for cls in CLASSES:
                    b = base[t][n][0][cls] if n in base[t] else 0
                    c = src[t][n][0][cls] if n in src[t] else 0
                    if c > b:
                        rises.append(f"  {t} {cls} {b}->{c}: {short(n)}")
        table(f"inherited (outside the scope), base {a.base} -> source", rows)
        print("\n".join(rises) if rises else "no inherited count rose")

    print("\nFAIL" if failed else "\nPASS")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
