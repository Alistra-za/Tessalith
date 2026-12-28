"""Index lint: every `shortcut:` comment has a row in .claude/shortcut.md, and every backlog row has its own number.

  py -3.13 -I tools/index-lint.py [--root .] [--fix]
      Prints one line per failure and exits 1. --fix first drops the rows of comments that are gone and adds a row
      with empty cells for each comment without one; fill the cells, then run it again.

Shortcuts: a comment that starts a sentence with `shortcut:` in a tracked source file (not in .md files). A row's key is made from the file and the comment's whole text, so moving a comment keeps its row and
rewording it asks for a new one. Every cell of a row is filled.
Backlog: each row of .claude/backlog.md starts with `bug-<number>`, no number twice.
"""
import argparse
import hashlib
import pathlib
import re
import subprocess
import sys

INDEX, BACKLOG = ".claude/shortcut.md", ".claude/backlog.md"
SKIP = re.compile(r"\.(md|tsv)$|^tools/index-lint\.py$")
START = re.compile(r"(?:^|\s)(//[/!]?|#|/\*|<!--)(.*?)(?<![`'\"\w])(?:shortcut|ponytail):\s*(.*)")
HEAD = "| Key | File | Limit | Why that is fine for now | Upgrade when |"


def comments(root):
    """{key: (file, line, text)} of every shortcut comment."""
    names = subprocess.run(["git", "-C", str(root), "grep", "-lE", "(shortcut|ponytail):"], capture_output=True, text=True, encoding="utf-8").stdout.split("\n")
    out = {}
    for name in filter(None, names):
        if SKIP.search(name):
            continue
        lines = (root / name).read_text(encoding="utf-8", errors="replace").splitlines()
        for i, line in enumerate(lines):
            m = START.search(line)
            if not m:
                continue
            leader, text = m[1], [m[3]]
            for after in lines[i + 1 :]:
                rest = after.strip()
                if not rest.startswith(leader) or START.search(after) or rest == leader:
                    break
                text.append(rest[len(leader) :].strip())
            text = " ".join(" ".join(text).split()).removesuffix("*/").removesuffix("-->").strip()
            key = hashlib.sha256(f"{name}\n{text}".encode()).hexdigest()[:8]
            out[key] = (name, i + 1, text)
    return out


def rows(text):
    return {m[1]: m[0] for m in re.finditer(r"^\| ([0-9a-f]{8}) \|.*$", text, re.M)}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=".")
    ap.add_argument("--fix", action="store_true")
    a = ap.parse_args()
    root, fails = pathlib.Path(a.root), []
    found, path = comments(root), root / INDEX
    have = rows(path.read_text(encoding="utf-8"))
    if a.fix:
        for key, (name, _, _) in found.items():
            have.setdefault(key, f"| {key} | {name} |  |  |  |")
        have = {k: r for k, r in have.items() if k in found}
        top = path.read_text(encoding="utf-8").split(HEAD)[0]
        body = sorted(have.items(), key=lambda kv: found[kv[0]][:2])
        path.write_text(top + HEAD + "\n|---|---|---|---|---|\n" + "".join(r + "\n" for _, r in body), encoding="utf-8", newline="\n")
    for key, (name, line, text) in found.items():
        if key not in have:
            fails.append(f"{name}:{line}: shortcut without a row in {INDEX} (key {key}): {text[:80]}")
        elif "" in (cells := [c.strip() for c in have[key].strip("|").split(" | ")]) or len(cells) != 5:
            fails.append(f"{INDEX}: {key} ({name}:{line}): five filled cells, no | in the text")
    fails += [f"{INDEX}: {k}: its comment is gone or was reworded; run --fix" for k in have if k not in found]
    seen = set()
    for n, line in enumerate((root / BACKLOG).read_text(encoding="utf-8").splitlines(), 1):
        if not line.startswith("| ") or line.startswith("| Nr |"):
            continue
        m = re.match(r"\| (bug-\d+) \|", line)
        if not m or m[1] in seen:
            fails.append(f"{BACKLOG}:{n}: {'number used twice' if m else 'row without a bug-<number>'}: {line[:80]}")
        else:
            seen.add(m[1])
    following = re.search(r"^- Next number: bug-(\d+)$", (root / BACKLOG).read_text(encoding="utf-8"), re.M)
    if not following or any(int(s[4:]) >= int(following[1]) for s in seen):
        fails.append(f"{BACKLOG}: 'Next number' is missing or not above every row's number")
    print("\n".join(fails) + ("\n" if fails else "") + f"index-lint: {len(found)} shortcuts, {len(seen)} backlog rows, {len(fails)} failures")
    return 1 if fails or not found or not seen else 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
