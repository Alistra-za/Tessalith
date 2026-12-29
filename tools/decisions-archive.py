"""decisions-archive.py: moves superseded rulings from .claude/DECISIONS.md verbatim (docs/DOCUMENTATION.md §7).

  py -3.13 -I tools\\decisions-archive.py --table <tsv> --apply [--root <repo>]
  py -3.13 -I tools\\decisions-archive.py --check --base <git-ref> [--table <tsv>] [--root <repo>]
  py -3.13 -I tools\\decisions-archive.py --comments-only --base <git-ref> [--exclude <path>...] [--root <repo>]
  py -3.13 -I tools\\decisions-archive.py --self-test
"""
import argparse, contextlib, csv, io, os, pathlib, re, subprocess, sys, tempfile

DEC = ".claude/DECISIONS.md"
ARC = ".claude/DECISIONS-ARCHIVE.md"
FROZEN = ".claude/DECISIONS-1.x.md"  # 1.x, frozen at 2.0: live part, then 1.x archive under FROZEN_ARCHIVED
FROZEN_ARCHIVED = "# Archived"
DEC_BEFORE_MOVE = "docs/" + "DECISIONS.md"  # where a --base before the move into .claude/ holds it
DEFAULT_DATE = "2026-10-31"  # a row with no date column is archived under this date
RESEARCH = "docs/research"  # a `research` row is moved by hand into its format's page there (DOCUMENTATION.md)


MOVED = ("archive-item", "archive-note")
# Marks, inside an archive block, a note's live title that differs from the archive's heading for its letter.
OLD_HEADING = "Heading: "
BULLET = re.compile(r"\s*(?:[-*+]|\d+\.)\s")


class LookupError2(Exception):
    pass


def indent(l):
    return len(l) - len(l.lstrip())


def is_section(row):
    return "¶" not in row["id"] and not re.fullmatch(r"[A-Z]{1,2}\d{1,3}[a-z]?|[A-Z]{1,2}-[A-Za-z0-9-]+", row["id"])


def heading_re(name):
    """`## Note XX …` for a note letter, `## <name>` exactly for a section heading."""
    if re.fullmatch(r"[A-Z]{1,2}\??", name):
        return re.compile(rf"^## Note {re.escape(name)}(?=\s|$)")
    return re.compile(rf"^## {re.escape(name)}\s*$")


def heading_name(line):
    """The note letter of a `## Note XX …` heading, whatever its title; else the heading's text."""
    m = re.match(r"## Note ([A-Z]{1,2}\??)(?=\s|$)", line)
    return m.group(1) if m else line[3:]


def section_range(lines, name):
    """(heading index, end) of the one `## ` section `name` names, or None."""
    hr = heading_re(name)
    hits = [i for i, l in enumerate(lines) if hr.match(l)]
    if len(hits) > 1:
        raise LookupError2(f"heading {name!r} appears {len(hits)} times")
    if not hits:
        return None
    j = hits[0] + 1
    while j < len(lines) and not lines[j].startswith("## "):
        j += 1
    return hits[0], j


def item_end(lines, i):
    """An item is its header plus every following line until a line at the same or lower indent that
    starts a bullet, a `## ` heading, or a blank line followed by an unindented line."""
    ind, j = indent(lines[i]), i + 1
    while j < len(lines):
        l = lines[j]
        if l.startswith("## "):
            break
        if not l.strip():
            if j + 1 >= len(lines) or (lines[j + 1].strip() and indent(lines[j + 1]) == 0):
                break
        elif indent(l) <= ind and BULLET.match(l):
            break
        j += 1
    while j > i + 1 and not lines[j - 1].strip():
        j -= 1
    return j


def find_span(lines, row):
    """[a, b) of the row's text in `lines`, or None when it is not there; LookupError2 when ambiguous."""
    rid = row["id"]
    if is_section(row):
        return section_range(lines, rid)
    note, _, prefix = rid.partition("¶")
    if not prefix:
        note = row["note"]
    rng = section_range(lines, note)
    if rng is None:
        return None
    h, e = rng
    if prefix:
        hits = [i for i in range(h + 1, e) if lines[i].strip().startswith(prefix)]
    else:
        pat = re.compile(rf"^\s*- (?:\*\*{re.escape(rid)}(?![0-9A-Za-z-])|{re.escape(rid)}\.)")
        hits = [i for i in range(h + 1, e) if pat.match(lines[i])]
    if len(hits) > 1:
        raise LookupError2(f"{rid}: {len(hits)} matches under {lines[h]!r}")
    if not hits:
        return None
    i = hits[0]
    if prefix:
        j = i + 1
        while j < e and lines[j].strip() and indent(lines[j]) > indent(lines[i]):
            j += 1
        return i, j
    return i, item_end(lines, i)


