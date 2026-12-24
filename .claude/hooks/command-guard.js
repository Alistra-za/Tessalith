// PreToolUse guard (Bash, PowerShell, Edit, Write): denies command and file patterns that broke work in this repo
// (CLAUDE.md, .claude/mistakes/). Each deny says what to do instead. It allows by default, and any error of its own
// allows too, so a bug here never blocks work. A push it can't classify because a git lookup failed asks instead.
// Run: node .claude/hooks/command-guard.js < payload.json
// The rules apply only to commands and files aimed at this repo: the target's nearest `.git` is the main checkout or a
// direct .worktrees/<name> child (a clone nested inside is out). The target is resolved from `git -C`, `cargo --manifest-path` / `-C`, a path operand of Remove-Item, `cd` / Set-Location
// prefixes, then the cwd. An explicit target wins over the cwd in both directions.
// .claude/settings.json runs it for sessions started in the repo. The owner's sessions start in the folder above, so
// his user hook runs a reviewed copy of this file and passes the repo root to `check`.
'use strict';
const { spawnSync } = require('child_process');
const fs = require('fs');
const path = require('path');

// This repo's main checkout: the folder above .claude, or the checkout that holds .worktrees/<name>.
const HOOK_ROOT = path.resolve(__dirname, '..', '..');
const ROOT = HOOK_ROOT.replace(/[\\/]\.worktrees[\\/][^\\/]+$/, '');
// The rules are the main team's. Only a copy in the converter's main checkout or a direct .worktrees/<name> child of
// it is active; a copy anywhere else (the NIF team's converter-nif-* worktrees get this file when main merges into
// nif/*, or a clone nested under the converter) allows everything. The owner's user hook still checks converter
// targets.
const CONVERTER = 'F:\\ai\\dds\\converter';
const sameDir = (a, b) => path.resolve(a).toLowerCase() === path.resolve(b).toLowerCase();
const active = () => sameDir(HOOK_ROOT, CONVERTER) || sameDir(path.dirname(HOOK_ROOT), path.join(CONVERTER, '.worktrees'));

// ---- Parsing --------------------------------------------------------------------------------------------------------

