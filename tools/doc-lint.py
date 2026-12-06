"""Doc lint: the mechanical rules of docs/DOCUMENTATION.md (sections 1, 4, 6) and the modder-voice skill.

  py -3.13 -I tools/doc-lint.py [--root .]
      Prints one line per failure as <file>:<line>: <rule>: <what to do>; exits 1 when any rule fails, 2 when it
      found no wiki pages. A warning prints "warning:" and does not change the exit code.

Fail rules:
  history      README.md, docs/gui.md, docs/wiki/*.md: "used to" (not after is, are, be, was or were: "is used to
               set" is current state), "previously", "since <version>" (since 1.x, since 3.0, since v3.0.0),
               "in earlier versions", "(new)" (section 1; history goes in CHANGELOG.md). "now" and "no longer" are
               not checked.
  as-above     docs/wiki/*.md: "as above" and "as below" (a section never leans on the reader's memory).
  changelog    CHANGELOG.md: each released section's ### headings are an ordered subset of Main, Engine, GUI, CLI,
               Common, with Main first (section 6). 0.8.0-alpha.1 is allowlisted by name.
  budget       docs/wiki/*.md: size limits of section 4 (a page over the limit is compacted, never split). Every page
               not starting with "_" is linked from _Sidebar.md.
  callout      docs/wiki/*.md: at most two IMPORTANT lines per page. README.md, docs/gui.md and docs/wiki/*.md: no
               BOM, no image with empty alt text.
  release-notes
               RELEASE-NOTES.md: no BOM; one "## " heading, "Unreleased" or a version, as the first line; one to
               twelve top-level bullets; the last line is exactly RELEASE_LINK (section 6). Code fences are skipped.
  retired      README.md, CONTRIBUTING.md, docs/wiki/*.md, docs/research/*.md, crates/encoders-sys/vendor/README-VENDOR.md
               and .claude/DECISIONS.md: a name from tools/retired-names.txt (one name per line, why after "#",
               and "@allow <file> | <fragment of the line> | <reason>" lines). DECISIONS-ARCHIVE.md and
               DECISIONS-1.x.md are never read. A line passes when it links a /blob/<sha>/ or /tree/<sha>/ URL, says
               (within 80 characters of every use of the name) it is removed, refused, retired, rejected, fails, "no longer" or "since <Note letters>", sits in
               README-VENDOR's "Object hash history", "Retired patch files", "BC7 patch history", "BC6H patch
               history" or "rgbcx patch history" section, or is allowed by an @allow entry. An @allow entry that
               matches no line fails too, so the list shrinks with the docs.
Warning rules: six or more top-level bullets in a row on a wiki page (_Sidebar.md excluded); a general wiki page
past the warning size of section 4.
"""
# shortcut: the scans read text line by line, so a phrase split across two lines is missed and a phrase inside a
# code fence is judged like prose; upgrade when a page needs either.
import argparse
import pathlib
import re
import sys

# Section 4 numbers. "About" means 5 % over (and 5 % under for the lower bound).
KB = 1024
SLACK = 1.05
GENERAL_BYTES = 20 * KB
GENERAL_WORDS = 3300
WARN_BYTES = 15 * KB
WARN_WORDS = 2500
TABLE_PAGES = {"Texture-Types.md", "Project-Config.md", "Project-Config-Fields.md", "Diagnostic-Codes.md", "PBR-Reference.md"}
TABLE_BYTES = 30 * KB
NO_LIMIT_PAGES = {"CLI-Reference.md"}
MIN_BYTES = 2 * KB

