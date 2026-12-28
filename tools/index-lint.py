"""Index lint: every `shortcut:` comment has a row in .claude/shortcut.md, and every backlog row has its own number.

  py -3.13 -I tools/index-lint.py [--root .] [--fix]
      Prints one line per failure and exits 1. --fix first drops the rows of comments that are gone and adds a row
      with empty cells for each comment without one; fill the cells, then run it again. It changes nothing while git
      fails, two comments are the same, or the table can't be read.
  py -3.13 -I tools/index-lint.py --self-test

Shortcuts: `shortcut:` (or the older `ponytail:`) in a comment of a tracked file (not .md or .tsv). A row's key is made
from the file and the comment's whole text, so moving a comment keeps its row and rewording it asks for a new one.
Not seen: a marker on its own line in a block comment without a leading `*`; and that a backlog row kept its number,
which the reviewer checks.
Backlog: each row of .claude/backlog.md starts with `bug-<number>`, the numbers falling from the newest row down.
"""
import argparse
import hashlib
import io
import pathlib
import re
import subprocess
import sys
import tokenize

INDEX, BACKLOG = ".claude/shortcut.md", ".claude/backlog.md"
SKIP = re.compile(r"\.(md|tsv)$|^tools/index-lint\.py$")
MARK = r"(?<![`'\"\w])(?:shortcut|ponytail):\s*"
START = re.compile(r"(?:(?<![\w:/#\"'`$&])(//[/!]?|#|/\*+!?|<!--)((?:(?!\*/).)*?)|^\s*(\*)\s+)" + MARK + r"(.*)")
HEAD = "| Key | File | Limit | Why that is fine for now | Upgrade when |"
RULE = "|---|---|---|---|---|"


class Unreadable(Exception):
    pass


def comment_lines(name, text):
    """The file's lines; of a Python file its comments only, so a docstring is no comment."""
    lines = text.splitlines()
    if name.endswith(".py"):
        only = [""] * len(lines)
        for t in tokenize.generate_tokens(io.StringIO(text).readline):
            if t.type == tokenize.COMMENT:
                only[t.start[0] - 1] = t.string
        return only
    return lines


def comments_of(name, text):
    """[(line, text)] of the shortcut comments of one file."""
    out, lines = [], comment_lines(name, text)
    for i, line in enumerate(lines):
        m = START.search(line)
        if not m:
            continue
        leader, words = m[1] or "*", [m[4]]
        block = {"<": "-->", "/": "*/", "*": "*/"}[leader[0]] if leader[0] in "<*" or leader.startswith("/*") else None
        for after in lines[i + 1 :]:
            if block and block in words[-1]:
                break
            rest = after.strip()
            if re.search(MARK, after):
                break
            if block:
                words.append(rest.lstrip("*").strip() if not rest.startswith("*/") else "*/")
                continue
            # `//` ends before `///` and `//!`.
            if not re.match(re.escape(leader) + r"(?![/!#])", rest) or rest == leader:
                break
            words.append(rest[len(leader) :])
        joined = " ".join(" ".join(words).split())
        out.append((i + 1, (joined.split(block)[0] if block else joined).strip()))
    return out


def key_of(name, text):
    return hashlib.sha256(f"{name}\n{text}".encode()).hexdigest()[:8]


def comments(root):
    """({key: (file, line, text)}, the failures) of every shortcut comment."""
    got = subprocess.run(["git", "-C", str(root), "grep", "-lE", "(shortcut|ponytail):"], capture_output=True, text=True, encoding="utf-8")
    names = [n for n in got.stdout.split("\n") if n and not SKIP.search(n)]
    if got.returncode != 0 or got.stderr.strip() or not names:
        raise Unreadable(f"git grep found no shortcut comment (exit {got.returncode}): {got.stderr.strip()}")
    out, fails = {}, []
    for name in names:
        for line, text in comments_of(name, (root / name).read_text(encoding="utf-8", errors="replace")):
            key = key_of(name, text)
            if key in out:
                fails.append(f"{name}:{line}: the same shortcut text as line {out[key][1]}; say what differs")
            out.setdefault(key, (name, line, text))
    if not out:
        raise Unreadable("no shortcut comment in the files git grep named")
    return out, fails


def index_rows(text):
    """(the page above the table, {key: its cells}, the failures)."""
    if text.count(HEAD + "\n" + RULE + "\n") != 1 or text.count("| Key |") != 1:
        raise Unreadable(f"{INDEX}: needs one table that starts with: {HEAD}")
    top, body = text.split(HEAD + "\n" + RULE + "\n")
    out, fails = {}, []
    for line in filter(str.strip, body.split("\n")):
        cells = [c.strip() for c in line.strip().split("|")]
        if "\\|" in line or len(cells) != 7 or cells[0] or cells[6] or not re.fullmatch("[0-9a-f]{8}", cells[1]):
            fails.append(f"{INDEX}: not a row of five cells (no | in the text): {line[:80]}")
        elif cells[1] in out:
            fails.append(f"{INDEX}: {cells[1]} has two rows")
        else:
            out[cells[1]] = cells[1:6]
    return top, out, fails