// Marks string literals: quotes, PowerShell here-strings and Bash heredoc bodies. Returns a copy of `s` with each
// literal's inside filled with `x` (lengths kept) plus the body ranges, so separators inside text don't count and a
// heredoc or here-string body is never an argument. A comment (an unquoted `#` that starts a word, to the end of the
// line, in Bash and PowerShell) becomes spaces.
function scan(s, tool) {
  const esc = tool === 'PowerShell' ? '`' : '\\';
  const out = s.split('');
  const bodies = [];
  for (let i = 0; i < s.length; ) {
    let from = i + 1;
    let end = -1;
    let body = false;
    if (s[i] === '#' && (i === 0 || /[\s;|&(]/.test(s[i - 1]))) {
      let e = s.indexOf('\n', i);
      if (e < 0) e = s.length;
      for (let k = i; k < e; k++) out[k] = ' ';
      i = e;
      continue;
    }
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
const PUSH_OK = /^(main|master|release\/.+|nif\/.+|test\/.+)$/;
const TRIPLE = 'x86_64-pc-windows-msvc';

// The checkout `dir` belongs to: the nearest folder at or above it holding `.git` (a folder, or a worktree's file).
function gitTop(dir) {
  for (let d = path.resolve(winPath(dir)); ; d = path.dirname(d)) {
    if (fs.existsSync(path.join(d, '.git'))) return d;
    if (path.dirname(d) === d) return null;
  }
}

// Whether `dir` is in the repo at `root`: its checkout is `root` or a direct `root/.worktrees/<name>` child. A folder
// under the converter holding its own `.git` (a nested clone) is not; neither is `converter-nif-p1`.
function inRepo(dir, root) {
  const top = gitTop(dir);
  if (!top) return false;
  const r = path.resolve(winPath(root));
  return sameDir(top, r) || sameDir(path.dirname(top), path.join(r, '.worktrees'));
}

class GitFail extends Error {}

// Output of a read-only git lookup in `dir`, or null for git's quiet "not found" (exit 1 with no message: an unset
// config key, a detached HEAD). Any other failure throws GitFail with git's own message.
function gitOut(dir, args) {
  const r = spawnSync('git', ['-C', dir, ...args], { encoding: 'utf8', timeout: 3000, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] });
  if (r.status === 0) return r.stdout.trim();
  const err = String(r.stderr || '').trim();
  if (r.status === 1 && !err) return null;
  throw new GitFail(`\`git -C ${dir} ${args.join(' ')}\` failed: ${err || r.error?.message || `exit ${r.status}`}`);
}

// What a short ref name is in `dir`: 'tag' or 'branch' ('branch' when neither exists: a new branch on the remote).
function refKind(dir, name) {
  if (/^refs\/tags\//.test(name)) return 'tag';
  if (/^refs\/heads\//.test(name)) return 'branch';
  const list = (gitOut(dir, ['for-each-ref', '--format=%(refname)', `refs/heads/${name}`, `refs/tags/${name}`]) || '').split(/\r?\n/);
  if (list.includes(`refs/heads/${name}`)) return 'branch';
  if (list.includes(`refs/tags/${name}`)) return 'tag';
  return 'branch';
}

// Why a push is denied, or null. Options are read first, so their order doesn't matter. A bare push resolves its
// remote as git does (branch.<b>.pushRemote, remote.pushDefault, branch.<b>.remote, origin), then that remote's push
// refspecs, else push.default. Throws GitFail when a lookup fails.
function checkPush(args, dir) {
  const withValue = new Set(['-o', '--push-option', '--receive-pack', '--exec']);
  const pos = [];
  let tags = false;
  let dry = false;
  let every = null;
  let repo = null;
  let afterDashes = false;
  for (let i = 0; i < args.length; i++) {
    const t = args[i].v;
    if (!afterDashes && t === '--') { afterDashes = true; continue; }
    if (!afterDashes && t.startsWith('-')) {
      if (t === '--repo') { repo = args[++i]?.v || null; continue; }
      if (t.startsWith('--repo=')) { repo = t.slice(7); continue; }
      if (withValue.has(t)) { i++; continue; }
      if (t === '--dry-run' || (/^-[a-zA-Z]+$/.test(t) && t.includes('n'))) dry = true;
      else if (t === '--all' || t === '--mirror' || t === '--branches') every = 'it pushes every branch';
      else if (t === '--tags') tags = true;
      continue;
    }
    pos.push(t);
  }
  if (dry) return null;
  if (every) return every;
  if (pos.length > 1) return checkRefs(pos.slice(1), dir);
  if (tags) return null;
  const cur = gitOut(dir, ['symbolic-ref', '--short', '-q', 'HEAD']);
  const cfg = (k) => gitOut(dir, ['config', '--get', k]);
  const remote = pos[0] || repo || (cur && cfg(`branch.${cur}.pushRemote`)) || cfg('remote.pushDefault') || (cur && cfg(`branch.${cur}.remote`)) || 'origin';
  const configured = gitOut(dir, ['config', '--get-all', `remote.${remote}.push`]);
  if (configured) return checkRefs(configured.split(/\r?\n/).filter(Boolean), dir);
  if (!cur) return null; // detached HEAD: git refuses a bare push
  const mode = (cfg('push.default') || 'simple').toLowerCase();
  if (mode === 'nothing') return null;
  if (mode === 'matching') return 'with `push.default=matching` it pushes every branch that has a same-named remote branch';
  if (mode === 'upstream' || mode === 'tracking') return checkRefs([`${cur}:${cfg(`branch.${cur}.merge`) || cur}`], dir);
  return checkRefs([cur], dir); // current, simple (simple refuses an upstream of another name)
}

function checkRefs(refs, dir) {
  for (let i = 0; i < refs.length; i++) {
    if (refs[i] === 'tag') { i++; continue; } // `git push origin tag <name>`
    const r = refs[i].replace(/^\+/, '');
    if (r === ':') return '`:` pushes every branch that has a same-named remote branch';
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

const deny = (reason) => reason && { decision: 'deny', reason };

// A git command's decision, or null. Its target is `git -C` resolved from `dir`; nothing (no git lookup either) runs
// unless that target is in the repo.
// shortcut: `--git-dir`, `--work-tree` (they move the target) and `-c` / `--config-env` (they change the config a
// push lookup reads) are not followed. A command carrying one asks instead when a rule would fire on it, and a push
// carrying one always asks. Follow them if these asks become frequent.
function checkGit(toks, ei, dir, root) {
  let i = ei + 1;
  let gdir = dir;
  const unfollowed = [];
  for (; i < toks.length; i++) {
    const t = toks[i].v;
    if (t === '-C') { gdir = path.resolve(gdir, winPath(toks[++i]?.v || '.')); continue; }
    if (t === '-c' || t === '--git-dir' || t === '--work-tree' || t === '--config-env') { unfollowed.push(t); i++; continue; }
    if (/^--(git-dir|work-tree|config-env)=/.test(t)) { unfollowed.push(t.slice(0, t.indexOf('='))); continue; }
    if (t === '--namespace') { i++; continue; }
    if (t.startsWith('-')) continue;
    break;
  }
  const sub = toks[i]?.v;
  const args = toks.slice(i + 1);
  if (unfollowed.length) {
    const moved = unfollowed.some((o) => o === '--git-dir' || o === '--work-tree');
    if (!moved && !inRepo(gdir, root)) return null;
    const r = sub === 'push' ? 'it may push a feature branch' : checkGitSub(sub, args, gdir);
    if (!r) return null;
    const why = typeof r === 'string' ? r : r.reason;
    return { decision: 'ask', reason: `The guard doesn't follow \`${[...new Set(unfollowed)].join('`, `')}\`, so it can't tell which repo or config this git command uses. Without it the rule would say: ${why}` };
  }
  if (!inRepo(gdir, root)) return null;
  const r = checkGitSub(sub, args, gdir);
  return r && (typeof r === 'string' ? deny(r) : r);
}

// Why removing the worktree `arg` would lose a plan's gitignored workspace (.superpowers/sdd/<plan>), or null. Every
// file must already sit in the main checkout at the same size. The hook runs before the command, so a copy chained in
// front of the remove does not count.
// shortcut: only `git worktree remove` is checked, not a Remove-Item / rm of the folder. Add those if one loses a workspace.
function uncopiedWorkspace(tok, gdir) {
  if (!tok) return null;
  const arg = tok.v;
  if (!/^'[^']*'$/.test(tok.raw) && /[$`]/.test(arg)) return 'Write the worktree path out in `git worktree remove`: the guard can\'t check a variable for a plan workspace that was not copied.';
  const top = gitTop(gdir);
  if (!top) return null;
  const main = top.replace(/[\\/]\.worktrees[\\/][^\\/]+$/i, '');
  // git matches a bare name to a worktree before it reads it as a path.
  const named = /^[^.\\/][^\\/]*$/.test(arg) ? [path.join(main, '.worktrees', arg)] : [];
  const wt = [...named, path.resolve(gdir, winPath(arg))].find((d) => fs.existsSync(d));
  if (!wt || sameDir(wt, main)) return null;
  const from = path.join(wt, '.superpowers', 'sdd');
  const to = path.join(main, '.superpowers', 'sdd');
  if (!fs.existsSync(from)) return null;
  const size = (f) => fs.statSync(f, { throwIfNoEntry: false })?.size;
  const missing = [];
  const walk = (rel) => {
    let entries = [];
    try { entries = fs.readdirSync(path.join(from, rel), { withFileTypes: true }); } catch { return; } // a test's leftover folder can be unreadable, and then it can't be copied either
    for (const e of entries) {
      const f = path.join(rel, e.name);
      if (e.isDirectory()) walk(f);
      else if (e.isFile() && size(path.join(from, f)) !== size(path.join(to, f))) missing.push(f);
    }
  };
  walk('');
  if (!missing.length) return null;
  return `This worktree holds a plan workspace (ledger, reports, reviews) that is not in the main checkout: ${missing.length} file(s), first \`${missing[0]}\`. Copy it in a command of its own, then remove the worktree: \`cp -r ${from.replace(/\\/g, '/')}/* ${to.replace(/\\/g, '/')}/\`.`;
}

function checkGitSub(sub, args, gdir) {
  if (sub === 'add') {
    const ops = [];
    let update = false;
    let all = false;
    let dashes = false;
    for (const a of args) {
      const t = a.v;
      if (!dashes && t === '--') { dashes = true; continue; }
      if (!dashes && t.startsWith('--')) {
        if (t === '--intent-to-add' || t === '--dry-run') return null; // stages nothing
        if (t === '--all' || t === '--no-ignore-removal') all = true;
        if (t === '--update') update = true;
        continue;
      }
      if (!dashes && t.length > 1 && t.startsWith('-')) {
        for (const ch of t.slice(1)) {
          if (ch === 'N' || ch === 'n') return null; // -N intent-to-add, -n dry run
          if (ch === 'A') all = true;
          if (ch === 'u') update = true;
        }
        continue;
      }
      ops.push(t);
    }
    if (all) return STAGE;
    // The whole tree: `.`, `./`, `.\`, `:/`, `:`, `*`.
    if (ops.some((t) => /^(\.|:|\*)$/.test(t.replace(/[\\/]+$/, '')))) return STAGE;
    if (update && ops.length === 0) return STAGE;
    return null;
  }
  if (sub === 'commit') {
    const valueLong = /^--(message|file|reuse-message|reedit-message|author|date|template|fixup|squash|trailer|cleanup|pathspec-from-file)$/;
    for (let k = 0; k < args.length; k++) {
      const t = args[k].v;
      if (t === '--') break;
      if (t === '--all') return COMMIT_ALL;
      if (valueLong.test(t)) { k++; continue; }
      if (/^-[a-zA-Z]/.test(t)) {
        // A cluster, letter by letter up to the first value-taking letter (`-am"msg"`, `-amFix`).
        for (let c = 1; c < t.length; c++) {
          const ch = t[c];
          if ('mFCct'.includes(ch)) { if (c === t.length - 1) k++; break; } // takes a value: the rest or the next token
          if ('Su'.includes(ch)) break; // an optional value, attached only (-S<keyid>, -u<mode>)
          if (ch === 'a') return COMMIT_ALL;
        }
      }
    }
    return null;
  }
  if (sub === 'push') {
    let why;
    try {
      why = checkPush(args, gdir);
    } catch (e) {
      if (!(e instanceof GitFail)) throw e;
      return { decision: 'ask', reason: `Could not tell whether this push sends a feature branch (feature branches are never pushed): ${e.message}` };
    }
    return why && `Feature branches are never pushed (${why}). Push \`main\` after a merge, a \`release/*\` or \`nif/*\` branch, or a tag; \`--dry-run\` is fine. If the owner asked for this push, ask him to run it.`;
  }
  if (sub === 'worktree' && args[0]?.v === 'remove') {
    if (args.slice(1).some((a) => !a.v.startsWith('-') && KEEP.test(a.v))) return KEPT;
    const lost = uncopiedWorkspace(args.slice(1).find((a) => !a.v.startsWith('-')), gdir);
    if (lost) return lost;
  }
  if (sub === 'branch' && args.some((a) => a.v === '--delete' || /^-[a-zA-Z]*[dD][a-zA-Z]*$/.test(a.v))) {
    if (args.some((a) => !a.v.startsWith('-') && KEEP.test(a.v))) return KEPT;
  }
  return null;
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

// The folder a cargo command works on: `-C <dir>`, then the folder of `--manifest-path <file>`, else `dir`.
function cargoTarget(toks, ei, dir) {
  let d = dir;
  for (let i = ei + 1; i < toks.length; i++) {
    const t = toks[i].v;
    if (t === '--') break;
    if (t === '-C' && toks[i + 1]) { d = path.resolve(d, winPath(toks[++i].v)); continue; }
    const m = t === '--manifest-path' ? toks[++i]?.v : t.startsWith('--manifest-path=') ? t.slice(16) : null;
    if (m) return path.dirname(path.resolve(d, winPath(m)));
  }
  return d;
}

// The repo command rules. `cwd` is where the command starts; `cd` / Set-Location in it moves that. A rule applies
// only when the command's target (see the header) is in the repo at `root`. Returns { decision, reason } or null;
// a deny anywhere beats an ask.
function checkCommand(tool, cmd, cwd, root) {
  let dir = path.resolve(winPath(cwd || process.cwd()));
  const stack = [];
  let ask = null;
  for (const stmt of parse(cmd, tool)) {
    const first = stmt[0];
    const fi = exeIndex(first);
    const verb = fi >= 0 ? first[fi].v.toLowerCase() : '';
    if (/^(cd|set-location|sl|chdir|pushd|push-location)$/.test(verb)) {
      const p = first.slice(fi + 1).find((t) => !t.v.startsWith('-'));
      if (/^(pushd|push-location)$/.test(verb)) stack.push(dir);
      if (p) dir = path.resolve(dir, winPath(p.v));
      continue;
    }
    if (/^(popd|pop-location)$/.test(verb)) {
      if (stack.length) dir = stack.pop();
      continue;
    }
    for (let si = 0; si < stmt.length; si++) {
      const toks = stmt[si];
      const ei = exeIndex(toks);
      if (ei < 0) continue;
      const exe = base(toks[ei].raw);
      let why = null;
      if (exe === 'git') {
        const r = checkGit(toks, ei, dir, root);
        if (r?.decision === 'deny') return r;
        if (r) ask = ask || r;
        continue;
      }
      if (exe === 'cargo') {
        if (inRepo(cargoTarget(toks, ei, dir), root)) why = checkCargo(stmt, si, ei);
      } else if (/^(py|python3?(\.\d+)?)$/.test(exe)) {
        const { script, utf8 } = pythonScript(toks, ei);
        if (script && base(script) === 'decisions-archive.py' && !utf8 && (inRepo(dir, root) || inRepo(path.resolve(dir, winPath(script)), root)))
          why = 'Run it as `py -3.13 -I -B -X utf8 tools/decisions-archive.py ...`: without `-X utf8` it crashes on cp1252 printing a failure, and `-I` ignores PYTHONIOENCODING.';
      } else if (exe === 'sed') {
        if (inRepo(dir, root)) why = checkSed(toks, ei);
      } else if (/^(remove-item|ri|rm|rmdir|rd|del|erase)$/.test(exe)) {
        if (toks.slice(ei + 1).some((t) => !t.v.startsWith('-') && KEEP.test(t.v) && inRepo(path.resolve(dir, winPath(t.v)), root))) why = KEPT;
      }
      if (why) return deny(why);
    }
  }
  return ask;
}

function checkFile(input, root) {
  const raw = String(input.tool_input?.file_path || input.tool_input?.notebook_path || '');
  if (!raw) return null;
  const p = path.resolve(winPath(input.cwd || process.cwd()), winPath(raw)); // a relative path is the payload cwd's
  if (/encoders-sys[\\/]vendor[\\/].*\.ispc$/i.test(p) && inRepo(p, root))
    return deny('Vendored `.ispc` sources take byte edits only: the Edit and Write tools strip trailing whitespace from untouched upstream lines. Use a `py -3.13 -I` byte script that asserts one match per hunk and keeps CRLF, then update vendor/SHA256SUMS.');
  return null;
}

// Returns { decision: 'deny' | 'ask', reason } or null to allow. `root` is the repo the rules belong to: this
// checkout's main folder by default; the owner's user hook passes it explicitly.
function check(input, root = ROOT) {
  const tool = input.tool_name;
  if (tool === 'Bash' || tool === 'PowerShell') return checkCommand(tool, String(input.tool_input?.command || ''), input.cwd, root);
  if (tool === 'Edit' || tool === 'Write' || tool === 'MultiEdit' || tool === 'NotebookEdit') return checkFile(input, root);
  return null;
}

module.exports = { check, inRepo, parse, exeIndex, base, winPath };

if (require.main === module) {
  const chunks = [];
  process.stdin.on('data', (d) => chunks.push(d));
  process.stdin.on('end', () => {
    try {
      const r = active() && check(JSON.parse(Buffer.concat(chunks).toString('utf8')));
      if (r)
        process.stdout.write(JSON.stringify({ hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: r.decision, permissionDecisionReason: (r.decision === 'deny' ? 'Blocked: ' : '') + r.reason } }));
    } catch {
      // Fail open.
    }
    process.exitCode = 0;
  });
}