HISTORY = [
    # "is used to <verb>" says what a thing is for, not what it did.
    (re.compile(r"(?<!\bis )(?<!\bare )(?<!\bbe )(?<!\bwas )(?<!\bwere )\bused to\b", re.I), "used to"),
    (re.compile(r"\bpreviously\b", re.I), "previously"),
    (re.compile(r"\bsince v?\d+\.(?:x|\d+)(?:\.\d+)?\b", re.I), "since <version>"),
    (re.compile(r"\bin earlier versions\b", re.I), "in earlier versions"),
    (re.compile(r"\(new\)", re.I), "(new)"),
]
ABOVE = re.compile(r"\bas (?:above|below)\b", re.I)
CALLOUT = re.compile(r"^\s*(?:[-*+>]\s+)*(?:\*\*|\[!)?IMPORTANT\b")
EMPTY_ALT = re.compile(r"!\[\]\(")
BULLET = re.compile(r"^[-*+] ")
HEADINGS = ["Main", "Engine", "GUI", "CLI", "Common"]
CHANGELOG_ALLOW = {"0.8.0-alpha.1"}
BULLET_RUN = 6
RELEASE_HEAD = re.compile(r"^## (?:Unreleased|\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?)$")
RELEASE_BULLETS = 12
RELEASE_LINK = "Full changelog: https://github.com/Alistra-za/Tessalith/blob/main/CHANGELOG.md"


RETIRED_FILES = ["README.md", "CONTRIBUTING.md", "crates/encoders-sys/vendor/README-VENDOR.md", ".claude/DECISIONS.md"]
RETIRED_GLOBS = ["docs/wiki/*.md", "docs/research/*.md"]
VENDOR_README = "crates/encoders-sys/vendor/README-VENDOR.md"
VENDOR_HISTORY = {"Object hash history", "Retired patch files", "BC7 patch history", "BC6H patch history",
                  "rgbcx patch history"}
PERMALINK = re.compile(r"/(?:blob|tree)/[0-9a-f]{40}/")
SAYS_RETIRED = re.compile(r"\b(?:removed|refused|retired|rejected|fails|no longer)\b|\bsince [A-Z]{2}\d*\b", re.I)
NEAR = 80  # characters either side of a retired name in which the "removed" wording must stand
HEADING = re.compile(r"^(#{1,6}) +(.*?)\s*$")


def read_retired(path):
    """([name], [(file, fragment, reason)]) from tools/retired-names.txt; ([], []) when the file is missing."""
    if not path.exists():
        return [], []
    names, allow = [], []
    for line in read(path)[1].split("\n"):
        if line.startswith("@allow "):
            f, rest = line[len("@allow "):].split(" | ", 1)  # the fragment may hold " | " (a table row); the reason is after the last one
            frag, why = rest.rsplit(" | ", 1)
            f, frag, why = f.strip(), frag.strip(), why.strip()
            allow.append((f, frag, why))
        elif line.strip() and not line.startswith("#"):
            names.append(line.split("#")[0].strip())
    return names, allow


def retired_hits(rel, text, names, allow, used):
    """[(line number, name)] for live uses of a retired name in one doc; see the "retired" rule in the docstring.
    `used` collects the indexes of the allow entries that matched a line."""
    hits, stack, in_code = [], [], False
    for n, line in enumerate(text.split("\n"), 1):
        if line.startswith("```"):
            in_code = not in_code
        m = None if in_code else HEADING.match(line)
        if m:
            level = len(m.group(1))
            stack = [h for h in stack if h[0] < level] + [(level, m.group(2))]
        found = [x for x in names if x in line]
        if not found:
            continue
        if rel == VENDOR_README and any(h[1] in VENDOR_HISTORY for h in stack):
            continue
        allowed = [i for i, (f, frag, _) in enumerate(allow) if f == rel and frag in line]
        if allowed:
            used.update(allowed)
            continue
        if PERMALINK.search(line):
            continue
        # The wording must stand next to the name: a "no longer" three sentences away says nothing about it.
        for x in found:
            near = [line[max(0, i - NEAR):i + len(x) + NEAR] for i in (m.start() for m in re.finditer(re.escape(x), line))]
            if not all(SAYS_RETIRED.search(w) for w in near):
                hits.append((n, x))
    return hits


def read(path):
    raw = path.read_bytes()
    return raw, raw.decode("utf-8-sig").replace("\r\n", "\n")


