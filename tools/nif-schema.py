"""Turns NifSkope's nif.xml into crates/nif/src/schema/table.rs: every block layout of Skyrim LE and SE (Note KC).

    py -3.13 -I tools/nif-schema.py <nif.xml> [--check]
    py -3.13 -I tools/nif-schema.py --selftest

nif.xml: build/nif.xml of https://github.com/fo76utils/nifskope, GPL-3.0. Another file than the pinned one stops the
script, as does anything in it that the script does not know.
"""
import argparse
import hashlib
import pathlib
import re
import sys
import xml.etree.ElementTree as ET

SHA256 = "880c316787950299a29291feb609593949e726ac13e581ed36c6636a157e7003"
TABLE = pathlib.Path(__file__).resolve().parent.parent / "crates/nif/src/schema/table.rs"
VERSION = 0x14020007
GAMES = {83: "V20_2_0_7_SKY", 100: "V20_2_0_7_SSE"}
PRIMS = {
    "byte": "U8", "sbyte": "I8", "ushort": "U16", "short": "I16", "uint": "U32", "ulittle32": "U32", "int": "I32",
    "uint64": "U64", "int64": "I64", "float": "F32", "hfloat": "F16", "bool": "Bool", "normbyte": "Norm8",
    "char": "Char", "Ref": "Ref", "Ptr": "Ptr", "NiFixedString": "Str", "string": "Str", "StringOffset": "U32",
    "BlockTypeIndex": "U16", "FileVersion": "U32",
}
FIELD_ATTRS = {"name", "type", "template", "length", "width", "arg", "cond", "vercond", "since", "until", "onlyT",
               "excludeT"}
IGNORED = {"calc", "default", "range", "suffix", "binary", "abstract", "recursive", "prefix", "module"}
WORDS = {"ADD": "+", "SUB": "-", "MUL": "*", "DIV": "/", "AND": "&&", "OR": "||", "LT": "<", "GT": ">", "LTE": "<=",
         "GTE": ">=", "EQ": "==", "NEQ": "!=", "RSH": ">>", "LSH": "<<", "BITAND": "&", "BITOR": "|"}
# Operator: (binding strength, Rust name). As in C, but & and | bind tighter than a comparison.
OPS = {"||": (1, "Or"), "&&": (2, "And"), "==": (3, "Eq"), "!=": (3, "Ne"), "<": (4, "Lt"), ">": (4, "Gt"),
       "<=": (4, "Le"), ">=": (4, "Ge"), "|": (5, "BitOr"), "&": (6, "BitAnd"), "<<": (7, "Shl"), ">>": (7, "Shr"),
       "+": (8, "Add"), "-": (8, "Sub"), "*": (9, "Mul"), "/": (9, "Div")}
# Lists nif.xml has from another Havok than Skyrim's. A number without a sure name has none.
ENUMS = {
    # CommonLibSSE-NG, RE/H/hkpMotion.h: hkpMotion::MotionType.
    "hkMotionType": {0: "INVALID", 1: "DYNAMIC", 2: "SPHERE_INERTIA", 3: "BOX_INERTIA", 4: "KEYFRAMED", 5: "FIXED",
                     6: "THIN_BOX_INERTIA", 7: "CHARACTER"},
    # From the game's own meshes: static bodies have 0, animated ones 1, movable ones 4.
    "hkQualityType": {0: "FIXED", 1: "KEYFRAMED", 4: "MOVING"},
}
SPLIT = re.compile(r"(\(|\)|\|\||&&|==|!=|<=|>=|<<|>>|<|>|&|\||!|(?<=\s)[-+*/](?=\s))")


class Unknown(Exception):
    pass


def version(s):
    p = [int(x) for x in s.split(".")] + [0] * 3
    return p[0] << 24 | p[1] << 16 | p[2] << 8 | p[3]


def tokens(text, subst):
    for _ in range(4):
        for k, v in subst.items():
            text = text.replace(k, v)
    text = re.sub(r"#([A-Z]+)#", lambda m: f" {WORDS[m[1]]} " if m[1] in WORDS else m[0], text)
    out = []
    for t in SPLIT.split(text):
        t = t.strip()
        if t:
            out.append(t)
    return out