def archived_line(row):
    sup = " and ".join(f"Note {s.strip()}" for s in row.get("superseder", "").split(",") if s.strip())
    date = row.get("date") or DEFAULT_DATE
    if row["class"] == "partial":
        return f"ARCHIVED (wording before the edit; superseded in part by {sup}, {date})"
    if not sup:
        return f"ARCHIVED (process record, no live ruling, {date})"
    return f"ARCHIVED (superseded by {sup}, {date})"


def read_doc(p):
    if not p.exists():
        return [], "\n"
    raw = p.read_bytes().decode("utf-8")
    return raw.replace("\r\n", "\n").split("\n"), ("\r\n" if "\r\n" in raw else "\n")


def write_doc(p, lines, nl):
    p.parent.mkdir(parents=True, exist_ok=True)
    data = "\n".join(lines).replace("\n", nl).encode("utf-8")
    if not p.exists() or p.read_bytes() != data:
        # A name of its own: a fixed one could be somebody's file.
        fd, name = tempfile.mkstemp(prefix=p.name + ".", dir=p.parent)
        os.close(fd)
        staged = pathlib.Path(name)
        try:
            staged.write_bytes(data)
            os.replace(staged, p)
        finally:
            staged.unlink(missing_ok=True)


ARC_HEAD = ["# DECISIONS archive", "",
            "Rulings here are **not in force**. They moved verbatim from DECISIONS.md under their original IDs "
            "(docs/DOCUMENTATION.md §7). Never cite one as a reason for current behaviour.", ""]


def add_block(doc, heading, block):
    """Append `block` (lines) under `heading` in doc (lines), adding the heading at the end when it is new."""
    rng = section_range(doc, heading_name(heading)) if heading.startswith("## ") else None
    if rng is None:
        if doc and doc[-1].strip():
            doc.append("")
        doc.extend([heading, "", *block, ""])
        return
    _, e = rng
    k = e
    while k > 0 and not doc[k - 1].strip():
        k -= 1
    doc[k:k] = ["", *block]


def contains(doc, block):
    n = len(block)
    return any(doc[i:i + n] == block for i in range(len(doc) - n + 1))


def frozen_parts(lines):
    """(live part, archived part) of DECISIONS-1.x.md; headings repeat between the parts, never inside one."""
    k = lines.index(FROZEN_ARCHIVED) if FROZEN_ARCHIVED in lines else len(lines)
    return lines[:k], lines[k:]


def apply(root, rows):
    root = pathlib.Path(root)
    live, nl = read_doc(root / DEC)
    arc, anl = read_doc(root / ARC)
    if not arc or arc == [""]:
        arc, anl = list(ARC_HEAD), nl
    # A row archived before 2.0 is done: its old wording sits under `# Archived` in the 1.x file.
    done = [arc, frozen_parts(read_doc(root / FROZEN)[0])[1]]
    moved_sections = {r["id"] for r in rows if r["class"] in ("research", "archive-note") and is_section(r)}
    found = []
    for r in rows:
        if r["class"] not in ("archive-item", "archive-note", "partial", "research"):
            continue
        if r["class"] == "partial" and is_section(r):  # a partial row edits an item or a paragraph, never a whole section
            raise LookupError2(f"{r['id']}: a partial row names an item or a paragraph, not a section")
        if r["class"] == "partial" and not r.get("superseder", "").replace(",", "").strip():
            raise LookupError2(f"{r['id']}: a partial row needs a superseder")
        if "¶" in r["id"] and r["id"].split("¶")[0] in moved_sections:
            raise LookupError2(f"{r['id']}: its section is moved whole ({r['id'].split('¶')[0]})")
        sp = find_span(live, r)
        if sp is None:
            if r["class"] != "research" and not any(archived_already(d, r) for d in done):
                raise LookupError2(f"{r['id']}: not found in DECISIONS.md and not archived")
            if r["class"] != "research":
                print(f"skipped {r['id']}: not in DECISIONS.md, already archived", file=sys.stderr)
            continue
        if r["class"] == "research":
            raise LookupError2(f"{r['id']}: a research row is moved by hand into its format's page under {RESEARCH}")
        found.append((sp, r))
    found.sort(key=lambda x: x[0][0])
    for (a, b), (c, d) in zip([f[0] for f in found], [f[0] for f in found][1:]):
        if c < b:
            raise LookupError2(f"overlapping spans at lines {a + 1} and {c + 1}")
    for (a, b), r in found:
        if is_section(r):  # archive-note: heading, ARCHIVED line, body
            body = live[a + 1:b]
            while body and not body[0].strip():
                body.pop(0)
            while body and not body[-1].strip():
                body.pop()
            rng = section_range(arc, heading_name(live[a]))
            title = [] if rng is None or arc[rng[0]] == live[a] else [OLD_HEADING + live[a][3:]]
            add_block(arc, live[a], [archived_line(r), *title, *body])
            continue
        heading = live[next(i for i in range(a, -1, -1) if live[i].startswith("## "))]
        block = [archived_line(r), *live[a:b]]
        # A partial row whose own entry (same superseders and date) is already archived was applied before; its live
        # text has been edited since, and archiving it again would file the current wording as "before the edit"
        # (T8-a). An ID archived earlier under another superseder gets a further entry. A whole move archives what is live now.
        if r["class"] == "partial" and any(partial_done(d, r) for d in done):
            print(f"skipped {r['id']}: its entry for this row is already archived", file=sys.stderr)
            continue
        if not contains(arc, live[a:b]):
            add_block(arc, heading, block)
    for (a, b), r in sorted(found, key=lambda x: -x[0][0]):
        if r["class"] != "partial":
            del live[a:b]
    # The archive first: a failure between the two leaves the text in both files, never in neither.
    write_doc(root / ARC, arc, anl)
    write_doc(root / DEC, live, nl)


