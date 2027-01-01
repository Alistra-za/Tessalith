"""Puts the plugin's non-Hookean spring change into vendor/bullet3, with the replacements of its own build recipe.

    py -3.13 -I apply_spring_change.py <portfile.cmake of hdtSMP64>

CMake's string(REPLACE) says nothing when a text isn't found, so each one is counted here. Run once on the pristine
Bullet 3.25 files; the result is committed.
"""
import pathlib, re, sys

HERE = pathlib.Path(__file__).resolve().parent / 'bullet3'
text = open(sys.argv[1], encoding='utf-8', newline='').read().replace('\r\n', '\n')
STRING = r'"((?:[^"\\]|\\.)*)"'


def unescape(s):
    return re.sub(r'\\(.)', lambda m: {'n': '\n', 't': '\t'}.get(m[1], m[1]), s, flags=re.S)


wrong = 0
for var in ('HEADER_CONTENT', 'CPP_CONTENT'):
    path = re.search(r'file\(READ "\$\{SOURCE_PATH\}/([^"]+)" ' + var + r'\)', text)[1]
    target = HERE / path
    body = target.read_bytes().decode('utf-8')
    pairs = re.findall(r'string\(\s*REPLACE\s+' + STRING + r'\s+' + STRING + r'\s+' + var + r'\s', text)
    print(path, len(pairs), 'replacements')
    for old, new in pairs:
        old, new = unescape(old), unescape(new)
        n = body.count(old)
        print('  matches', n, repr(old[:60]))
        wrong += n != 1
        body = body.replace(old, new)
    target.write_bytes(body.encode('utf-8'))
sys.exit(f'{wrong} replacements did not match exactly once' if wrong else 0)
