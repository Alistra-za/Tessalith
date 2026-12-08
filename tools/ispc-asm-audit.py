"""Assembly audit of exact ISPC code (.claude/skills/ispc-kernels/references/assembly-audit.md).

  py -3.13 -I tools/ispc-asm-audit.py --ispc <ispc.exe> --scope <regex> [--scope <regex>...] --out <scratch dir>
      [--source <file.ispc>] [--base <git rev>] [--allow-indirect]
  py -3.13 -I tools/ispc-asm-audit.py --self-test

  --ispc    ISPC 1.32.0, the compiler of tools/regen-ispc.ps1. `--version` must exit 0 and print the token 1.32.0
            (not 1.32.0dev or 1.32.0-rc1); anything else is refused (exit 2).
  --scope   Python regex searched in each assembly function name (mangled bodies such as `name___<types>_avx2` and
            C entry points such as `name_avx2`). Repeatable; a malformed regex exits 2. The scope is every function
            a regex matches plus every function those reach by `call` or `jmp` in the same file; calls to code outside
            the file (`memset`, `__chkstk`) are listed, not counted. `inline` ISPC functions have no assembly function
            of their own, so select the exports they are inlined into.
  --allow-indirect
            Report an indirect `call *` or `jmp *` in the scope instead of failing on it. Without it the tool fails,
            because the callee cannot be followed. A switch's table dispatch is always allowed: the `jmp *%R` right
            after `leaq .LJTI<n>(%rip), %T`, `movslq (%T,<index>,4), %R` and `addq %T, %R` (LLVM's pattern).
  --out     Scratch folder (created if missing; keep it in .claude/scratch/). Each run writes into a new folder
            <out>/run-<random> that it creates and prints; the tool deletes nothing.
  --source  The source to audit (default crates/encoders-sys/vendor/bc7e/bc7e.ispc, which includes
            ../ispctc/kernel.ispc). A copy for a mutation keeps the bc7e/ and ispctc/ folders side by side.
  --base    Also build the source at this git rev (checked with `git rev-parse` first, then `git show` into the run
            folder, never a checkout) and report, per target and class, the counts of the inherited functions (every
            function of either build outside the current scope, so a helper that left the scope is still compared)
            in both builds and every function whose count rose. --base builds the --source path when git tracks it,
            otherwise the default source. A rise is reported, not failed.
  --self-test
            Runs the parser, matchers and the audit verdict (scope, indirect calls, controls, base comparison) and
            the version check on in-memory assembly; needs no ISPC. Exit 0 or 1.

Each source compiles once from the repo root with tools/regen-ispc.ps1's flags plus `--emit-asm
--x86-asm-syntax=att`; ISPC writes one file per target (<stem>_sse2.s, <stem>_avx2.s, <stem>_avx512skx.s) and the
dispatcher <stem>.s, which is not audited. tools/ispc-asm-audit-stub.ispc compiles with the same flags; each of its
ctl_* exports is a control in CONTROLS below.

Matchers. An instruction's mnemonic (its first token, after a lock or rep prefix) must match one regex whole.

  class   regex (fullmatch)                    stub hits, ISPC 1.32.0                         control on
  fma     vf(n)?m(add|sub)\\w*                  vfmadd213ps, vfmsub231pd, ...                 avx2, avx512skx
  rcp     v?rcp(14|28)?[ps][sd]                rcpps, vrcpps, vrcp14ps, vrcp14pd             all
  rsqrt   v?rsqrt(14|28)?[ps][sd]              rsqrtps, vrsqrtps, vrsqrt14ps, vrsqrt14pd     all
  cvt64   v?cvtts[sd]2u?si[lq]? with a 64-bit  cvttsd2si, cvttss2si, vcvttsd2si, vcvttss2si  all
          result; v?cvtt(ps|pd)2u?qq           (into %r..), vcvttsd2usi, vcvttss2usi,
                                               vcvttpd2qq, vcvttps2qq, vcvttpd2uqq, vcvttps2uqq
  fdiv    v?div[ps][sd]                        divps, divpd, vdivps, vdivpd                  all
  sqrt    v?sqrt[ps][sd]                       sqrtps, sqrtpd, vsqrtps, vsqrtpd              all
  idiv    i?div[bwlq]                          idivl                                         all

A scalar conversion counts as cvt64 when its mnemonic ends in q or, without a suffix, its destination (the last AT&T
operand) is a 64-bit register (%rax ... %r15). Conversions to 32 bits (an l suffix or %e.. destination,
cvttps2dq, cvttpd2dq) are left out; ctl_cvt32 checks they read 0. FMA does not exist on SSE2.

Under --opt=fast-math a varying `a / b` compiles to a reciprocal estimate plus Newton steps (rcp, and FMA on AVX2 and
AVX-512), while `x /= y` compiles to a division (ctl_fdiv; kernel.ispc's block_quant has one). A `/` in exact code can
show up as either class, so grep the source for `/` too. On AVX2 a double rcp or rsqrt is a float estimate (vrcpps,
vrsqrtps) refined in double.

Exit 0 when every control holds on its targets, the scope is non-empty, has no unresolved indirect call (or
--allow-indirect) and counts 0 in every class on every target; 1 when any of those fails; 2 on a usage, version,
revision, file-system or compile error (one line, no traceback).
"""
import argparse
import concurrent.futures
import contextlib
import io
import pathlib
import posixpath
import re
import subprocess
import sys
import tempfile

