<#
Self-check for tools/release-notes.ps1: runs it on fixed notes in both formats and compares the exact output.
Prints each mismatch and exits 1, or exits 0 when every case matches. CI and tools/gate.ps1 run it.

  pwsh tools/release-notes.tests.ps1
#>
$ErrorActionPreference = 'Stop'
$script = Join-Path $PSScriptRoot 'release-notes.ps1'
$tmp = Join-Path ([IO.Path]::GetTempPath()) "release-notes-tests-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $tmp | Out-Null
$failures = 0
$n = 0

# Runs the script on "## 9.9.9" plus $Md and returns the notes it wrote, without the final newline.
# An empty $Format leaves -Format off, so the script's default applies.
function Convert-Notes([string]$Md, [string]$Format) {
    $script:n++
    $in = Join-Path $tmp "in$script:n.md"
    $out = Join-Path $tmp "out$script:n.md"
    [IO.File]::WriteAllText($in, "## 9.9.9`n$Md", [Text.UTF8Encoding]::new($false))
    $extra = if ($Format) { @{ Format = $Format } } else { @{} }
    & $script -Version 9.9.9 -Out $out -Path $in @extra
    $script:lastBytes = [IO.File]::ReadAllBytes($out)
    $text = [IO.File]::ReadAllText($out)
    if (-not $text.EndsWith("`n")) { return "<no final newline> $text" }
    $text.Substring(0, $text.Length - 1)
}

function Check([string]$Name, [string]$Md, [string]$Expected, [string]$Format = 'bbcode') {
    $got = Convert-Notes $Md $Format
    if ([string]::Equals($got, $Expected, [StringComparison]::Ordinal)) { "ok   $Name"; return }
    $script:failures++
    "FAIL $Name`n--- expected`n$Expected`n--- got`n$got`n---"
}