def postfix(text, subst):
    """`text` as postfix: numbers, "ARG", ("name", member…), operators and "!"."""
    toks = tokens(text, subst)
    at = 0

    def peek():
        return toks[at] if at < len(toks) else None

    def unary():
        nonlocal at
        t = peek()
        if t is None:
            raise Unknown(f"ends early: {text}")
        at += 1
        if t == "!":
            return unary() + ["!"]
        if t == "(":
            e = binary(0)
            if peek() != ")":
                raise Unknown(f"no closing bracket: {text}")
            at += 1
            return e
        if t in OPS or t == ")":
            raise Unknown(f"{t} in {text}")
        if re.fullmatch(r"0x[0-9a-fA-F]+|\d+", t):
            return [int(t, 0)]
        if re.fullmatch(r"\d+(\.\d+){3}", t):
            return [version(t)]
        if t == "#ARG#":
            return ["ARG"]
        if "#" in t or "$" in t:
            raise Unknown(f"token {t} in {text}")
        return [tuple(t.split("\\"))]

    def binary(least):
        nonlocal at
        left = unary()
        while (o := peek()) in OPS and OPS[o][0] > least:
            at += 1
            left = left + binary(OPS[o][0]) + [o]
        return left

    e = binary(0)
    if at != len(toks):
        raise Unknown(f"{toks[at]} left over in {text}")
    return e


def run(expr, names):
    """The value of a postfix expression without fields: a version condition."""
    s = []
    for t in expr:
        if isinstance(t, int):
            s.append(t)
        elif isinstance(t, tuple):
            s.append(names[t])
        elif t == "!":
            s.append(int(not s.pop()))
        else:
            b, a = s.pop(), s.pop()
            s.append(int({"||": lambda: a or b, "&&": lambda: a and b, "==": lambda: a == b, "!=": lambda: a != b,
                          "<": lambda: a < b, ">": lambda: a > b, "<=": lambda: a <= b, ">=": lambda: a >= b,
                          "&": lambda: a & b, "|": lambda: a | b}[t]() and 1))
    return bool(s.pop())