REPO = pathlib.Path(__file__).resolve().parent.parent
DEFAULT_SOURCE = REPO / "crates/encoders-sys/vendor/bc7e/bc7e.ispc"
STUB = REPO / "tools/ispc-asm-audit-stub.ispc"
# tools/regen-ispc.ps1's flags, then the assembly output.
FLAGS = ["-O2", "--arch=x86-64", "--target-os=windows", "--target=sse2,avx2,avx512skx-x16", "--opt=fast-math",
         "--emit-asm", "--x86-asm-syntax=att"]
TARGETS = ("sse2", "avx2", "avx512skx")
ALL = frozenset(TARGETS)
MATCHERS = [
    ("fma", [r"vf(n)?m(add|sub)\w*"]),
    ("rcp", [r"v?rcp(14|28)?[ps][sd]"]),
    ("rsqrt", [r"v?rsqrt(14|28)?[ps][sd]"]),
    ("cvt64", [r"v?cvtt(ps|pd)2u?qq"]),
    ("fdiv", [r"v?div[ps][sd]"]),
    ("sqrt", [r"v?sqrt[ps][sd]"]),
    ("idiv", [r"i?div[bwlq]"]),
]
SCALAR_CVT = re.compile(r"v?cvtts[sd]2u?si([lq]?)")
GPR64 = re.compile(r"%r(?:[abcd]x|[sd]i|[sb]p|[89]|1[0-5])")
CLASSES = [m[0] for m in MATCHERS]
COMPILED = [(c, [re.compile(r) for r in rs]) for c, rs in MATCHERS]
# (class, stub export, targets where it must hit); NEGATIVE ones must read 0 on every target.
CONTROLS = [
    ("fma", "ctl_fma", frozenset({"avx2", "avx512skx"})),
    ("rcp", "ctl_rcp", ALL),
    ("rsqrt", "ctl_rcp", ALL),
    ("cvt64", "ctl_cvt64_sd", ALL),
    ("cvt64", "ctl_cvt64_ss", ALL),
    ("cvt64", "ctl_cvt64_usd", ALL),
    ("cvt64", "ctl_cvt64_uss", ALL),
    ("cvt64", "ctl_cvt64_scalar", ALL),
    ("fdiv", "ctl_fdiv", ALL),
    ("sqrt", "ctl_sqrt", ALL),
    ("idiv", "ctl_idiv", ALL),
]
NEGATIVE = [("cvt64", "ctl_cvt32")]
PREFIXES = {"lock", "rep", "repe", "repz", "repne", "repnz", "notrack", "data16", "{vex}", "{vex3}", "{evex}"}
FUNC_BEGIN = re.compile(r"^([^\s:#]+):\s+# @(\S+)\s*$")
INCLUDE = re.compile(rb'^\s*#\s*include\s+"([^"]+)"', re.M)
VERSION = re.compile(r"(?<![\w.])1\.32\.0(?![\w.+-])")
# LLVM's switch dispatch: leaq .LJTI<n>(%rip), %T; movslq (%T,<index>,4), %R; addq %T, %R; jmp *%R.
JT_LEA = re.compile(r"\.LJTI\w+\(%rip\),\s*(%\w+)")
JT_LOAD = re.compile(r"\((%\w+),\s*%\w+,\s*4\),\s*(%\w+)")
JT_ADD = re.compile(r"(%\w+),\s*(%\w+)")


class Usage(Exception):
    pass