def archived_already(arc, r):
    try:
        if is_section(r):
            return section_range(arc, r["id"]) is not None
        return find_span(arc, r) is not None
    except LookupError2:  # more than one match: archived (at least once)
        return True


def partial_done(arc, r):
    """True when `arc` holds this partial row's own entry for its ID: an ARCHIVED line naming each superseder and the
    date (one `archived_line(r)` wrote, or a hand-written one), with the ID's text on the next line."""
    sups = [s.strip() for s in r.get("superseder", "").split(",") if s.strip()]
    if not sups:
        return False
    note, _, prefix = r["id"].partition("¶")
    rng = section_range(arc, note if prefix else r["note"])
    if rng is None:
        return False
    head = re.compile(rf"^\s*- (?:\*\*{re.escape(r['id'])}(?![0-9A-Za-z-])|{re.escape(r['id'])}\.)")
    date = r.get("date") or DEFAULT_DATE

    def names_row(line):
        return (line.startswith("ARCHIVED") and date in line
                and all(re.search(rf"Note {re.escape(s)}(?![0-9A-Za-z])", line) for s in sups))

    for i in range(rng[0] + 1, rng[1] - 1):
        if names_row(arc[i]) and (arc[i + 1].strip().startswith(prefix) if prefix else head.match(arc[i + 1])):
            return True
    return False


def deleted_lines(old, new):
    """Lines `git diff -U0` shows as removed from old to new."""
    with tempfile.TemporaryDirectory() as td:
        a, b = pathlib.Path(td, "a"), pathlib.Path(td, "b")
        # A file with no final newline (DECISIONS.md ends that way) would show its last line as changed once a note follows it.
        a.write_text(old.rstrip("\n") + "\n", encoding="utf-8", newline="\n")
        b.write_text(new.rstrip("\n") + "\n", encoding="utf-8", newline="\n")
        out = subprocess.run(["git", "diff", "--no-index", "--unified=0", "--no-color", str(a), str(b)],
                             capture_output=True).stdout.decode("utf-8")
    return [l[1:] for l in out.split("\n") if l.startswith("-") and not l.startswith("---")]


def block_of(lines, heading):
    """The lines under the `## <heading>` line up to the next `## ` line; [] when there is none."""
    if heading not in lines:
        return []
    i = lines.index(heading) + 1
    j = next((k for k in range(i, len(lines)) if lines[k].startswith("## ")), len(lines))
    return lines[i:j]


def index_letters(line):
    """(label, set of note letters) of an Index line `- <label>: A, B, C`, or None."""
    m = re.fullmatch(r"- ([^:]+): ([A-Z][A-Za-z]*(?:, [A-Z][A-Za-z]*)*)", line.strip())
    return (m.group(1), set(m.group(2).split(", "))) if m else None