class Schema:
    def __init__(self, root):
        self.subst, self.versets = {}, {}
        for t in root.findall("token"):
            for e in t:
                if e.tag in ("verexpr", "condexpr"):
                    self.subst[e.get("token")] = e.get("string")
                elif e.tag == "verset":
                    self.versets[e.get("token")] = e.get("string")
        self.subst |= {"#VER#": "Version", "#USER#": "User", "#BSVER#": "BSVersion"}
        self.el = {}
        for e in root:
            if e.tag in ("enum", "bitflags", "bitfield", "struct", "niobject", "basic"):
                self.el[e.get("name")] = e
        self.objects = sorted(n for n, e in self.el.items() if e.tag == "niobject" and self.kept(e))
        # A parent is needed for its fields and for `is_a`, whatever its own versions.
        for n in self.objects:
            p = self.el[n].get("inherit")
            if p and p not in self.objects:
                self.objects.append(p)
        self.objects.sort()
        self.kinds = {"struct": [], "enum": [], "bitflags": [], "bitfield": []}
        self.fields = {}
        for n in self.objects:
            self.settle(n)
        for v in self.kinds.values():
            v.sort()
        self.names_known()
        self.used = {t[0] for fs in self.fields.values() for f in fs for k in ("cond", "length", "width", "arg")
                     for t in f[k] if isinstance(t, tuple)}

    def kept(self, e):
        ids = e.get("versions")
        if ids is not None:
            for k, v in self.versets.items():
                ids = ids.replace(k, v)
            # A version expression (`#BS_GTE_152#`) names no Skyrim version; `#STF` is a typo of nif.xml for `#STF#`.
            return any(g in ids.split() for g in GAMES.values())
        num = lambda s: version(s[1:].split("__")[0].replace("_", "."))
        lo, hi = e.get("since"), e.get("until")
        return (lo is None or num(lo) <= VERSION) and (hi is None or num(hi) >= VERSION)

    def settle(self, owner):
        """The fields of a struct or object that LE or SE has, with their expressions parsed."""
        if owner in self.fields:
            return
        self.fields[owner] = out = []
        for f in self.el[owner].findall("field"):
            a = f.attrib
            if odd := set(a) - FIELD_ATTRS - IGNORED:
                raise Unknown(f"attribute {odd} of {owner}.{a['name']}")
            if (a.get("since") and version(a["since"]) > VERSION) or (a.get("until") and version(a["until"]) < VERSION):
                continue
            games = {}
            for bs in GAMES:
                names = {("Version",): VERSION, ("User",): 12, ("BSVersion",): bs}
                games[bs] = run(postfix(a["vercond"], self.subst), names) if a.get("vercond") else True
            if not any(games.values()):
                continue
            e = {k: postfix(a[k], self.subst) if a.get(k) else [] for k in ("cond", "length", "width", "arg")}
            out.append(e | {"name": a["name"], "type": a["type"], "template": a.get("template"), "le": games[83],
                            "se": games[100], "only": a.get("onlyT"), "except": a.get("excludeT")})
            for t in (a["type"], a.get("template")):
                self.reach(t, owner)
            for t in (a.get("onlyT"), a.get("excludeT")):
                if t and t not in self.el:
                    raise Unknown(f"type {t} of {owner}.{a['name']}")

    def reach(self, t, owner):
        if t is None or t == "#T#" or t in PRIMS:
            return
        if t not in self.el or self.el[t].tag == "basic":
            raise Unknown(f"type {t} in {owner}")
        tag = self.el[t].tag
        if tag == "niobject" or t in self.kinds[tag]:
            return
        self.kinds[tag].append(t)
        if tag == "struct":
            self.settle(t)
        elif tag == "bitfield":
            for m in self.el[t].findall("member"):
                self.reach(m.get("type"), t)

    def names_known(self):
        """Each name an expression uses is a field read before it: of the same struct, or of the object or a parent.
        One that nif.xml declares there but Skyrim leaves out is 0."""
        for n, fs in self.fields.items():
            have, declared = {}, {f.get("name") for f in self.el[n].findall("field")}
            p = self.el[n].get("inherit") if self.el[n].tag == "niobject" else None
            while p:
                have |= {f["name"]: f["type"] for f in self.fields[p]}
                declared |= {f.get("name") for f in self.el[p].findall("field")}
                p = self.el[p].get("inherit")
            left_out = declared - set(have) - {f["name"] for f in fs}
            for f in fs:
                for k in ("cond", "length", "width", "arg"):
                    f[k] = [0 if isinstance(t, tuple) and t[0] in left_out else t for t in f[k]]
                    for t in f[k]:
                        if not isinstance(t, tuple):
                            continue
                        if t[0] not in have:
                            raise Unknown(f"{n}.{f['name']}: no field {t[0]} before it")
                        if have[t[0]] in ("float", "hfloat", "#T#"):
                            raise Unknown(f"{n}.{f['name']}: {t[0]} is no whole number")
                        if len(t) > 2 or (len(t) == 2 and not self.member(have[t[0]], t[1])):
                            raise Unknown(f"{n}.{f['name']}: {t}")
                have[f["name"]] = f["type"]

    def member(self, ty, name):
        e = self.el.get(ty)
        return e is not None and e.tag in ("struct", "bitfield") and any(m.get("name") == name for m in e)

    # ---- Rust ----

    def ty(self, t):
        if t == "#T#":
            return "Template"
        if t in PRIMS:
            return f"Prim({PRIMS[t]})"
        tag = self.el[t].tag
        name = {"struct": "Struct", "enum": "Enum", "bitflags": "Flags", "bitfield": "Bitfield"}[tag]
        return f"{name}({self.kinds[tag].index(t)})"

    def template(self, t):
        if t is None:
            return "Of::None"
        if t == "#T#":
            return "Of::Same"
        if t in self.el and self.el[t].tag == "niobject":
            return f"Of::Obj({text(t)})"
        return f"Of::Ty({self.ty(t)})"

    def rust(self):
        out = [
            "// Generated by tools/nif-schema.py from nif.xml of https://github.com/fo76utils/nifskope (GPL-3.0).",
            f"// Source sha256 {SHA256}. Do not edit.",
            "use super::{Bitfield, Enum, Field, Flags, Object, Of, Prim::*, Struct, Tok::*, Ty::*};",
            "",
        ]

        def fields(n):
            for f in self.fields[n]:
                e = {k: "&[" + ", ".join(tok(t) for t in f[k]) + "]" for k in ("cond", "length", "width", "arg")}
                only, but = (f"Some({text(f[k])})" if f[k] else "None" for k in ("only", "except"))
                yield (f"        Field {{ name: {text(f['name'])}, ty: {self.ty(f['type'])}, "
                       f"of: {self.template(f['template'])}, le: {b(f['le'])}, se: {b(f['se'])}, "
                       f"used: {b(f['name'] in self.used)}, only: {only}, except: {but}, cond: {e['cond']}, "
                       f"len: {e['length']}, width: {e['width']}, arg: {e['arg']} }},")

        out.append("/// By name.")
        out.append(f"pub(super) static OBJECTS: [Object; {len(self.objects)}] = [")
        for n in self.objects:
            p = self.el[n].get("inherit")
            parent = f"Some({self.objects.index(p)})" if p else "None"
            out.append(f"    Object {{ name: {text(n)}, parent: {parent}, fields: &[")
            out += fields(n)
            out.append("    ] },")
        out += ["];", "", f"pub(super) static STRUCTS: [Struct; {len(self.kinds['struct'])}] = ["]
        for n in self.kinds["struct"]:
            out.append(f"    Struct {{ name: {text(n)}, fields: &[")
            out += fields(n)
            out.append("    ] },")
        out += ["];", "", f"pub(super) static ENUMS: [Enum; {len(self.kinds['enum'])}] = ["]
        for n in self.kinds["enum"]:
            e = self.el[n]
            o = ENUMS.get(n) or {int(x.get("value"), 0): x.get("name") for x in e.findall("option")}
            o = ", ".join(f"({k}, {text(v)})" for k, v in o.items())
            out.append(f"    Enum {{ name: {text(n)}, store: {PRIMS[e.get('storage')]}, options: &[{o}] }},")
        out += ["];", "", f"pub(super) static FLAGS: [Flags; {len(self.kinds['bitflags'])}] = ["]
        for n in self.kinds["bitflags"]:
            e = self.el[n]
            o = ", ".join(f"({int(x.get('bit'))}, {text(x.get('name'))})" for x in e.findall("option"))
            out.append(f"    Flags {{ name: {text(n)}, store: {PRIMS[e.get('storage')]}, bits: &[{o}] }},")
        out += ["];", "", f"pub(super) static BITFIELDS: [Bitfield; {len(self.kinds['bitfield'])}] = ["]
        for n in self.kinds["bitfield"]:
            e = self.el[n]
            o = ", ".join(
                f"({text(m.get('name'))}, {int(m.get('pos'))}, {int(m.get('mask'), 0):#x}, {self.ty(m.get('type'))})"
                for m in e.findall("member"))
            out.append(f"    Bitfield {{ name: {text(n)}, store: {PRIMS[e.get('storage')]}, members: &[{o}] }},")
        out += ["];", ""]
        return "\n".join(out)