def classify(mnemonic, operands):
    m = SCALAR_CVT.fullmatch(mnemonic)
    if m:
        dest = operands.split(",")[-1].split("{")[0].strip()
        return "cvt64" if m.group(1) == "q" or (not m.group(1) and GPR64.fullmatch(dest)) else None
    for cls, regs in COMPILED:
        if any(r.fullmatch(mnemonic) for r in regs):
            return cls
    return None


def table_dispatch(prev, ops):
    """True when ops (`*%R`) is the jump of LLVM's table dispatch, given the three instructions before it."""
    if len(prev) < 3:
        return False
    (m1, o1), (m2, o2), (m3, o3) = prev[-3:]
    lea, load, add = JT_LEA.fullmatch(o1), JT_LOAD.fullmatch(o2), JT_ADD.fullmatch(o3)
    if not (m1 == "leaq" and m2 == "movslq" and m3 == "addq" and lea and load and add):
        return False
    t, r = lea.group(1), ops[1:]
    return load.group(1) == t and load.group(2) == r and add.group(1) == t and add.group(2) == r


class Func:
    def __init__(self):
        self.counts = dict.fromkeys(CLASSES, 0)
        self.targets = set()
        self.indirect = []


def parse(lines, where):
    """Returns {function: Func} for one target's assembly."""
    funcs = {}
    cur = None
    prev = []
    begins = ends = 0
    for line in lines:
        m = FUNC_BEGIN.match(line)
        if m and m.group(1) == m.group(2):
            begins += 1
            cur = funcs[m.group(1)] = Func()
            prev = []
            continue
        if "# -- End function" in line:
            ends += 1
            cur = None
            continue
        if cur is None:
            continue
        if not line[:1].isspace():
            prev = []
            continue
        toks = line.split("#", 1)[0].split(None, 1)
        while toks and toks[0] in PREFIXES:
            toks = toks[1].split(None, 1) if len(toks) > 1 else []
        if not toks or toks[0].startswith("."):
            continue
        mn = toks[0].lower()
        ops = toks[1].strip() if len(toks) > 1 else ""
        cls = classify(mn, ops)
        if cls:
            cur.counts[cls] += 1
        if (mn.startswith("call") or mn.startswith("j")) and ops:
            if not ops.startswith("*"):
                cur.targets.add(ops.split(",")[0].strip())
            elif not (mn.startswith("j") and table_dispatch(prev, ops)):
                cur.indirect.append((mn, ops))
        prev = (prev + [(mn, ops)])[-3:]
    if not funcs or begins != ends:
        raise Usage(f"{where}: parsed {begins} function starts and {ends} ends; not ISPC 1.32.0 AT&T assembly?")
    return funcs


