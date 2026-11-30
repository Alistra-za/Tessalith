// PreToolUse guard (Bash, PowerShell, Edit, Write): denies command and file patterns that broke work in this repo
// (CLAUDE.md, .claude/mistakes/). Each deny says what to do instead. It allows by default, and any error of its own
// allows too, so a bug here never blocks work. Run: node .claude/hooks/command-guard.js < payload.json
// .claude/settings.json runs it for sessions started in the repo. The owner's sessions start in the folder above, so
// his user-scope hook requires this file from the main checkout; keep check(input) and setShell exported.
'use strict';
const { execFileSync } = require('child_process');

// The escape character inside double quotes: backslash in Bash, backtick in PowerShell ("F:\x\" is a whole string there).
let ESC = '\\';

// Fill the inside of quoted strings (PowerShell here-strings too) with `x`, so separators, spaces and flags inside a
// message don't count and a quoted string stays one token. Lengths are kept: an index into the result is an index
// into the original.
function blankQuotes(s) {
  const out = s.split('');
  let i = 0;
  while (i < s.length) {
    let end = -1;
    const here = ESC === '\\' && s[i] === '<' ? /^<<-?[ \t]*(['"]?)([A-Za-z_]\w*)\1[^\n]*\n/.exec(s.slice(i)) : null;
    if (here) {
      // A Bash heredoc: its body is data up to the line that holds only the marker.
      const bodyStart = i + here[0].length - 1;
      const close = new RegExp(`\\n[ \\t]*${here[2]}[ \\t]*\\r?(\\n|$)`).exec(s.slice(bodyStart));
      end = close ? bodyStart + close.index + 1 : s.length;
      for (let k = bodyStart; k < end; k++) out[k] = 'x';
      i = end;
      continue;
    } else if (s[i] === '@' && (s[i + 1] === "'" || s[i + 1] === '"') && /^\r?\n/.test(s.slice(i + 2))) {
      const close = s.indexOf('\n' + s[i + 1] + '@', i + 2);
      end = close < 0 ? s.length - 1 : close + 2;
    } else if (s[i] === "'") {
      end = s.indexOf("'", i + 1);
      if (end < 0) end = s.length - 1;
    } else if (s[i] === '"') {
      let j = i + 1;
      while (j < s.length && s[j] !== '"') j += s[j] === ESC ? 2 : 1;
      end = Math.min(j, s.length - 1);
    }
    if (end < 0) { i++; continue; }
    for (let k = i + 1; k < end; k++) out[k] = 'x';
    i = end + 1;
  }
  return out.join('');
}

// Statements (split on newlines, ; && || and a lone &), each a list of pipeline stages; text comes from the original.
function statements(cmd) {
  const b = blankQuotes(cmd);
  const result = [];
  let start = 0;
  const push = (end) => {
    const stages = [];
    let s0 = start;
    for (let k = start; k <= end; k++) {
      if (k === end || (b[k] === '|' && b[k + 1] !== '|' && b[k - 1] !== '|')) {
        if (cmd.slice(s0, k).trim()) stages.push(cmd.slice(s0, k));
        s0 = k + 1;
      }
    }
    if (stages.length) result.push(stages);
  };
  for (let k = 0; k < b.length; k++) {
    const two = b.slice(k, k + 2);
    if (two === '&&' || two === '||') { push(k); start = k + 2; k++; continue; }
    if (b[k] === '\n' || b[k] === ';' || (b[k] === '&' && b[k - 1] !== '>' && b[k + 1] !== '>' && b[k - 1] !== '2')) {
      push(k); start = k + 1;
    }
  }
  push(b.length);
  return result;
}

// Tokens of one stage: quoted strings stay whole (with their quotes), the rest splits on white space.
function tokens(stage) {
  const b = blankQuotes(stage);
  const out = [];
  const re = /\S+/g;
  let m;
  while ((m = re.exec(b))) out.push(stage.slice(m.index, m.index + m[0].length));
  // Drop the call operator and redirections (`2>&1`, `> file`, `*>$null`), which are no arguments.
  const kept = [];
  for (let k = 0; k < out.length; k++) {
    const t = out[k];
    if (t === '&') continue;
    if (/^(\d|\*)?(>>?|<)(&\d)?$/.test(t)) { k++; continue; }
    if (/^(\d|\*)?(>>?|<)/.test(t)) continue;
    kept.push(t);
  }
  return kept;
}

const unquote = (t) => t.replace(/^@?(['"])([\s\S]*?)\1@?$/, '$2');
// Git Bash spells F:\x as /f/x; git.exe and path.resolve want the drive form.
const winPath = (p) => p.replace(/^\/([a-z])(\/|$)/i, '$1:/');
const exe = (t, name) => new RegExp(`(^|[\\\\/])${name}(\\.exe)?$`, 'i').test(unquote(t));

// git's global options, then the subcommand and its arguments.
function gitCall(toks) {
  const g = toks.findIndex((t) => exe(t, 'git'));
  if (g < 0) return null;
  let dir = null;
  let i = g + 1;
  for (; i < toks.length; i++) {
    const t = toks[i];
    if (t === '-C') { dir = unquote(toks[++i] || ''); continue; }
    if (t === '-c' || t === '--git-dir' || t === '--work-tree') { i++; continue; }
    if (t.startsWith('-')) continue;
    break;
  }
  if (i >= toks.length) return null;
  return { dir, sub: toks[i], args: toks.slice(i + 1) };
}

function cargoCall(toks) {
  const c = toks.findIndex((t) => exe(t, 'cargo'));
  if (c < 0) return null;
  const rest = toks.slice(c + 1).filter((t) => !/^\+/.test(t));
  return { sub: rest[0], args: rest.slice(1) };
}

// Parked worktrees the owner keeps: a path or branch that ends in one of these names.
const KEEP = /(plain-normal-pbr|review-e-problems)[\\/]?$/i;

const PUSH_OK =/^(main|master|release\/.+|nif\/.+)$/;

function currentBranch(dir) {
  try {
    return execFileSync('git', ['-C', dir, 'symbolic-ref', '--short', '-q', 'HEAD'], { encoding: 'utf8', timeout: 3000, windowsHide: true }).trim();
  } catch {
    return null;
  }
}

function checkPush(args, dir) {
  const flagsWithValue = new Set(['-o', '--push-option', '--repo', '--receive-pack', '--exec']);
  const pos = [];
  let tagsOnly = false;
  for (let i = 0; i < args.length; i++) {
    const t = unquote(args[i]);
    if (flagsWithValue.has(t)) { i++; continue; }
    if (t === '--all' || t === '--mirror' || t === '--branches') return 'it pushes every branch';
    if (t === '--tags') tagsOnly = true;
    if (t.startsWith('-')) continue;
    pos.push(t);
  }
  let refs = pos.slice(1);
  if (refs.length === 0) {
    if (tagsOnly) return null;
    const b = currentBranch(dir);
    if (!b) return null;
    refs = [b];
  }
  for (let r of refs) {
    r = r.replace(/^\+/, '');
    let dst = r.includes(':') ? r.slice(r.indexOf(':') + 1) : r;
    if (dst === 'HEAD' || dst === '') {
      const b = currentBranch(dir);
      if (!b) continue;
      dst = b;
    }
    if (/^refs\/tags\//.test(dst) || /^v\d/.test(dst)) continue;
    dst = dst.replace(/^refs\/heads\//, '');
    if (!PUSH_OK.test(dst)) return `\`${dst}\` is a feature branch`;
  }
  return null;
}

// The repo-generic command rules. `cwd` is where the command starts; `cd` / Set-Location in it moves that.
function checkCommand(tool, cmd, cwd) {
  ESC = tool === 'PowerShell' ? '`' : '\\';
  const path = require('path');
  let dir = winPath(cwd || process.cwd());
  for (const stages of statements(cmd)) {
    const first = tokens(stages[0]);
    if (first.length >= 2 && /^(cd|set-location|sl|pushd|chdir)$/i.test(first[0])) {
      const p = winPath(unquote(first.find((t, k) => k > 0 && !t.startsWith('-')) || ''));
      if (p) dir = path.resolve(dir, p);
    }
    for (let si = 0; si < stages.length; si++) {
      const toks = tokens(stages[si]);
      const git = gitCall(toks);
      if (git) {
        const a = git.args.map(unquote);
        if (git.sub === 'add' && !a.some((t) => t === '-N' || t === '--intent-to-add') && a.some((t) => t === '.' || t === './' || t === '--all' || /^-[a-zA-Z]*A[a-zA-Z]*$/.test(t)))
          return 'Stage explicit paths: `git add <path> <path>`. `git add -A`, `--all` and `.` pick up other sessions\' files and scratch output.';
        if (git.sub === 'commit' && a.some((t) => t === '--all' || /^-[b-zA-Z]*a[a-zA-Z]*$/.test(t)))
          return 'Stage explicit paths with `git add <path>` and commit without `-a` / `--all`: it commits every modified tracked file, other sessions\' edits included.';
        if (git.sub === 'push') {
          const why = checkPush(git.args, git.dir ? path.resolve(dir, winPath(git.dir)) : dir);
          if (why) return `Feature branches are never pushed (${why}). Push \`main\` after a merge, a \`release/*\` or \`nif/*\` branch, or a tag. If the owner asked for this push, ask him to run it.`;
        }
        if (tool === 'PowerShell' && (git.sub === 'commit' || git.sub === 'merge')) {
          for (let k = 0; k < git.args.length; k++) {
            const t = git.args[k];
            const val = t === '-m' || t === '--message' ? git.args[k + 1] || '' : /^(-m|--message=)['"@]/.test(t) ? t.replace(/^(-m|--message=)/, '') : null;
            // A here-string (@'...'@) passes intact; a quoted string spanning lines is what failed.
            if (val !== null && !/^@['"]/.test(val) && /\n/.test(val))
              return `A quoted multi-line \`git ${git.sub} -m\` fails in PowerShell. Use a here-string (\`-m @'\` ... \`'@\`) or write the message to a file and use \`git ${git.sub} -F <file>\`.`;
          }
        }
      }
      const plain = toks.map(unquote);
      if (plain.some((t) => KEEP.test(t))) {
        const sub = git ? [git.sub, ...git.args.map(unquote).filter((t) => !t.startsWith('-'))] : [];
        const gitRemoves = git && ((sub[0] === 'worktree' && sub[1] === 'remove') || (sub[0] === 'branch' && git.args.some((t) => /^-[a-zA-Z]*[dD]/.test(t) || t === '--delete')));
        if (gitRemoves || /^(remove-item|ri|rm|rmdir|rd|del)$/i.test(plain[0]))
          return 'The worktrees `.worktrees/plain-normal-pbr` and `.worktrees/review-e-problems` and their branches stay until the owner says to remove them.';
      }
      const cargo = cargoCall(toks);
      if (cargo && (cargo.sub === 'test' || cargo.sub === 'nextest')) {
        const later = stages.slice(si + 1).map(tokens);
        if (later.some((t) => t.length && (/^head$/i.test(t[0]) || (/^(select|select-object)$/i.test(t[0]) && t.some((x) => /^-f(i(r(s(t)?)?)?)?$/i.test(x))))))
          return 'Never pipe test output into head / Select-Object -First: truncated output has been mistaken for a pass. Capture it to a file and read the `test result:` lines.';
        const dd = cargo.args.indexOf('--');
        if (dd >= 0 && cargo.args.slice(dd + 1).includes('--no-fail-fast'))
          return '`--no-fail-fast` is a cargo flag: put it before `--`. After `--` the test binary rejects it once the whole build has run.';
      }
      if (cargo && cargo.sub === 'clean' && !cargo.args.some((t) => t === '--target' || t.startsWith('--target=')))
        return '`cargo clean` misses the real build folder here: `.cargo/config.toml` sets the target triple, so pass `--target x86_64-pc-windows-msvc` too.';
      if (toks.some((t) => /decisions-archive\.py$/i.test(unquote(t))) && /^(py|python3?)(\.exe)?$/i.test(unquote(toks[0]))) {
        const xi = toks.findIndex((t, k) => t === '-X' && /^utf-?8$/i.test(toks[k + 1] || ''));
        if (xi < 0 && !toks.some((t) => /^-Xutf-?8$/i.test(t)))
          return 'Run it as `py -3.13 -I -B -X utf8 tools/decisions-archive.py ...`: without `-X utf8` it crashes on cp1252 printing a failure, and `-I` ignores PYTHONIOENCODING.';
      }
      if (exe(toks[0] || '', 'sed') && toks.some((t) => t === '--in-place' || /^-[a-zA-Z]*i/.test(t) || t.startsWith('--in-place=')))
        return '`sed -i` rewrites CRLF files to LF here. Edit with the Edit tool, or a `py -3.13 -I` script that reads and writes bytes, keeps CRLF and asserts each match count.';
    }
  }
  return null;
}

function checkFile(input) {
  const p = String(input.tool_input?.file_path || input.tool_input?.notebook_path || '');
  if (/encoders-sys[\\/]vendor[\\/].*\.ispc$/i.test(p))
    return 'Vendored `.ispc` sources take byte edits only: the Edit and Write tools strip trailing whitespace from untouched upstream lines. Use a `py -3.13 -I` byte script that asserts one match per hunk and keeps CRLF, then update vendor/SHA256SUMS.';
  return null;
}

// Returns a deny reason, or null to allow.
function check(input) {
  const tool = input.tool_name;
  if (tool === 'Bash' || tool === 'PowerShell') return checkCommand(tool, String(input.tool_input?.command || ''), input.cwd);
  if (tool === 'Edit' || tool === 'Write' || tool === 'MultiEdit' || tool === 'NotebookEdit') return checkFile(input);
  return null;
}

function deny(reason) {
  process.stdout.write(JSON.stringify({ hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: 'deny', permissionDecisionReason: 'Blocked: ' + reason } }));
}

const setShell = (tool) => { ESC = tool === 'PowerShell' ? '`' : '\\'; };

module.exports = { check, checkCommand, setShell, statements, tokens, unquote, winPath, deny };

if (require.main === module) {
  const chunks = [];
  process.stdin.on('data', (d) => chunks.push(d));
  process.stdin.on('end', () => {
    try {
      const why = check(JSON.parse(Buffer.concat(chunks).toString('utf8')));
      if (why) deny(why);
    } catch {
      // Fail open.
    }
    process.exitCode = 0;
  });
}