def check(base_text, live_text, archive_text, research_text, rows, frozen_text=""):
    fails = []
    live = live_text.replace("\r\n", "\n").split("\n")
    arc = archive_text.replace("\r\n", "\n").split("\n")
    frozen = frozen_text.replace("\r\n", "\n").split("\n")
    f_live, f_arc = frozen_parts(frozen)
    for name, doc in (("DECISIONS.md", live), ("DECISIONS-ARCHIVE.md", arc),
                      ("DECISIONS-1.x.md (live part)", f_live), ("DECISIONS-1.x.md (# Archived)", f_arc)):
        seen = {}
        for l in doc:
            if l.startswith("## "):
                seen.setdefault(heading_name(l) if l.startswith("## Note ") else l, []).append(l)
        fails += [f"{name}: heading twice: {h[-1]}" for h in seen.values() if len(h) > 1]
    for r in rows:
        try:
            if r["class"] == "archive-item" and not is_section(r) and find_span(live, r) is not None:
                fails.append(f"DECISIONS.md: archive-item {r['id']} is still live")
            if r["class"] == "archive-note" and section_range(live, r["id"] if is_section(r) else r["note"]) is not None:
                fails.append(f"DECISIONS.md: archive-note {r['id']} is still a heading")
        except LookupError2 as e:
            fails.append(str(e))
    kept = set(arc) | set(frozen) | set(research_text.replace("\r\n", "\n").split("\n"))
    kept |= {"## " + l[len(OLD_HEADING):] for l in arc if l.startswith(OLD_HEADING)}
    base = base_text.replace("\r\n", "\n").split("\n")
    # Two kinds of deleted line are not a lost ruling: an Index line whose live twin (same label) holds every letter
    # it held, and a Digest line (the digest summarises the frozen 1.x record; the 1.x wording is in DECISIONS-1.x.md).
    digest = set(block_of(base, "## Digest"))
    live_index = {x[0]: x[1] for x in map(index_letters, block_of(live, "## Index")) if x}
    for l in deleted_lines("\n".join(base), "\n".join(live)):
        if not l.strip() or l in kept or l in digest:
            continue
        old_index = index_letters(l) if l in block_of(base, "## Index") else None
        if old_index and old_index[1] <= live_index.get(old_index[0], set()):
            continue
        fails.append(f"deleted and not archived: {l[:120]}")
    return fails


# ---------------------------------------------------------------- comments-only

MARK = {".rs": "//", ".js": "//", ".mjs": "//", ".cs": "//", ".cpp": "//", ".h": "//", ".ps1": "#", ".py": "#"}
BLOCK = {".rs": ("/*", "*/"), ".js": ("/*", "*/"), ".mjs": ("/*", "*/"), ".cs": ("/*", "*/"),
         ".cpp": ("/*", "*/"), ".h": ("/*", "*/"), ".ps1": ("<#", "#>"), ".py": ('"""', '"""')}


def code_part(line, ext):
    """Text before the first comment marker outside a string literal (None when there is no marker)."""
    mark = MARK[ext]
    quotes = '"' if ext == ".rs" else "\"'"
    q, i = None, 0
    while i < len(line):
        ch = line[i]
        if q:
            if ch == "\\" and ext != ".ps1":
                i += 2
                continue
            if ch == q:
                q = None
        elif ch in quotes:
            q = ch
        elif line.startswith(mark, i):
            return line[:i]
        i += 1
    return None


def comment_failures(diff_text, exclude=()):
    fails, path, ext, lineno = [], None, None, 0
    hunks = []  # (path, ext, [(sign, lineno, text)])
    for l in diff_text.replace("\r\n", "\n").split("\n"):
        if l.startswith("+++ "):
            p = l[4:]
            path = None if p == "/dev/null" else p[2:] if p.startswith("b/") else p
            if path is None:
                path = pending
            ext = pathlib.PurePosixPath(path).suffix.lower()
        elif l.startswith("--- "):
            p = l[4:]
            pending = p[2:] if p.startswith("a/") else p
        elif l.startswith("@@"):
            m = re.match(r"@@ -(\d+)(?:,\d+)? \+(\d+)", l)
            hunks.append((path, ext, []))
            old_no, new_no = int(m.group(1)), int(m.group(2))
        elif l and l[0] in "+-" and hunks and not l.startswith(("+++", "---")):
            if l[0] == "-":
                hunks[-1][2].append(("-", old_no, l[1:]))
                old_no += 1
            else:
                hunks[-1][2].append(("+", new_no, l[1:]))
                new_no += 1
    for path, ext, body in hunks:
        if any(path == e or path.startswith(e.rstrip("/") + "/") for e in exclude):
            continue
        if ext not in MARK:
            fails += [f"{path}:{n}: not a comment file type" for _, n, t in body if t.strip()]
            continue
        open_, close = BLOCK[ext]
        loose = {"-": [], "+": []}
        for sign in "-+":
            inside = False
            for s, n, t in body:
                if s != sign or not t.strip():
                    continue
                st = t.strip()
                if inside:
                    if close in st:
                        inside = False
                    continue
                if st.startswith(open_) and (ext != ".py" or st.count('"""') == 1):
                    inside = close not in st[len(open_):]
                    continue
                if ext == ".py" and st.startswith('"""') and st.endswith('"""') and len(st) >= 6:
                    continue
                if st.startswith(MARK[ext]):
                    continue
                cp = code_part(t, ext)
                loose[sign].append((n, t, cp))
        for sign, other in (("-", "+"), ("+", "-")):
            pool = [cp for _, _, cp in loose[other] if cp is not None]
            for n, t, cp in loose[sign]:
                if cp is not None and cp in pool:
                    pool.remove(cp)
                    continue
                fails.append(f"{path}:{n}: code changed: {t.strip()[:80]}")
    return fails


