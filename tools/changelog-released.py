"""Fails when CHANGELOG.md has more entries for a released version than its tag had.

A merge can put an entry for `## Unreleased` into the section of the version that was just released, without a conflict.
Rewording or removing an old entry is fine. Looks at the newest three released versions; one without a tag is skipped.
A tag that isn't here is fetched from origin (CI checks out one commit without tags).

  py -3.13 -I tools/changelog-released.py [--root .]
  py -3.13 -I tools/changelog-released.py --self-test
"""
import argparse
import re
import subprocess
import sys
from collections import Counter

NEWEST = 3


def sections(text):
    out, name = {}, None
    for line in text.splitlines():
        if line.startswith("## "):
            name = line[3:].strip()
            out.setdefault(name, [])
        elif name and re.match(r"\s*- ", line):
            out[name].append(line.strip())
    return out


def surplus(now, tagged):
    """The entries `now` that the tag lacks (a second copy too), when there are more of them than it had."""
    return list((Counter(now) - Counter(tagged)).elements()) if len(now) > len(tagged) else []


def git(root, *args):
    r = subprocess.run(["git", "-C", root, *args], capture_output=True)
    if r.returncode:
        sys.exit(f"changelog-released: git {' '.join(args)}: {r.stderr.decode('utf-8', 'replace').strip()}")
    return r.stdout.decode("utf-8")


def self_test():
    tagged = sections("## 1.0.0\n- a\n- b\n")["1.0.0"]
    now = sections("## Unreleased\n- c\n\n## 1.0.0\n\n### GUI\n- a\n  - new\n- b\n")
    assert now["Unreleased"] == ["- c"] and surplus(now["1.0.0"], tagged) == ["- new"]
    twice = sections("## 1.0.0\n- c\n\n## 1.0.0\n- a\n- b\n- a\n")["1.0.0"]
    assert surplus(twice, tagged) == ["- c", "- a"]
    assert surplus(["- a", "- b, reworded"], tagged) == [] and surplus(["- a"], tagged) == []
    print("changelog-released self-test: ok")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=".")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    here = set(git(a.root, "tag", "--list", "v*").split())
    there = set()
    with open(f"{a.root}/CHANGELOG.md", encoding="utf-8") as f:
        now = sections(f.read())
    checked, failed = [], False
    for version in [v for v in now if re.match(r"\d+\.\d+\.\d+", v)]:
        tag = f"v{version}"
        if tag not in here:
            there = there or {x.rsplit("/", 1)[1] for x in git(a.root, "ls-remote", "--tags", "origin", "v*").split("\n") if x}
            if tag not in there:
                continue
            # --depth in a full clone would cut its history.
            depth = ["--depth=1"] if git(a.root, "rev-parse", "--is-shallow-repository").strip() == "true" else []
            git(a.root, "fetch", "-q", *depth, "origin", f"refs/tags/{tag}:refs/tags/{tag}")
        for entry in surplus(now[version], sections(git(a.root, "show", f"{tag}:CHANGELOG.md")).get(version, [])):
            failed = True
            print(f"CHANGELOG.md: {version} is released, and it has more entries than its tag. New or reworded; a new one goes to ## Unreleased: {entry[:120]}")
        checked.append(version)
        if len(checked) == NEWEST:
            break
    print(f"changelog-released: {', '.join(checked) or 'no released version'} checked")
    return 1 if failed or not checked else 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