try {
    Check 'bold' 'a **x** b' 'a [b]x[/b] b'
    Check 'italic star and underscore' 'a *x* and _y_ b' 'a [i]x[/i] and [i]y[/i] b'
    Check 'underscore inside a word is not italic' 'snake_case_name and 2*3*4' 'snake_case_name and 2*3*4'
    Check 'code span' 'use `x` here' 'use [font=Courier New]x[/font] here'
    # A "[" inside a code span gets a zero-width space after it, so Nexus shows a literal tag instead of reading it.
    $z = [string][char]0x200B
    Check 'no conversion inside code' 'a `**x** _y_ [t](u) https://e.com` b' "a [font=Courier New]**x** _y_ [${z}t](u) https://e.com[/font] b"
    Check 'brackets in code are shown, not read' 'use `[b]x[/b]` here' "use [font=Courier New][${z}b]x[${z}/b][/font] here"
    $repo = 'https://github.com/Alistra-za/Tessalith/blob/main/'
    Check 'relative link with fragment' '[set filter](docs/wiki/GUI-Problems.md#narrowing-the-list)' "[url=${repo}docs/wiki/GUI-Problems.md#narrowing-the-list]set filter[/url]"
    Check 'relative link with ./' '[a](./README.md)' "[url=${repo}README.md]a[/url]"
    Check 'absolute link stays' '[a](https://e.org/x#y)' '[url=https://e.org/x#y]a[/url]'
    Check 'link with balanced parentheses' '[guide](https://example.org/Foo_(bar))' '[url=https://example.org/Foo_(bar)]guide[/url]'
    Check 'bare url with balanced parentheses' 'See https://example.org/Foo_(bar).' 'See [url]https://example.org/Foo_(bar)[/url].'
    Check 'link with nested parentheses' '[guide](https://e.org/a(b(c)d)e)' '[url=https://e.org/a(b(c)d)e]guide[/url]'
    Check 'bare url with nested parentheses' 'See https://e.org/a(b(c)d)e now' 'See [url]https://e.org/a(b(c)d)e[/url] now'
    Check 'bare url keeps a trailing underscore' 'https://e.org/build_' '[url]https://e.org/build_[/url]'
    Check 'bare url keeps an asterisk in the path' 'https://e.org/a*b' '[url]https://e.org/a*b[/url]'
    Check 'protocol-relative link keeps its host' '[guide](//example.org/manual)' '[url=https://example.org/manual]guide[/url]'
    Check 'index in code is unchanged' 'use `items[0]` here' 'use [font=Courier New]items[0][/font] here'
    Check 'bare url after a closed italic keeps its underscore' '_done_ https://e.org/build_' '[i]done[/i] [url]https://e.org/build_[/url]'
    Check 'bold closes right after a bare url' '**See https://e.org/x**—then continue' '[b]See [url]https://e.org/x[/url][/b]—then continue'
    Check 'bold closes after a url ending in underscore' '**See https://e.org/build_**' '[b]See [url]https://e.org/build_[/url][/b]'
    Check 'underscore before a parenthesis stays in the url' '_See https://en.wikipedia.org/wiki/Normal_(geometry) for background._' '[i]See [url]https://en.wikipedia.org/wiki/Normal_(geometry)[/url] for background.[/i]'
    Check 'underscore closes before an em dash' '_See https://e.org/x_—then continue' '[i]See [url]https://e.org/x[/url][/i]—then continue'
    Check 'underscore closes before an en dash' '_See https://e.org/x_–then continue' '[i]See [url]https://e.org/x[/url][/i]–then continue'
    Check 'underscore closes before a hyphen' '_See https://e.org/x_-then continue' '[i]See [url]https://e.org/x[/url][/i]-then continue'
    Check 'index expression in code is unchanged' 'use `items[index + 1]` here' 'use [font=Courier New]items[index + 1][/font] here'
    Check 'list marker in code is escaped' "- use ``[*]`` here" "[list]`n[*]use [font=Courier New][${z}*][/font] here`n[/list]"
    Check 'bare url in parentheses' '(see https://e.org/x)' '(see [url]https://e.org/x[/url])'
    Check 'bare url inside bold' '**See https://example.org/x**' '[b]See [url]https://example.org/x[/url][/b]'
    Check 'bare url inside italic' '_see https://e.org/x_' '[i]see [url]https://e.org/x[/url][/i]'
    Check 'numbered list across a blank line' "1. First`n`n2. Second" "[list=1]`n[*]First`n[*]Second`n[/list]"
    Check 'link' 'see [the page](https://e.com/a_b_c) now' 'see [url=https://e.com/a_b_c]the page[/url] now'
    Check 'bare url' 'Full changelog: https://e.com/x_y.md' 'Full changelog: [url]https://e.com/x_y.md[/url]'
    Check 'bare url keeps no trailing full stop' 'See https://e.com/x.' 'See [url]https://e.com/x[/url].'
    Check 'literal brackets stay' 'a [x] and [y] b' 'a [x] and [y] b'
    Check 'plain paragraphs and blank lines' "One.`n`nTwo **b**." "One.`n`nTwo [b]b[/b]."
    Check 'heading 1 and 2' "# H1`n## H2" "[size=4][b]H1[/b][/size]`n[size=4][b]H2[/b][/size]"
    Check 'heading 3' '### H3 `c`' '[size=3][b]H3 [font=Courier New]c[/font][/b][/size]'
    Check 'bullet list' "- a`n- **b** c" "[list]`n[*]a`n[*][b]b[/b] c`n[/list]"
    Check 'nested list' "- a`n  - a1`n  - a2`n    - deep`n- b" `
        "[list]`n[*]a`n[list]`n[*]a1`n[*]a2`n[list]`n[*]deep`n[/list]`n[/list]`n[*]b`n[/list]"
    Check 'numbered list' "1. one`n2. two" "[list=1]`n[*]one`n[*]two`n[/list]"
    Check 'numbered list with nested bullets' "1. one`n   - x`n2. two" "[list=1]`n[*]one`n[list]`n[*]x`n[/list]`n[*]two`n[/list]"
    Check 'list then paragraph' "- a`n`nText" "[list]`n[*]a`n[/list]`n`nText"
    Check 'list closed at end of notes' "Text`n- a" "Text`n[list]`n[*]a`n[/list]"

    $notes320 = @'
- **Faster Kaiser mips:** about 2.2 times as fast on one thread and 3.8 times as fast across six.
- **Faster, better BC6H** (HDR sky and PBR emissive): about 1.8 times as fast at the default effort, and closer to the source on every real HDR image I tested.
- **Better BC7**, against 3.1 at the default effort: opaque colour +0.09 dB, `_rmaos` +0.13 dB (+0.34 with specular in alpha), complex `_m` +0.10 dB, normal maps +0.06 dB, PBR normals +0.66 dB, model-space normals +0.14 dB.
- **BC7 encode time:** colour takes about 5 % longer. Packed maps such as `_rmaos` take about 22 % longer, mostly from the channel guard that keeps their flat metal and mask areas at exactly 0 or 255.
- **Channel guard** (BC7, in the texture panel): tick a channel, and its areas of pure 0 or 255 stay exactly 0 or 255 after compression wherever BC7 can manage it. Without it BC7 can turn a 0 into 8, so a non-metal area picks up a little metal or a transparent area shows a faint ghost. `_rmaos` and `_rfaos` guard G (metal) by default, and complex `_m` guards A and G. The old **Exact opaque alpha** is now the guard's **A**, and its key `alpha.exact_opaque` still works.
- **New mip settings** that leave default output unchanged: anti-ringing, automatic edge mode, Kaiser width and cutout coverage ranking. Kaiser also works on in-range HDR (BC6H, RGBA16F); brighter images fall back to tent and say so with `CFG-FILTER-RANGE`.
- **3D preview:** load your own `.hdr` as background and light (the bundled studio HDRI is gone), the sun and point light cast shadows, and a new **Gradient** background has a floor that catches them.
- **GUI:** the texture panel opens on what you need and keeps the rest in groups it remembers. The bulk panel's **Green** row sets the convention of all selected normal maps at once.
- **Also:** BSA archives read about 30 % faster, and a new DDS at a path of 260 characters or more is written instead of failing.

Full changelog: https://github.com/Alistra-za/Tessalith/blob/main/CHANGELOG.md
'@ -replace "`r`n", "`n"

    $bb320 = @'
[list]
[*][b]Faster Kaiser mips:[/b] about 2.2 times as fast on one thread and 3.8 times as fast across six.
[*][b]Faster, better BC6H[/b] (HDR sky and PBR emissive): about 1.8 times as fast at the default effort, and closer to the source on every real HDR image I tested.
[*][b]Better BC7[/b], against 3.1 at the default effort: opaque colour +0.09 dB, [font=Courier New]_rmaos[/font] +0.13 dB (+0.34 with specular in alpha), complex [font=Courier New]_m[/font] +0.10 dB, normal maps +0.06 dB, PBR normals +0.66 dB, model-space normals +0.14 dB.
[*][b]BC7 encode time:[/b] colour takes about 5 % longer. Packed maps such as [font=Courier New]_rmaos[/font] take about 22 % longer, mostly from the channel guard that keeps their flat metal and mask areas at exactly 0 or 255.
[*][b]Channel guard[/b] (BC7, in the texture panel): tick a channel, and its areas of pure 0 or 255 stay exactly 0 or 255 after compression wherever BC7 can manage it. Without it BC7 can turn a 0 into 8, so a non-metal area picks up a little metal or a transparent area shows a faint ghost. [font=Courier New]_rmaos[/font] and [font=Courier New]_rfaos[/font] guard G (metal) by default, and complex [font=Courier New]_m[/font] guards A and G. The old [b]Exact opaque alpha[/b] is now the guard's [b]A[/b], and its key [font=Courier New]alpha.exact_opaque[/font] still works.
[*][b]New mip settings[/b] that leave default output unchanged: anti-ringing, automatic edge mode, Kaiser width and cutout coverage ranking. Kaiser also works on in-range HDR (BC6H, RGBA16F); brighter images fall back to tent and say so with [font=Courier New]CFG-FILTER-RANGE[/font].
[*][b]3D preview:[/b] load your own [font=Courier New].hdr[/font] as background and light (the bundled studio HDRI is gone), the sun and point light cast shadows, and a new [b]Gradient[/b] background has a floor that catches them.
[*][b]GUI:[/b] the texture panel opens on what you need and keeps the rest in groups it remembers. The bulk panel's [b]Green[/b] row sets the convention of all selected normal maps at once.
[*][b]Also:[/b] BSA archives read about 30 % faster, and a new DDS at a path of 260 characters or more is written instead of failing.
[/list]

Full changelog: [url]https://github.com/Alistra-za/Tessalith/blob/main/CHANGELOG.md[/url]
'@ -replace "`r`n", "`n"

    Check '3.2.0 notes as BBCode' $notes320 $bb320.TrimEnd("`n")
    Check '3.2.0 notes as Markdown are unchanged' $notes320 $notes320.TrimEnd("`n") 'markdown'
    Check 'default format is Markdown' $notes320 $notes320.TrimEnd("`n") ''
    # Byte level: ReadAllText hides a BOM, so compare the bytes of the default output.
    Convert-Notes 'hello' '' | Out-Null
    $want = [Text.Encoding]::UTF8.GetBytes("hello`n")
    if (($script:lastBytes -join ',') -ceq ($want -join ',')) { 'ok   default output bytes (no BOM, one final LF)' }
    else { $failures++; "FAIL default output bytes: got $($script:lastBytes -join ',')" }
}
finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction Ignore
}

if ($failures) { "$failures failing"; exit 1 }
'all pass'
exit 0