# ---------------------------------------------------------------- self-test

FIXTURE = """# Decisions

## Scope clarification

- A scope line.

## Note H — GUI (2026-10-09)

The GUI reads every set from the project. (superseded by HB1)
  - indented under the prose line.

- **H1 First.** One line.
- **H2 Multi.** Start
  - sub a
  - sub b

  - sub c after a blank
- **H3 Next.** x

## Note DU — style (2026-10-27)

- DU1. **One.** text
- DU2. **Two.** text
"""

ROWS = [
    {"id": "H2", "note": "H", "class": "archive-item", "superseder": "HB2", "date": "2026-10-29"},
    {"id": "H¶The GUI reads every set from", "note": "H", "class": "archive-item", "superseder": "HB1", "date": "2026-10-29"},
    {"id": "DU2", "note": "DU", "class": "partial", "superseder": "DV4", "date": "2026-10-28"},
]


def raises(exc, fn, *args):
    try:
        fn(*args)
    except exc:
        return True
    return False


def self_test():
    passed = 0

    def ok(name, cond):
        nonlocal passed
        if not cond:
            raise AssertionError(name)
        passed += 1

    with tempfile.TemporaryDirectory() as td:
        root = pathlib.Path(td)
        (root / "docs/research").mkdir(parents=True)
        (root / DEC).parent.mkdir(parents=True)
        (root / DEC).write_bytes(FIXTURE.replace("\n", "\r\n").encode())
        lines = FIXTURE.split("\n")
        a, b = find_span(lines, ROWS[0])
        ok("span of the multi-line item", lines[a:b] == ["- **H2 Multi.** Start", "  - sub a", "  - sub b", "", "  - sub c after a blank"]
           and lines[slice(*find_span(lines, ROWS[2]))] == ["- DU2. **Two.** text"])
        apply(root, ROWS)
        raw = (root / DEC).read_bytes().decode()
        live = raw.replace("\r\n", "\n")
        ok("archiving removes those lines exactly and keeps CRLF", "\r\n" in raw and "H2 Multi" not in live and "sub c after a blank" not in live
           and "- **H1 First.** One line.\n\n- **H3 Next.** x" not in live and "- **H1 First.** One line.\n- **H3 Next.** x" in live
           and "- DU2. **Two.** text" in live)
        arc = (root / ARC).read_bytes().decode().replace("\r\n", "\n")
        entry = "\n\nARCHIVED (superseded by Note HB2, 2026-10-29)\n- **H2 Multi.** Start\n  - sub a"
        ok("archive has heading, ARCHIVED line, item (items in their original order under the heading)",
           entry in arc and arc.index("## Note H — GUI (2026-10-09)\n") < arc.index("The GUI reads") < arc.index(entry)
           and arc.count("## Note H ") == 1)
        before = ((root / DEC).read_bytes(), (root / ARC).read_bytes())
        apply(root, ROWS)
        ok("a second --apply changes nothing", before == ((root / DEC).read_bytes(), (root / ARC).read_bytes()))
        edited = before[0].replace(b"- DU2. **Two.** text", b"- DU2. **Two.** edited to the current rule")
        (root / DEC).write_bytes(edited)
        apply(root, ROWS)
        ok("re-applying a partial row after its live text was edited leaves the archive alone (T8-a)",
           (root / ARC).read_bytes() == before[1] and (root / DEC).read_bytes() == edited)
        # An ID already archived once and partly superseded again: the replaced wording is a further entry (same
        # format, same note heading), and a rerun of that table after another edit archives nothing more.
        again = [{"id": "DU2", "note": "DU", "class": "partial", "superseder": "DW1", "date": "2026-11-01"}]
        apply(root, again)
        arc2 = (root / ARC).read_bytes().decode().replace("\r\n", "\n")
        first = "ARCHIVED (wording before the edit; superseded in part by Note DV4, 2026-10-28)\n- DU2. **Two.** text\n"
        second = ("ARCHIVED (wording before the edit; superseded in part by Note DW1, 2026-11-01)\n"
                  "- DU2. **Two.** edited to the current rule\n")
        ok("a repeated ID: the replaced wording is a further entry under the same heading (T8-b)",
           arc2.count("- DU2. **Two.**") == 2 and arc2.index(first) < arc2.index(second)
           and arc2.index("## Note DU ") < arc2.index(first) and arc2.count("## Note DU ") == 1
           and (root / DEC).read_bytes() == edited)
        kept = ((root / DEC).read_bytes(), (root / ARC).read_bytes())
        (root / DEC).write_bytes(edited.replace(b"edited to the current rule", b"edited a third time"))
        with contextlib.redirect_stderr(io.StringIO()):
            apply(root, again)
        ok("a rerun after a further edit archives no new text and changes nothing (T8-c)",
           (root / ARC).read_bytes() == kept[1]
           and (root / DEC).read_bytes() == edited.replace(b"edited to the current rule", b"edited a third time"))
        h2 = arc2.index("## Note DU ")
        ok("a repeated ID's further entry sits under the same heading: no other heading between them",
           "\n## " not in arc2[h2 + 1:arc2.index(second)])
        # A row with two superseders: apply, edit, rerun is done on its exact ARCHIVED line (not re-archived).
        two = {"id": "DU1", "note": "DU", "class": "partial", "superseder": "DX1,DX2", "date": "2026-11-02"}
        apply(root, [two])
        arc3 = (root / ARC).read_bytes().decode().replace("\r\n", "\n")
        ok("a two-superseder row archives the live wording once, with both notes named",
           "ARCHIVED (wording before the edit; superseded in part by Note DX1 and Note DX2, 2026-11-02)\n- DU1. **One.** text\n" in arc3)
        live_now = (root / DEC).read_bytes()
        (root / DEC).write_bytes(live_now.replace(b"- DU1. **One.** text", b"- DU1. **One.** reworded"))
        kept = (root / DEC).read_bytes(), (root / ARC).read_bytes()
        with contextlib.redirect_stderr(io.StringIO()) as err:
            apply(root, [two])
        ok("rerunning a two-superseder row after an edit archives nothing and says it skipped the row (T8-d)",
           (root / ARC).read_bytes() == kept[1] and (root / DEC).read_bytes() == kept[0] and "skipped DU1" in err.getvalue())
        # The same superseders on another date, and another superseder on the same date, are new rows.
        apply(root, [{**two, "date": "2026-11-03"}])
        ok("the same superseders on a different date are a further entry (T8-e)",
           "superseded in part by Note DX1 and Note DX2, 2026-11-03)\n- DU1. **One.** reworded\n"
           in (root / ARC).read_bytes().decode().replace("\r\n", "\n"))
        (root / DEC).write_bytes((root / DEC).read_bytes().replace(b"reworded", b"reworded twice"))
        apply(root, [{**two, "superseder": "DX3", "date": "2026-11-03"}])
        ok("another superseder on the same date is a further entry (T8-f)",
           "superseded in part by Note DX3, 2026-11-03)\n- DU1. **One.** reworded twice\n"
           in (root / ARC).read_bytes().decode().replace("\r\n", "\n"))
        ok("a row with no superseder is never done, and a duplicated archive heading is an error, not a crash",
           not partial_done(arc2.split("\n"), {"id": "DU2", "note": "DU", "class": "partial", "superseder": "", "date": "2026-11-01"})
           and raises(LookupError2, partial_done, ["## Note DU", "", "## Note DU"], two))
        ok("a partial row with no superseder is refused",
           raises(LookupError2, apply, root, [{**two, "superseder": " "}]))
        ok("a partial row that names a section is refused",
           raises(LookupError2, apply, root, [{"id": "Scope clarification", "note": "", "class": "partial", "superseder": "X", "date": "2026-11-04"}]))
        (root / DEC).write_bytes(before[0])
        (root / ARC).write_bytes(before[1])
        (root / FROZEN).write_bytes(b"# DECISIONS 1.x (frozen)\n\n## Note Q - q\n\n- **Q1 Live.** x\n\n"
                                    b"# Archived\n\n## Note Q - q\n\nARCHIVED (superseded by Note R, 2026-10-11)\n"
                                    b"- **Q2 Old.** y\n")
        apply(root, ROWS + [{"id": "Q2", "note": "Q", "class": "archive-item", "superseder": "R", "date": "2026-10-11"}])
        ok("a row archived before 2.0 (only under # Archived in the 1.x file) is done, not an error",
           before == ((root / DEC).read_bytes(), (root / ARC).read_bytes()))
        frozen = (root / FROZEN).read_text(encoding="utf-8")
        ok("--check: a heading in both 1.x parts passes, twice in one part fails, 1.x lines count as kept",
           check(FIXTURE + "## Note Q - q\n- **Q1 Live.** x\n", live, arc, "", ROWS, frozen) == []
           and any("heading twice" in f for f in check(FIXTURE, live, arc, "", ROWS, frozen + "\n## Note Q - q\n")))
        res = ""
        ok("--check passes", check(FIXTURE, live, arc, res, ROWS) == [])
        hand = live.replace("- **H3 Next.** x\n", "")
        ok("a hand-deleted live line fails --check", any("H3 Next" in f for f in check(FIXTURE, hand, arc, res, ROWS)))
        # Index lines that only gained letters and edited Digest lines are not lost rulings; a real item edit still is.
        base_t = ("## Index\n\n- Engine: A, B\n- Process: A, C\n\n## Digest\n\n- Summary old. [AG1]\n\n"
                  "## Note H - x (2026-10-09)\n\n- **H1 Live.** old wording\n")
        live_t = base_t.replace("- Engine: A, B\n", "- Engine: A, B, H\n").replace("Summary old.", "Summary new.")
        ok("--check: an Index line that only gained letters and an edited Digest line are not reported",
           check(base_t, live_t, "", "", []) == [])
        ok("--check: an Index line that lost a letter is reported",
           any("Process: A, C" in f for f in check(base_t, base_t.replace("- Process: A, C", "- Process: A"), "", "", [])))
        ok("--check: a 2.x item edited with no archive entry is reported, beside the exempt lines",
           [f for f in check(base_t, live_t.replace("old wording", "new wording"), "", "", [])] == ["deleted and not archived: - **H1 Live.** old wording"])
        try:
            apply(root, [{"id": "H3", "note": "H", "class": "research"}])
            refused = False
        except LookupError2:
            refused = True
        ok("a research row still in DECISIONS.md is refused, nothing written", refused and (root / DEC).read_bytes() == before[0])
        ok("a prose row moves under its note with the ARCHIVED line",
           "The GUI reads every set" not in live and "indented under the prose line" not in live
           and "ARCHIVED (superseded by Note HB1, 2026-10-29)\nThe GUI reads every set from the project. (superseded by HB1)\n  - indented under the prose line." in arc)

    with tempfile.TemporaryDirectory() as td:
        root = pathlib.Path(td)
        (root / DEC).parent.mkdir(parents=True)
        (root / DEC).write_bytes(b"## Note H - new title\n\n- **H1 One.** x\n- **H2 Two.** y\n")
        (root / ARC).write_bytes(b"# DECISIONS archive\n\n## Note H - old title\n\nARCHIVED (superseded by Note R, 2026-10-11)\n- **H9 Gone.** z\n")
        apply(root, [{"id": i, "note": "H", "class": "archive-item", "superseder": "R"} for i in ("H1", "H2")])
        arc = (root / ARC).read_text(encoding="utf-8")
        ok("rows of a retitled note go under the archive's heading of that letter",
           arc.count("## Note H ") == 1 and arc.index("H9 Gone") < arc.index("H1 One") < arc.index("H2 Two"))
        (root / DEC).write_bytes(b"## Note H - new title\n\n- **H3 Three.** w\n")
        apply(root, [{"id": "H", "note": "H", "class": "archive-note", "superseder": "R"}])
        arc = (root / ARC).read_text(encoding="utf-8")
        ok("a whole note joins the archive's heading of that letter, its text kept",
           arc.count("## Note H ") == 1 and "- **H3 Three.** w" in arc and "H3" not in (root / DEC).read_text(encoding="utf-8"))
        (root / DEC).write_bytes(b"## Note J - empty\n\n")
        apply(root, [{"id": "J", "note": "J", "class": "archive-note", "superseder": "R", "date": "2026-10-11"}])
        ok("a whole note with no body keeps its heading and ARCHIVED line in the archive",
           "## Note J - empty\n\nARCHIVED (superseded by Note R, 2026-10-11)\n" in (root / ARC).read_text(encoding="utf-8"))
    two_titles = "## Note H - one\n\n## Note H - two\n"
    ok("--check: one letter under two titles fails",
       any("heading twice" in f for f in check("", "", two_titles, "", [])))

    with tempfile.TemporaryDirectory() as td:
        root = pathlib.Path(td)
        (root / DEC).parent.mkdir(parents=True)
        (root / DEC).write_bytes(b"## Note H - First\n\nSame wording.\n\n## Note J - Second\n\nSame wording.\n")
        apply(root, [{"id": n, "note": n, "class": "archive-note", "superseder": "R"} for n in ("H", "J")])
        arc = (root / ARC).read_text(encoding="utf-8")
        ok("two notes with the same body both reach the archive",
           "## Note H - First" in arc and "## Note J - Second" in arc and arc.count("Same wording.") == 2)

    with tempfile.TemporaryDirectory() as td:
        root = pathlib.Path(td)
        (root / DEC).parent.mkdir(parents=True)
        base_t = "## Note H - new title\n\n- **H3 Three.** w\n"
        (root / DEC).write_text(base_t, encoding="utf-8")
        (root / ARC).write_text("# DECISIONS archive\n\n## Note H - old title\n\nARCHIVED (superseded by Note Q, 2026-10-11)\n- **H9 Gone.** z\n", encoding="utf-8")
        rows = [{"id": "H", "note": "H", "class": "archive-note", "superseder": "R"}]
        apply(root, rows)
        got = check(base_t, (root / DEC).read_text(encoding="utf-8"), (root / ARC).read_text(encoding="utf-8"), "", rows)
        ok(f"--check passes after a retitled whole note is archived: {got}", got == [])

    with tempfile.TemporaryDirectory() as td:
        root = pathlib.Path(td)
        (root / DEC).parent.mkdir(parents=True)
        (root / DEC).write_bytes(b"## Note H - x\n\n- **H1 One.** x\n")
        real = pathlib.Path.write_bytes

        def refuse(p, data):
            if p.name.startswith(pathlib.Path(ARC).name):
                raise PermissionError(p)
            return real(p, data)

        pathlib.Path.write_bytes = refuse
        try:
            refused = raises(PermissionError, apply, root, [{"id": "H1", "note": "H", "class": "archive-item", "superseder": "R"}])
        finally:
            pathlib.Path.write_bytes = real
        ok("a refused archive write leaves the live file whole",
           refused and (root / DEC).read_bytes() == b"## Note H - x\n\n- **H1 One.** x\n"
           and sorted(f.name for f in (root / DEC).parent.iterdir()) == ["DECISIONS.md"])

    ok("--check: a section named like a note letter is not that note",
       check("", "## H\n\n## Note H - GUI\n", "", "", []) == [])

    def diff(path, *body):
        return f"diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,1 +1,1 @@\n" + "\n".join(body) + "\n"

    fails = [comment_failures(diff("x.rs", "+// FC5: x")), comment_failures(diff("x.rs", "-/// AG11 y"))]
    bad = [comment_failures(diff("x.rs", l)) for l in ("+#[test]", "+#![allow(x)]", "+    *x = 1;", "+# FC5")]
    ok("--comments-only: comment lines pass, code and foreign markers fail",
       fails == [[], []] and all(bad) and comment_failures(diff("x.ps1", "+# FC5")) == []
       and comment_failures(diff("x.rs", "+/* FC5", "+   still a comment */")) == [])
    ok("trailing comments: same code passes, other code fails, // in a string is not the marker",
       comment_failures(diff("x.rs", "-foo(); // AG11", "+foo(); // FC5")) == []
       and comment_failures(diff("x.rs", "-foo(); // AG11", "+bar(); // FC5")) != []
       and comment_failures(diff("x.rs", '-let s = "//"; // AG11', '+let s = "//"; // FC5')) == [])
    print(f"self-test: {passed} passed")