def lint(root):
    """([failure], [warning]) as strings; root is the repo root."""
    fails, warns = [], []
    root = pathlib.Path(root)

    def rel(p):
        return p.relative_to(root).as_posix()

    wiki = sorted((root / "docs/wiki").glob("*.md"))
    prose = [p for p in [root / "README.md", root / "docs/gui.md"] if p.exists()] + wiki

    for p in prose:
        raw, text = read(p)
        for n, line in enumerate(text.split("\n"), 1):
            for rx, word in HISTORY:
                if rx.search(line):
                    fails.append(f"{rel(p)}:{n}: history: \"{word}\" is history, and docs describe the current state "
                                 f"only. Say what the feature is, and put what changed in CHANGELOG.md "
                                 f"(docs/DOCUMENTATION.md section 1).")
            if EMPTY_ALT.search(line):
                fails.append(f"{rel(p)}:{n}: alt-text: an image has empty alt text. Write what the image shows "
                             f"(docs/DOCUMENTATION.md section 5).")
        if raw.startswith(b"\xef\xbb\xbf"):
            fails.append(f"{rel(p)}:1: bom: the file starts with a byte-order mark. Save it as UTF-8 without BOM.")

    for p in wiki:
        raw, text = read(p)
        lines = text.split("\n")
        for n, line in enumerate(lines, 1):
            if ABOVE.search(line):
                fails.append(f"{rel(p)}:{n}: as-above: \"as above\" and \"as below\" lean on the reader's memory. "
                             f"Name the thing it points at, or link to its section.")
        marks = [n for n, line in enumerate(lines, 1) if CALLOUT.match(line)]
        if len(marks) > 2:
            fails.append(f"{rel(p)}:{marks[2]}: callout: {len(marks)} IMPORTANT lines (lines "
                         f"{', '.join(map(str, marks))}); a page keeps at most two, for what silently breaks a game "
                         f"or a load order. Make the others plain text.")
        if p.name.startswith("_"):
            continue
        run, start = 0, 0
        for n, line in enumerate(lines, 1):
            if BULLET.match(line):
                if run == 0:
                    start = n
                run += 1
            elif line.strip() and not line.startswith((" ", "\t")):
                if run >= BULLET_RUN:
                    warns.append(f"{rel(p)}:{start}: warning: {run} top-level bullets in a row; past five, split them "
                                 f"under sub-headings by job (modder-voice).")
                run = 0
        if run >= BULLET_RUN:
            warns.append(f"{rel(p)}:{start}: warning: {run} top-level bullets in a row; past five, split them under "
                         f"sub-headings by job (modder-voice).")
        size = len(text.encode("utf-8"))
        words = len(text.split())
        if p.name in NO_LIMIT_PAGES:
            pass
        elif p.name in TABLE_PAGES:
            if size > TABLE_BYTES * SLACK:
                fails.append(f"{rel(p)}:1: budget: {size} bytes; a lookup-table page holds at most about 30 KB "
                             f"({int(TABLE_BYTES * SLACK)} bytes). Compact it.")
        else:
            if size > GENERAL_BYTES * SLACK or words > GENERAL_WORDS * SLACK:
                fails.append(f"{rel(p)}:1: budget: {size} bytes and {words} words; a page holds at most about 20 KB "
                             f"and 3,300 words ({int(GENERAL_BYTES * SLACK)} bytes, {int(GENERAL_WORDS * SLACK)} "
                             f"words). Compact it.")
            elif size > WARN_BYTES * SLACK or words > WARN_WORDS * SLACK:
                warns.append(f"{rel(p)}:1: warning: {size} bytes and {words} words; past about 15 KB and 2,500 words "
                             f"({int(WARN_BYTES * SLACK)} bytes, {int(WARN_WORDS * SLACK)} words) a page is near its "
                             f"limit. Compact it.")
        if size < MIN_BYTES / SLACK:
            fails.append(f"{rel(p)}:1: budget: {size} bytes; a page under about 2 KB merges into its parent.")

    sidebar = root / "docs/wiki/_Sidebar.md"
    linked = read(sidebar)[1] if sidebar.exists() else ""
    for p in wiki:
        if not p.name.startswith("_") and f"({p.name}" not in linked:
            fails.append(f"docs/wiki/_Sidebar.md:1: sidebar: {p.name} is not linked from _Sidebar.md. Add it in the "
                         f"commit that adds the page.")

    changelog = root / "CHANGELOG.md"
    if changelog.exists():
        version, seen, in_code = None, [], False

        def check():
            if version is None or version == "Unreleased" or version in CHANGELOG_ALLOW or not seen:
                return
            names = [h for _, h in seen]
            order = [HEADINGS.index(h) for h in names if h in HEADINGS]
            if len(order) != len(names) or order != sorted(set(order)) or names[0] != "Main":
                fails.append(f"CHANGELOG.md:{seen[0][0]}: changelog: the ### headings of {version} are "
                             f"{', '.join(names)}; a released section uses Main first, then Engine, GUI, CLI, "
                             f"Common, in that order, an empty one left out (docs/DOCUMENTATION.md section 6).")

        for n, line in enumerate(read(changelog)[1].split("\n"), 1):
            if line.startswith("```"):
                in_code = not in_code
            if in_code:
                continue
            if line.startswith("## "):
                check()
                version, seen = line[3:].split()[0] if line[3:].split() else "", []
            elif line.startswith("### ") and version is not None:
                seen.append((n, line[4:].strip()))
        check()

    notes = root / "RELEASE-NOTES.md"
    if notes.exists():
        raw, text = read(notes)
        lines = text.rstrip("\n").split("\n")

        def bad(n, what):
            fails.append(f"RELEASE-NOTES.md:{n}: release-notes: {what} (docs/DOCUMENTATION.md section 6).")

        if raw.startswith(b"\xef\xbb\xbf"):
            bad(1, "the file starts with a byte-order mark. Save it as UTF-8 without BOM")
        prose, in_code = [], False
        for n, line in enumerate(lines, 1):
            if line.startswith("```"):
                in_code = not in_code
            elif not in_code:
                prose.append((n, line))
        heads = [n for n, line in prose if line.startswith("## ")]
        if heads != [1] or not RELEASE_HEAD.match(lines[0]):
            bad(heads[0] if heads else 1, "the file holds one version: its first line, and its only \"## \" line, "
                                          "is \"## Unreleased\" or \"## <version>\"")
        bullets = sum(1 for _, line in prose if BULLET.match(line))
        if not 1 <= bullets <= RELEASE_BULLETS:
            bad(1, f"{bullets} top-level bullets; release notes have one to {RELEASE_BULLETS}")
        if lines[-1] != RELEASE_LINK:
            bad(len(lines), f"the last line links the full changelog, exactly \"{RELEASE_LINK}\"")
    names, allow = read_retired(root / "tools/retired-names.txt")
    used = set()
    if names:
        docs = [root / f for f in RETIRED_FILES] + [q for g in RETIRED_GLOBS for q in sorted(root.glob(g))]
        for p in docs:
            if p.exists():
                for n, name in retired_hits(rel(p), read(p)[1], names, allow, used):
                    fails.append(f"{rel(p)}:{n}: retired: \"{name}\" is retired (tools/retired-names.txt says why); "
                                 f"name the current thing, or say the old one is gone, or add an @allow line to "
                                 f"tools/retired-names.txt on purpose.")
        fails += [f"tools/retired-names.txt: retired: the @allow entry for {f} \"{frag}\" matches no line; delete it."
                  for i, (f, frag, _) in enumerate(allow) if i not in used]
    return fails, warns, len(wiki)


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--root", default=".")
    a = ap.parse_args()
    fails, warns, pages = lint(a.root)
    if pages == 0:
        print(f"no wiki pages under {pathlib.Path(a.root).resolve()}: run from the repo root or pass --root",
              file=sys.stderr)
        return 2
    for w in warns:
        print(w)
    for f in fails:
        print(f)
    print(f"doc-lint: {pages} wiki pages, {len(fails)} failures, {len(warns)} warnings")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
