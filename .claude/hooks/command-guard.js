// PreToolUse guard (Bash, PowerShell, Edit, Write): denies command and file patterns that broke work in this repo
// (CLAUDE.md, .claude/mistakes/). Each deny says what to do instead. It allows by default, and any error of its own
// allows too, so a bug here never blocks work. Run: node .claude/hooks/command-guard.js < payload.json
// .claude/settings.json runs it for sessions started in the repo. The owner's sessions start in the folder above, so
// his user hook runs a reviewed copy of this file with a scope that keeps the rules to this repo's checkouts.
'use strict';
const { execFileSync } = require('child_process');
const path = require('path');

// ---- Parsing --------------------------------------------------------------------------------------------------------

// Marks string literals: quotes, PowerShell here-strings and Bash heredoc bodies. Returns a copy of `s` with each
// literal's inside filled with `x` (lengths kept) plus the body ranges, so separators inside text don't count and a
// heredoc or here-string body is never an argument.
function scan(s, tool) {
  const esc = tool === 'PowerShell' ? '`' : '\\';
  const out = s.split('');
  const bodies = [];
  for (let i = 0; i < s.length; ) {
    let from = i + 1;
    let end = -1;
    let body = false;
    const here = esc === '\\' && s[i] === '<' ? /^<<-?[ \t]*(['"]?)([A-Za-z_]\w*)\1[^\n]*\n/.exec(s.slice(i)) : null;
    if (here) {
      from = i + here[0].length - 1;
      const c = new RegExp(`\\n[ \\t]*${here[2]}[ \\t]*\\r?(\\n|$)`).exec(s.slice(from));
      end = c ? from + c.index + 1 : s.length;
      body = true;
    } else if (s[i] === '@' && (s[i + 1] === "'" || s[i + 1] === '"') && /^\r?\n/.test(s.slice(i + 2))) {
      const c = s.indexOf('\n' + s[i + 1] + '@', i + 2);
      end = c < 0 ? s.length : c + 2;
      body = true;
    } else if (s[i] === "'") {
      end = s.indexOf("'", i + 1);
      if (end < 0) end = s.length;
    } else if (s[i] === '"') {
      let j = i + 1;
      while (j < s.length && s[j] !== '"') j += s[j] === esc ? 2 : 1;
      end = Math.min(j, s.length);
    }
    if (end < 0) { i++; continue; }
    for (let k = from; k < end && k < s.length; k++) out[k] = 'x';
    if (body) bodies.push([i, end + 1]);
    i = end + 1;
  }
  return { blank: out.join(''), bodies };
}

const unquote = (t) => t.replace(/^(['"])([\s\S]*)\1$/, '$2');
// Git Bash spells F:\x as /f/x; git.exe and path.resolve want the drive form.
const winPath = (p) => String(p).replace(/^\/([a-z])(\/|$)/i, '$1:/');
const base = (t) => unquote(t).replace(/^.*[\\/]/, '').replace(/\.exe$/i, '').toLowerCase();
const isRedirect = (t) => /^(\d|\*)?(>>?|<)/.test(t);

// Statements (split on newlines, ; && || and a lone &), each a list of pipeline stages. A stage is a list of tokens
// { raw, v (unquoted value), body (a heredoc / here-string body: never an argument) }, redirections dropped.
function parse(cmd, tool) {
  const { blank, bodies } = scan(cmd, tool);
  const inBody = (k) => bodies.some(([a, b]) => k > a && k < b);
  const stmts = [];
  let stages = [];
  let s0 = 0;
  const endStage = (k) => {
    const toks = [];
    const re = /\S+/g;
    const seg = blank.slice(s0, k);
    let m;
    while ((m = re.exec(seg))) {
      const at = s0 + m.index;
      const raw = cmd.slice(at, at + m[0].length);
      toks.push({ raw, v: unquote(raw), body: inBody(at + 1) || inBody(at + m[0].length - 1) });
    }
    const kept = [];
    for (let k2 = 0; k2 < toks.length; k2++) {
      const t = toks[k2];
      if (t.raw === '&' && k2 === 0) continue;
      if (/^(\d|\*)?(>>?|<)(&\d)?$/.test(t.raw)) { k2++; continue; }
      if (isRedirect(t.raw) || /^<<-?/.test(t.raw)) continue;
      if (t.body) continue;
      kept.push(t);
    }
    if (kept.length) stages.push(kept);
  };
  const endStmt = (k) => {
    endStage(k);
    if (stages.length) stmts.push(stages);
    stages = [];
  };
  for (let k = 0; k < blank.length; k++) {
    if (inBody(k)) continue;
    const c = blank[k];
    const two = blank.slice(k, k + 2);
    if (two === '&&' || two === '||') { endStmt(k); k++; s0 = k + 1; continue; }
    if (c === '|') { endStage(k); s0 = k + 1; continue; }
    if (c === '\n' || c === ';' || (c === '&' && blank[k - 1] !== '>' && blank[k + 1] !== '>')) { endStmt(k); s0 = k + 1; }
  }
  endStmt(blank.length);
  return stmts;
}

// The executable of a stage: skips `VAR=x` prefixes and PowerShell's call operator. Returns its index or -1.
function exeIndex(toks) {
  for (let i = 0; i < toks.length; i++) {
    if (/^[A-Za-z_]\w*=/.test(toks[i].raw)) continue;
    if (toks[i].raw === '&') continue;
    return i;
  }
  return -1;
}

// ---- Rules ----------------------------------------------------------------------------------------------------------

// Parked worktrees the owner keeps: a path or branch that ends in one of these names.
const KEEP = /(^|[\\/])(feat[\\/])?(plain-normal-pbr|review-e-problems)[\\/]?$/i;
const PUSH_OK = /^(main|master|release\/.+|nif\/.+)$/;
const TRIPLE = 'x86_64-pc-windows-msvc';

function gitOut(dir, args) {
  try {
    return execFileSync('git', ['-C', dir, ...args], { encoding: 'utf8', timeout: 3000, windowsHide: true, stdio: ['ignore', 'pipe', 'ignore'] }).trim();
  } catch {
    return null;
  }
}

// What a short ref name is in `dir`: 'tag', 'branch', or 'branch' when unknown (a new branch on the remote).
function refKind(dir, name) {
  if (/^refs\/tags\//.test(name)) return 'tag';
  if (/^refs\/heads\//.test(name)) return 'branch';
  const refs = gitOut(dir, ['for-each-ref', '--format=%(refname)', `refs/heads/${name}`, `refs/tags/${name}`]);
  if (refs === null) return 'unknown';
  const list = refs.split(/\r?\n/);
  if (list.includes(`refs/heads/${name}`)) return 'branch';
  if (list.includes(`refs/tags/${name}`)) return 'tag';
  return 'branch';
}

function checkPush(args, dir) {
  const withValue = new Set(['-o', '--push-option', '--repo', '--receive-pack', '--exec']);
  const pos = [];
  let tagsFlag = false;
  let afterDashes = false;
  for (let i = 0; i < args.length; i++) {
    const t = args[i].v;
    if (!afterDashes && t === '--') { afterDashes = true; continue; }
    if (!afterDashes && t.startsWith('-')) {
      if (withValue.has(t)) { i++; continue; }
      if (t === '--dry-run' || t === '-n' || (/^-[a-zA-Z]+$/.test(t) && t.includes('n'))) return null;
      if (t === '--all' || t === '--mirror' || t === '--branches') return 'it pushes every branch';
      if (t === '--tags') tagsFlag = true;
      continue;
    }
    pos.push(t);
  }
  const remote = pos[0] || 'origin';
  let refs = pos.slice(1);
  if (refs.length === 0) {
    if (tagsFlag) return null;
    const configured = gitOut(dir, ['config', '--get-all', `remote.${remote}.push`]);
    if (configured) refs = configured.split(/\r?\n/).filter(Boolean);
    else {
      const b = gitOut(dir, ['symbolic-ref', '--short', '-q', 'HEAD']);
      if (!b) return null;
      refs = [b];
    }
  }
  for (let i = 0; i < refs.length; i++) {
    if (refs[i] === 'tag') { i++; continue; } // `git push origin tag <name>`
    const r = refs[i].replace(/^\+/, '');
    const src = r.includes(':') ? r.slice(0, r.indexOf(':')) : r;
    let dst = r.includes(':') ? r.slice(r.indexOf(':') + 1) : r;
    if (dst === '') continue; // `:name` deletes; handled below as name
    if (dst === 'HEAD') {
      const b = gitOut(dir, ['symbolic-ref', '--short', '-q', 'HEAD']);
      if (!b) continue;
      dst = b;
    }
    if (/^refs\/tags\//.test(dst) || (!r.includes(':') && /^refs\/tags\//.test(src))) continue;
    const name = dst.replace(/^refs\/heads\//, '');
    if (!/^refs\/heads\//.test(dst) && refKind(dir, name) === 'tag') continue;
    if (!PUSH_OK.test(name)) return `\`${name}\` is a feature branch`;
  }
  return null;
}

function checkGit(toks, ei, dir, tool) {
  let i = ei + 1;
  let gdir = dir;
  for (; i < toks.length; i++) {
    const t = toks[i].v;
    if (t === '-C') { gdir = path.resolve(gdir, winPath(toks[++i]?.v || '.')); continue; }
    if (t === '-c' || t === '--git-dir' || t === '--work-tree' || t === '--namespace') { i++; continue; }
    if (t.startsWith('-')) continue;
    break;
  }
  const sub = toks[i]?.v;
  const args = toks.slice(i + 1);
  const ctx = { dir: gdir };
  if (sub === 'add') {
    let ops = [];
    let update = false;
    let dashes = false;
    for (const a of args) {
      const t = a.v;
      if (!dashes && t === '--') { dashes = true; continue; }
      if (!dashes && t.startsWith('-')) {
        if (t === '-N' || t === '--intent-to-add') return { ctx, why: null };
        if (t === '--all' || t === '--no-ignore-removal' || /^-[a-zA-Z]*A[a-zA-Z]*$/.test(t)) return { ctx, why: STAGE };
        if (t === '--update' || /^-[a-zA-Z]*u[a-zA-Z]*$/.test(t)) update = true;
        continue;
      }
      ops.push(t);
    }
    if (ops.some((t) => t === '.' || t === './' || t === ':/' || t === ':' || t === '*')) return { ctx, why: STAGE };
    if (update && ops.length === 0) return { ctx, why: STAGE };
    return { ctx, why: null };
  }
  if (sub === 'commit') {
    const valueLong = /^--(message|file|reuse-message|reedit-message|author|date|template|fixup|squash|trailer|cleanup|pathspec-from-file)$/;
    for (let k = 0; k < args.length; k++) {
      const t = args[k].v;
      if (t === '--') break;
      if (t === '--all') return { ctx, why: COMMIT_ALL };
      if (valueLong.test(t)) { k++; continue; }
      if (/^-[a-zA-Z]+$/.test(t)) {
        for (let c = 1; c < t.length; c++) {
          const ch = t[c];
          if ('mFCct'.includes(ch)) { if (c === t.length - 1) k++; break; } // takes a value: the rest or the next token
          if (ch === 'a') return { ctx, why: COMMIT_ALL };
        }
      }
    }
    return { ctx, why: null };
  }
  if (sub === 'push') {
    const why = checkPush(args, gdir);
    return { ctx, why: why && `Feature branches are never pushed (${why}). Push \`main\` after a merge, a \`release/*\` or \`nif/*\` branch, or a tag; \`--dry-run\` is fine. If the owner asked for this push, ask him to run it.` };
  }
  if (sub === 'worktree' && args[0]?.v === 'remove') {
    if (args.slice(1).some((a) => !a.v.startsWith('-') && KEEP.test(a.v))) return { ctx, why: KEPT };
  }
  if (sub === 'branch' && args.some((a) => a.v === '--delete' || /^-[a-zA-Z]*[dD][a-zA-Z]*$/.test(a.v))) {
    if (args.some((a) => !a.v.startsWith('-') && KEEP.test(a.v))) return { ctx, why: KEPT };
  }
  return { ctx, why: null };
}

const STAGE = 'Stage explicit paths: `git add <path> <path>`. `git add -A`, `--all`, `-u` and `.` pick up other sessions\' files and scratch output.';
const COMMIT_ALL = 'Stage explicit paths with `git add <path>` and commit without `-a` / `--all`: it commits every modified tracked file, other sessions\' edits included.';
const KEPT = 'The worktrees `.worktrees/plain-normal-pbr` and `.worktrees/review-e-problems` and their branches stay until the owner says to remove them.';

function checkCargo(stmt, si, ei) {
  const toks = stmt[si];
  let i = ei + 1;
  for (; i < toks.length; i++) {
    const t = toks[i].v;
    if (t.startsWith('+')) continue;
    if (t === '-Z' || t === '--config' || t === '--color' || t === '-C') { i++; continue; }
    if (t.startsWith('-')) continue;
    break;
  }
  const sub = toks[i]?.v;
  const args = toks.slice(i + 1).map((a) => a.v);
  if (sub === 'test' || sub === 'nextest') {
    for (const later of stmt.slice(si + 1)) {
      const li = exeIndex(later);
      if (li < 0) continue;
      const exe = base(later[li].raw);
      const first = later.slice(li + 1).some((a) => /^-f(i(r(s(t)?)?)?)?$/i.test(a.v));
      if (exe === 'head' || ((exe === 'select-object' || exe === 'select') && first))
        return 'Never pipe test output into head / Select-Object -First: truncated output has been mistaken for a pass. Capture it to a file and read the `test result:` lines.';
    }
    const dd = args.indexOf('--');
    if (dd >= 0 && args.slice(dd + 1).includes('--no-fail-fast'))
      return '`--no-fail-fast` is a cargo flag: put it before `--`. After `--` the test binary rejects it once the whole build has run.';
  }
  if (sub === 'clean') {
    const k = args.findIndex((t) => t === '--target' || t.startsWith('--target='));
    const triple = k < 0 ? null : args[k].startsWith('--target=') ? args[k].slice(9) : args[k + 1];
    if (triple !== TRIPLE)
      return `\`cargo clean\` misses the real build folder here: \`.cargo/config.toml\` sets the target triple, so pass \`--target ${TRIPLE}\` too.`;
  }
  return null;
}

// The script a Python interpreter runs, and whether `-X utf8` is among the interpreter's options.
function pythonScript(toks, ei) {
  let utf8 = false;
  for (let i = ei + 1; i < toks.length; i++) {
    const t = toks[i].v;
    if (t === '-c' || t === '-m' || t === '-') return { script: null, utf8 };
    if (t === '-X' || t === '-W') { if (t === '-X' && /^utf-?8$/i.test(toks[i + 1]?.v || '')) utf8 = true; i++; continue; }
    if (/^-Xutf-?8$/i.test(t)) { utf8 = true; continue; }
    if (t.startsWith('-')) continue;
    return { script: t, utf8 };
  }
  return { script: null, utf8 };
}

function checkSed(toks, ei) {
  let inPlace = false;
  let binary = false;
  for (let i = ei + 1; i < toks.length; i++) {
    const t = toks[i].v;
    if (t === '--') break;
    if (t === '-e' || t === '-f' || t === '--expression' || t === '--file' || t === '-l' || t === '--line-length') { i++; continue; }
    if (t === '--binary') { binary = true; continue; }
    if (t === '--in-place' || t.startsWith('--in-place=')) { inPlace = true; continue; }
    if (/^-[a-zA-Z]/.test(t) && !t.startsWith('--')) {
      for (let c = 1; c < t.length; c++) {
        const ch = t[c];
        if (ch === 'b') binary = true;
        if (ch === 'i') { inPlace = true; break; } // the rest is the backup suffix
        if (ch === 'e' || ch === 'f' || ch === 'l') { if (c === t.length - 1) i++; break; }
      }
    }
  }
  if (inPlace && !binary)
    return '`sed -i` rewrites CRLF files to LF here. Use the Edit tool, or `sed -b -i` (binary mode keeps CRLF), or a `py -3.13 -I` byte script that asserts each match count.';
  return null;
}

// The repo-generic command rules. `cwd` is where the command starts; `cd` / Set-Location in it moves that.
// `inScope(dir)` says whether a command run in (or aimed at, with `git -C`) `dir` is this repo's business.
function checkCommand(tool, cmd, cwd, inScope = () => true) {
  let dir = path.resolve(winPath(cwd || process.cwd()));
  for (const stmt of parse(cmd, tool)) {
    const first = stmt[0];
    const fi = exeIndex(first);
    if (fi >= 0 && /^(cd|set-location|sl|pushd|chdir)$/i.test(first[fi].v)) {
      const p = first.slice(fi + 1).find((t) => !t.v.startsWith('-'));
      if (p) dir = path.resolve(dir, winPath(p.v));
      continue;
    }
    for (let si = 0; si < stmt.length; si++) {
      const toks = stmt[si];
      const ei = exeIndex(toks);
      if (ei < 0) continue;
      const exe = base(toks[ei].raw);
      let why = null;
      if (exe === 'git') {
        const r = checkGit(toks, ei, dir, tool);
        if (r.why && inScope(r.ctx.dir)) return r.why;
        continue;
      }
      if (!inScope(dir) && !(/^(py|python3?(\.\d+)?)$/.test(exe))) continue;
      if (exe === 'cargo') why = checkCargo(stmt, si, ei);
      else if (/^(py|python3?(\.\d+)?)$/.test(exe)) {
        const { script, utf8 } = pythonScript(toks, ei);
        if (script && base(script) === 'decisions-archive.py' && !utf8 && (inScope(dir) || inScope(path.resolve(dir, winPath(script)))))
          why = 'Run it as `py -3.13 -I -B -X utf8 tools/decisions-archive.py ...`: without `-X utf8` it crashes on cp1252 printing a failure, and `-I` ignores PYTHONIOENCODING.';
      } else if (exe === 'sed') why = checkSed(toks, ei);
      else if (/^(remove-item|ri|rm|rmdir|rd|del|erase)$/.test(exe)) {
        if (toks.slice(ei + 1).some((t) => !t.v.startsWith('-') && KEEP.test(t.v))) why = KEPT;
      }
      if (why) return why;
    }
  }
  return null;
}

function checkFile(input, inScope = () => true) {
  const p = String(input.tool_input?.file_path || input.tool_input?.notebook_path || '');
  if (/encoders-sys[\\/]vendor[\\/].*\.ispc$/i.test(p) && inScope(path.dirname(winPath(p))))
    return 'Vendored `.ispc` sources take byte edits only: the Edit and Write tools strip trailing whitespace from untouched upstream lines. Use a `py -3.13 -I` byte script that asserts one match per hunk and keeps CRLF, then update vendor/SHA256SUMS.';
  return null;
}

// Returns a deny reason, or null to allow.
function check(input, inScope) {
  const tool = input.tool_name;
  if (tool === 'Bash' || tool === 'PowerShell') return checkCommand(tool, String(input.tool_input?.command || ''), input.cwd, inScope);
  if (tool === 'Edit' || tool === 'Write' || tool === 'MultiEdit' || tool === 'NotebookEdit') return checkFile(input, inScope);
  return null;
}

module.exports = { check, parse, exeIndex, base, winPath };

if (require.main === module) {
  const chunks = [];
  process.stdin.on('data', (d) => chunks.push(d));
  process.stdin.on('end', () => {
    try {
      const why = check(JSON.parse(Buffer.concat(chunks).toString('utf8')));
      if (why)
        process.stdout.write(JSON.stringify({ hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: 'deny', permissionDecisionReason: 'Blocked: ' + why } }));
    } catch {
      // Fail open.
    }
    process.exitCode = 0;
  });
}