def read_table(p):
    with open(p, encoding="utf-8", newline="") as f:
        return list(csv.DictReader(f, delimiter="\t", quoting=csv.QUOTE_NONE))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--table")
    ap.add_argument("--root", default=".")
    ap.add_argument("--base")
    ap.add_argument("--exclude", nargs="*", default=[])
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument("--apply", action="store_true")
    g.add_argument("--check", action="store_true")
    g.add_argument("--comments-only", action="store_true")
    g.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        with contextlib.redirect_stderr(io.StringIO()):  # the skipped-row lines of the cases below
            return self_test()
    root = pathlib.Path(a.root)
    git = lambda *args: subprocess.run(["git", "-C", str(root), *args], capture_output=True, check=True).stdout.decode("utf-8")
    try:
        if a.apply:
            if not a.table:
                ap.error("--apply needs --table")
            apply(root, read_table(a.table))
            return 0
        if not a.base:
            ap.error("--check and --comments-only need --base")
        if a.check:
            table = a.table or max(map(str, (root / "tools/decisions-archive").glob("*.tsv")))
            text = lambda p: (root / p).read_text(encoding="utf-8") if (root / p).exists() else ""
            try:
                old = git("show", f"{a.base}:{DEC}")
            except subprocess.CalledProcessError:
                old = git("show", f"{a.base}:{DEC_BEFORE_MOVE}")
            research = "\n".join(p.read_text(encoding="utf-8") for p in sorted((root / RESEARCH).glob("*.md")))
            fails = check(old, text(DEC), text(ARC), research, read_table(table), text(FROZEN))
        else:
            # The DECISIONS files and the mistakes log are prose, not code with comments.
            diff = git("diff", "-U0", "--no-color", a.base, "--", "crates", "tools", ".claude",
                       "photoshop", "gimp", "paintdotnet", "chainner", f":!{DEC}", f":!{ARC}",
                       ":!.claude/mistakes", ":!.claude/scratch")
            fails = comment_failures(diff, a.exclude)
    except LookupError2 as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    for f in fails:
        print(f)
    print(f"{len(fails)} failure(s)")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