def b(v):
    return "true" if v else "false"


def text(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def tok(t):
    if isinstance(t, int):
        return f"Num({t})"
    if isinstance(t, tuple):
        return "Name(&[" + ", ".join(text(x) for x in t) + "])"
    return {"ARG": "Arg", "!": "Not"}.get(t) or OPS[t][1]


def selftest():
    s = {"#BSVER#": "BSVersion"}
    want = {
        "Data Size / Vertex Size": [("Data Size",), ("Vertex Size",), "/"],
        "(Has Faces) #AND# (Num Strips != 0)": [("Has Faces",), ("Num Strips",), 0, "!=", "&&"],
        "Vertex Desc #RSH# 44": [("Vertex Desc",), 44, ">>"],
        "(#ARG# #BITAND# 0x18) == 0x18": ["ARG", 24, "&", 24, "=="],
        "((Num Vertices #ADD# 7) #DIV# 8)": [("Num Vertices",), 7, "+", 8, "/"],
        "A\\B #GT# 1": [("A", "B"), 1, ">"],
        "!(#BSVER# #LTE# 16)": [("BSVersion",), 16, "<=", "!"],
        "A #SUB# B #SUB# C": [("A",), ("B",), "-", ("C",), "-"],
    }
    for text_, e in want.items():
        assert postfix(text_, s) == e, (text_, postfix(text_, s))
    assert run(postfix("!(#BSVER# #LTE# 16)", s), {("BSVersion",): 100})
    for bad in ("A #THEN# B", "(A", "A B)", "", "$Name == 1", "A #EQ#"):
        try:
            postfix(bad, s)
        except Unknown:
            continue
        raise AssertionError(bad)
    print("selftest ok")


def main():
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("xml", nargs="?")
    a.add_argument("--check", action="store_true", help="compare with the committed table, write nothing")
    a.add_argument("--selftest", action="store_true")
    o = a.parse_args()
    if o.selftest:
        return selftest()
    if not o.xml:
        a.error("name nif.xml")
    raw = pathlib.Path(o.xml).read_bytes()
    if hashlib.sha256(raw).hexdigest() != SHA256:
        sys.exit("not the pinned nif.xml: check its changes, then change SHA256")
    s = Schema(ET.fromstring(raw))
    new = s.rust()
    if o.check:
        old = TABLE.read_bytes().decode("utf-8").replace("\r\n", "\n") if TABLE.exists() else ""
        sys.exit(None if old == new else "table.rs is not what the script writes")
    TABLE.write_text(new, encoding="utf-8")
    n = {k: len(v) for k, v in s.kinds.items()}
    print(f"{len(s.objects)} objects, {n}, {len(new)} bytes")


if __name__ == "__main__":
    main()