def backlog_fails(text):
    """(the number of rows, the failures)."""
    last, highest, count, fails, table = None, 0, 0, [], False
    for n, line in enumerate(text.split("\n"), 1):
        if not table:
            table = line.replace(" ", "").startswith("|---")
            continue
        if not line.strip():
            continue
        count += 1
        m = re.match(r"\| bug-([1-9][0-9]*) \|", line)
        if not m:
            fails.append(f"{BACKLOG}:{n}: row without a bug-<number>: {line[:80]}")
        elif last is not None and int(m[1]) >= last:
            fails.append(f"{BACKLOG}:{n}: bug-{m[1]} stands below bug-{last}: numbers fall from the newest row down, none twice")
        if m:
            last = int(m[1])
            highest = max(highest, last)
    following = re.search(r"^- Next number: bug-([1-9]\d*)$", text, re.M)
    if not following or int(following[1]) <= highest:
        fails.append(f"{BACKLOG}: 'Next number' is missing or not above every row's number")
    return count, fails


def check(root, fix):
    read = lambda name: (root / name).read_text(encoding="utf-8")
    found, fails = comments(root)
    top, have, bad = index_rows(read(INDEX))
    fails += bad
    if fix and not fails:
        have = {k: have.get(k, [k, found[k][0], "", "", ""]) for k in sorted(found, key=lambda k: found[k][:2])}
        body = "".join(f"| {' | '.join(cells)} |\n" for cells in have.values())
        (root / INDEX).write_text(top + HEAD + "\n" + RULE + "\n" + body, encoding="utf-8", newline="\n")
    for key, (name, line, text) in found.items():
        if key not in have:
            fails.append(f"{name}:{line}: shortcut without a row in {INDEX} (key {key}): {text[:80]}")
        elif "" in have[key] or have[key][1] != name:
            fails.append(f"{INDEX}: {key} ({name}:{line}): needs that file name and five filled cells")
    fails += [f"{INDEX}: {k}: its comment is gone or was reworded; run --fix" for k in have if k not in found]
    count, bad = backlog_fails(read(BACKLOG))
    return len(found), count, fails + bad


def self_test():
    texts = lambda name, src: [t for _, t in comments_of(name, src)]
    assert texts("a.rs", "let x = 0;// shortcut: one\n// two\n/// doc\n") == ["one two"]
    assert texts("a.rs", "/*\n * shortcut: one\n * two\n */\nfn f() {}\n") == ["one two"]
    assert texts("a.rs", "/* shortcut: one\n   two */\nfn f() {}\n") == ["one two"]
    assert texts("a.rs", "// `shortcut: no`\nlet s = \"shortcut: no\";\n") == []
    assert texts("a.py", '"""\n# shortcut: no\n"""\nx = 1  # shortcut: yes\n') == ["yes"]
    assert texts("a.rs", "// shortcut: one\n// shortcut: two\n") == ["one", "two"]
    assert texts("a.rs", "let y = x\n    * 2; // shortcut: one\nf(y);\n") == ["one"]
    assert texts("a.rs", "/* a */ // shortcut: one\nf(y);\n") == ["one"]
    page = lambda *rows: "top\n" + HEAD + "\n" + RULE + "\n" + "".join(r + "\n" for r in rows)
    row = "| 0123abcd | f | a | b | c |"
    assert index_rows(page(row)) == ("top\n", {"0123abcd": ["0123abcd", "f", "a", "b", "c"]}, [])
    assert index_rows(page("|  0123abcd | f | a | b | c |"))[2] == []
    for broken in ([row, row], ["| 0123abcd | f | a|x | b | c |"], ["| 0123abcd | f \\| a | b | c |"], ["| 0123abcd | f | a | b |"], ["0123abcd"]):
        assert index_rows(page(*broken))[2], broken
    for text in (page(row).replace("when", "if"), page(row) + page(row)):
        try:
            index_rows(text)
        except Unreadable:
            continue
        raise AssertionError(text)
    backlog = lambda following, *rows: f"- Next number: bug-{following}\n| Nr | a |\n|---|---|\n" + "".join(f"{r}\n" for r in rows)
    assert backlog_fails(backlog(4, "| bug-3 | x |", "| bug-1 | y |")) == (2, [])
    for text in (backlog(4, "|unkeyed|", "| bug-1 | y |"), backlog(4, "bug-3 | x |", "| bug-1 | y |"), backlog(4, "| bug-1 | x |", "| bug-3 | y |"),
                 backlog(4, "| bug-3 | x |", "| bug-3 | y |"), backlog(4, "| bug-03 | x |"), backlog(3, "| bug-3 | x |")):
        assert backlog_fails(text)[1], text
    try:
        comments(pathlib.Path("no-such-folder"))
    except Unreadable:
        return print("index-lint self-test: ok")
    raise AssertionError("a failed git search was read as an empty one")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=".")
    ap.add_argument("--fix", action="store_true")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    try:
        shortcuts, count, fails = check(pathlib.Path(a.root), a.fix)
    except Unreadable as e:
        print(f"index-lint: {e}; nothing was changed")
        return 1
    print("\n".join(fails) + ("\n" if fails else "") + f"index-lint: {shortcuts} shortcuts, {count} backlog rows, {len(fails)} failures")
    return 1 if fails or not count else 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