def parse_file(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        return parse(f, path)


def version_ok(returncode, text):
    return returncode == 0 and VERSION.search(text) is not None


def compile_scopes(patterns):
    try:
        return [re.compile(p) for p in patterns]
    except re.error as e:
        raise Usage(f"bad --scope regex: {e}") from None


def select(funcs, scopes):
    """Returns (scope, the functions only reached by call/jmp, external targets, unresolved indirect calls)."""
    picked = {n for n in funcs if any(s.search(n) for s in scopes)}
    seeds = set(picked)
    todo = list(picked)
    external = set()
    while todo:
        for t in funcs[todo.pop()].targets:
            if t in funcs:
                if t not in picked:
                    picked.add(t)
                    todo.append(t)
            elif not t.startswith(".L"):
                external.add(t)
    indirect = [(n, mn, ops) for n in sorted(picked) for mn, ops in funcs[n].indirect]
    return picked, picked - seeds, external, indirect


def check_controls(stub):
    """stub: {target: funcs}. Returns (rows of (class, export, cells), failed)."""
    rows, failed = [], False
    for cls, fn, want in CONTROLS + [(c, f, None) for c, f in NEGATIVE]:
        cells = []
        for t in TARGETS:
            ctl = re.compile(rf"{fn}(___|_{t}$)")
            found = [f for n, f in stub[t].items() if ctl.match(n)]
            hits = sum(f.counts[cls] for f in found)
            if not found:
                failed = True
                cells.append("NO EXPORT")
            elif want is None:
                failed |= hits != 0
                cells.append("0" if hits == 0 else f"HIT {hits}")
            elif t in want:
                failed |= hits == 0
                cells.append(str(hits) if hits else "MISSED")
            else:
                cells.append(f"-({hits})" if hits else "-")
        rows.append((cls, fn if want is not None else fn + " (must be 0)", cells))
    return rows, failed


def inherited(src, base, scope):
    """Per-class totals (base, source) and rises over every function of either build outside scope."""
    names = (set(src) | set(base)) - scope
    totals = {}
    rises = []
    for cls in CLASSES:
        b = sum(base[n].counts[cls] for n in names if n in base)
        c = sum(src[n].counts[cls] for n in names if n in src)
        totals[cls] = (b, c)
    for n in sorted(names):
        for cls in CLASSES:
            b = base[n].counts[cls] if n in base else 0
            c = src[n].counts[cls] if n in src else 0
            if c > b:
                rises.append((n, cls, b, c))
    return totals, rises


def git(*args):
    return subprocess.run(["git", "-C", str(REPO), *args], capture_output=True)


def compile_asm(ispc, source, stem):
    stem.parent.mkdir(parents=True, exist_ok=True)
    outs = {t: stem.parent / f"{stem.name}_{t}.s" for t in TARGETS}
    try:
        src = source.relative_to(REPO).as_posix()
    except ValueError:
        src = str(source)
    r = subprocess.run([ispc, *FLAGS, src, "-o", str(stem) + ".s"], cwd=REPO, capture_output=True,
                       encoding="utf-8", errors="replace")
    missing = [str(p) for p in outs.values() if not p.is_file()]
    if r.returncode or missing:
        sys.stderr.write(r.stdout + r.stderr)
        raise Usage(f"ispc failed on {src} (exit {r.returncode}; missing {', '.join(missing) or 'nothing'})")
    return outs


def extract_rev(rev, rel, dest):
    """Writes rel and every file it #includes (relative, recursively) at rev under dest, a folder this run made."""
    todo, seen = [rel], set()
    while todo:
        p = todo.pop()
        if p in seen:
            continue
        seen.add(p)
        r = git("show", f"{rev}:{p}")
        if r.returncode:
            raise Usage(f"git show {rev}:{p} failed: {r.stderr.decode(errors='replace').strip()}")
        out = dest / p
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_bytes(r.stdout)
        for inc in INCLUDE.findall(r.stdout):
            todo.append(posixpath.normpath(posixpath.join(posixpath.dirname(p), inc.decode())))
    return dest / rel


def short(name, width=110):
    return name if len(name) <= width else name[:width - 3] + "..."


def table(title, cell):
    print(title)
    print(f"  {'class':<7}" + "".join(f"{t:>14}" for t in TARGETS))
    for cls in CLASSES:
        print(f"  {cls:<7}" + "".join(f"{cell(t, cls):>14}" for t in TARGETS))


def evaluate(stub, src, base, scopes, allow_indirect, base_label=""):
    """The verdict on parsed assembly ({target: funcs} each; base may be None). Returns (exit code, rises)."""
    rows, failed = check_controls(stub)
    print("\ncontrols (stub hits of the class in the export; '-' = no control on that target)")
    print(f"  {'class':<7}{'export':<30}" + "".join(f"{t:>14}" for t in TARGETS))
    for cls, fn, cells in rows:
        print(f"  {cls:<7}{fn:<30}" + "".join(f"{c:>14}" for c in cells))

    counts, scope_sets = {}, {}
    for t in TARGETS:
        picked, reached, external, indirect = select(src[t], scopes)
        scope_sets[t] = picked
        print(f"\n{t}: {len(picked)} functions in scope ({len(reached)} reached by call/jmp)")
        if not picked:
            failed = True
            print("  EMPTY scope: no function matches --scope")
        for n in sorted(reached):
            print(f"  reached: {short(n)}")
        if external:
            print(f"  calls outside the file: {', '.join(sorted(external))}")
        for n, mn, ops in indirect:
            print(f"  {'allowed' if allow_indirect else 'FAIL'}: unresolved indirect call in {short(n)}: {mn} {ops}")
        failed |= bool(indirect) and not allow_indirect
        counts[t] = dict.fromkeys(CLASSES, 0)
        for n in sorted(picked):
            c = src[t][n].counts
            for cls in CLASSES:
                counts[t][cls] += c[cls]
            hit = {k: v for k, v in c.items() if v}
            if hit:
                print(f"  {short(n)}: " + ", ".join(f"{k} {v}" for k, v in hit.items()))
    for s in scopes:
        if not any(s.search(n) for t in TARGETS for n in src[t]):
            print(f"note: --scope {s.pattern} matches no function")
    print()
    table("in scope (0 required)", lambda t, cls: counts[t][cls])
    if any(v for t in TARGETS for v in counts[t].values()):
        failed = True

    rises = []
    if base is not None:
        res = {t: inherited(src[t], base[t], scope_sets[t]) for t in TARGETS}
        print()
        table(f"inherited (outside the scope), base {base_label} -> source",
              lambda t, cls: "{}->{}".format(*res[t][0][cls]))
        rises = [(t, n, cls, b, c) for t in TARGETS for n, cls, b, c in res[t][1]]
        for t, n, cls, b, c in rises:
            print(f"  {t} {cls} {b}->{c}: {short(n)}")
        if not rises:
            print("no inherited count rose")

    print("\nFAIL" if failed else "\nPASS")
    return (1 if failed else 0), rises


def audit(a):
    scopes = compile_scopes(a.scope)
    source = pathlib.Path(a.source).resolve()
    if not source.is_file():
        raise Usage(f"no source at {source}")
    if a.base and git("rev-parse", "--verify", "--quiet", f"{a.base}^{{commit}}").returncode:
        raise Usage(f"--base {a.base} is not a commit in {REPO}")
    try:
        ver = subprocess.run([a.ispc, "--version"], capture_output=True, encoding="utf-8", errors="replace")
    except OSError as e:
        raise Usage(f"cannot run {a.ispc}: {e}") from None
    if not version_ok(ver.returncode, ver.stdout + ver.stderr):
        raise Usage(f"ISPC 1.32.0 required as --ispc; --version exited {ver.returncode}: "
                    f"{(ver.stdout + ver.stderr).strip()}")

    out = pathlib.Path(a.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    run = pathlib.Path(tempfile.mkdtemp(prefix="run-", dir=out))
    print(f"run folder: {run}")
    jobs = {"src": (source, run / "src" / "unit"), "stub": (STUB, run / "stub" / "stub")}
    if a.base:
        rel = DEFAULT_SOURCE.relative_to(REPO).as_posix()
        if source.is_relative_to(REPO) and git("ls-files", "--error-unmatch",
                                               source.relative_to(REPO).as_posix()).returncode == 0:
            rel = source.relative_to(REPO).as_posix()
        jobs["base"] = (extract_rev(a.base, rel, run / "base" / "tree"), run / "base" / "unit")
        print(f"base: {a.base}:{rel}")
    print(f"source: {source}")
    with concurrent.futures.ThreadPoolExecutor(len(jobs)) as ex:
        futs = {k: ex.submit(compile_asm, a.ispc, s, stem) for k, (s, stem) in jobs.items()}
        built = {k: f.result() for k, f in futs.items()}

    def load(k):
        return {t: parse_file(built[k][t]) for t in TARGETS}

    code, _ = evaluate(load("stub"), load("src"), load("base") if a.base else None, scopes, a.allow_indirect,
                       a.base or "")
    return code


def self_test():
    def fn(name, *ins):
        return [f"{name}:  # @{name}"] + [i if i.endswith(":") else f"\t{i}" for i in ins] + ["\t# -- End function"]

    def asm(*fns):
        return parse([line for f in fns for line in f], "fixture")

    def per_target(*fns):
        return {t: asm(*fns) for t in TARGETS}

    def verdict(src, base=None, allow=False, scope="^E$"):
        with contextlib.redirect_stdout(io.StringIO()):
            return evaluate(good, src, base, compile_scopes([scope]), allow, "fixture")

    checks = []

    def check(what, ok):
        checks.append(ok)
        print(f"{'ok  ' if ok else 'FAIL'} {what}")

    wide = asm(fn("f", "cvttss2si\t%xmm0, %rax", "vcvttsd2usi\t%xmm0, %rdx", "cvttsd2si\t%xmm0, %r9",
                  "cvttsd2siq\t(%rcx), %rax", "vcvttps2uqq\t%ymm0, %zmm1 {%k1}", "vcvttpd2qq\t{sae}, %zmm0, %zmm1"))
    narrow = asm(fn("f", "cvttsd2si\t%xmm0, %eax", "cvttss2sil\t%xmm0, %eax", "cvttps2dq\t%xmm0, %xmm1",
                    "vcvttsd2usi\t%xmm0, %r10d", "vcvttpd2dq\t%zmm0, %ymm1"))
    check("cvt64: all 6 64-bit results count", wide["f"].counts["cvt64"] == 6)
    check("cvt64: no 32-bit result counts", narrow["f"].counts["cvt64"] == 0)

    good = {t: asm(*[fn(f"{f}_{t}", "vfmadd213ps\t%ymm0, %ymm1, %ymm2", "rcpps\t%xmm0, %xmm1",
                        "rsqrtps\t%xmm0, %xmm1", "cvttsd2si\t%xmm0, %rax", "divps\t%xmm0, %xmm1",
                        "sqrtps\t%xmm0, %xmm1", "idivl\t%ecx")
                     for f in sorted({c[1] for c in CONTROLS})],
                   fn(f"ctl_cvt32_{t}", "cvttps2dq\t%xmm0, %xmm1")) for t in TARGETS}
    check("controls pass when every export hits", not check_controls(good)[1])
    nodiv = {t: dict(good[t]) for t in TARGETS}
    nodiv["sse2"]["ctl_fdiv_sse2"] = asm(fn("x", "nop"))["x"]
    check("a missing fdiv control fails", check_controls(nodiv)[1])
    cvt32 = {t: dict(good[t]) for t in TARGETS}
    cvt32["avx2"]["ctl_cvt32_avx2"] = asm(fn("x", "vcvttsd2si\t%xmm0, %rax"))["x"]
    check("a cvt64 hit in ctl_cvt32 fails", check_controls(cvt32)[1])

    check("clean scope: verdict 0", verdict(per_target(fn("E", "nop")))[0] == 0)
    check("empty scope: verdict 1", verdict(per_target(fn("E", "nop")), scope="^nomatch$")[0] == 1)
    check("callee reached by call is gated: verdict 1",
          verdict(per_target(fn("E", "callq\tB"), fn("B", "vfmadd213ps\t%ymm0, %ymm1, %ymm2")))[0] == 1)
    indirect = per_target(fn("E", "callq\t*%rax"))
    check("indirect call: verdict 1", verdict(indirect)[0] == 1)
    check("indirect call with --allow-indirect: verdict 0", verdict(indirect, allow=True)[0] == 0)
    dispatch = ["leaq\t.LJTI3_0(%rip), %r9", "movslq\t(%r9,%rax,4), %rax", "addq\t%r9, %rax", "jmpq\t*%rax"]
    check("switch table dispatch: verdict 0", verdict(per_target(fn("E", *dispatch)))[0] == 0)
    check("other indirect jmp beside a switch: verdict 1",
          verdict(per_target(fn("E", *dispatch, ".LBB3_1:", "jmpq\t*%rdx")))[0] == 1)
    check("dispatch broken by a label: verdict 1",
          verdict(per_target(fn("E", *dispatch[:3], ".LBB3_2:", dispatch[3])))[0] == 1)

    code, rises = verdict(per_target(fn("E", "nop"), fn("H", "divps\t%xmm1, %xmm0")),
                          base=per_target(fn("E", "callq\tH"), fn("H", "nop")))
    check("helper that left the scope is compared as inherited",
          code == 0 and sorted(rises) == sorted((t, "H", "fdiv", 0, 1) for t in TARGETS))

    check("version 1.32.0 accepted", version_ok(0, "Intel(r) ISPC, 1.32.0 (build commit x)"))
    check("version 1.32.0dev refused", not version_ok(0, "Intel(r) ISPC, 1.32.0dev (build commit x)"))
    check("version 1.32.0-rc1 refused", not version_ok(0, "Intel(r) ISPC, 1.32.0-rc1 (build)"))
    check("version 1.31.0 refused", not version_ok(0, "Intel(r) ISPC, 1.31.0 (build)"))
    check("failed --version refused", not version_ok(1, "Intel(r) ISPC, 1.32.0 (build)"))
    try:
        compile_scopes(["["])
        check("bad --scope regex is a usage error", False)
    except Usage:
        check("bad --scope regex is a usage error", True)

    print("PASS" if all(checks) else "FAIL")
    return 0 if all(checks) else 1


def main():
    ap = argparse.ArgumentParser(description="Assembly audit of exact ISPC code; see the header for the rules.")
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--ispc")
    ap.add_argument("--scope", action="append")
    ap.add_argument("--out")
    ap.add_argument("--source", default=str(DEFAULT_SOURCE))
    ap.add_argument("--base")
    ap.add_argument("--allow-indirect", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    if not (a.ispc and a.scope and a.out):
        ap.error("--ispc, --scope and --out are required")
    try:
        return audit(a)
    except Usage as e:
        print(f"error: {e}", file=sys.stderr)
    except (OSError, subprocess.SubprocessError) as e:
        print(f"error: {type(e).__name__}: {e}", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
