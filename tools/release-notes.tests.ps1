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

function Check([string]$Name, [string]$Md, [string]$Expected, [string]$Format) {
    $got = Convert-Notes $Md $Format
    if ([string]::Equals($got, $Expected, [StringComparison]::Ordinal)) { "ok   $Name"; return }
    $script:failures++
    "FAIL $Name`n--- expected`n$Expected`n--- got`n$got`n---"
}

try {
    Check 'plain bold' 'a **x** b' 'a x b' 'plain'
    Check 'plain italic star and underscore' 'a *x* and _y_ b' 'a x and y b' 'plain'
    Check 'plain code preserves its contents' 'use `snake_case_name **x** _y_ [t](u)` here' 'use snake_case_name **x** _y_ [t](u) here' 'plain'
    Check 'plain link preserves destination and strips label emphasis' 'see [**the page**](https://e.com/a_b_(c*d*e)) now' 'see the page (https://e.com/a_b_(c*d*e)) now' 'plain'
    Check 'plain relative link keeps its destination' '[guide](./docs/a_b.md#top)' 'guide (./docs/a_b.md#top)' 'plain'
    Check 'plain bare URL keeps underscores and stars' 'See https://e.org/a_x_y*b*c_.' 'See https://e.org/a_x_y*b*c_.' 'plain'
    Check 'plain emphasis closes after a bare URL' '**See https://e.org/build_**' 'See https://e.org/build_' 'plain'
    Check 'plain headings' "# H1`n## **H2**`n###### H6" "H1`nH2`nH6" 'plain'
    Check 'plain nested lists and blank lines' "- a`n  1. **a1**`n`n    - deep`n2. b`n`nText" "a`na1`n`ndeep`nb`n`nText" 'plain'
    Check 'plain leaves other text alone' "a [x] #tag snake_case_name and 2*3*4`n  continuation" "a [x] #tag snake_case_name and 2*3*4`n  continuation" 'plain'

    Check 'plain bare URL that looks like emphasis' 'See https://e.org/a/*b*/_c_.' 'See https://e.org/a/*b*/_c_.' 'plain'
    Check 'plain bare URL with nested parentheses' '(See https://e.org/a(b(c)d)e.)' '(See https://e.org/a(b(c)d)e.)' 'plain'
    Check 'plain bare URL after a closed italic' '_done_ https://e.org/build_' 'done https://e.org/build_' 'plain'
    Check 'plain underscore inside a URL in italic text' '_See https://e.org/Normal_(geometry) for background._' 'See https://e.org/Normal_(geometry) for background.' 'plain'
    Check 'plain italic closes before an em dash' '_See https://e.org/x_—then continue' 'See https://e.org/x—then continue' 'plain'
    Check 'plain protocol-relative link keeps its destination' '[guide](//example.org/manual)' 'guide (//example.org/manual)' 'plain'
    Check 'plain code strips only the outer backticks' '- use `[*]` and `items[index + 1]`' 'use [*] and items[index + 1]' 'plain'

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

    $plain320 = @'
Faster Kaiser mips: about 2.2 times as fast on one thread and 3.8 times as fast across six.
Faster, better BC6H (HDR sky and PBR emissive): about 1.8 times as fast at the default effort, and closer to the source on every real HDR image I tested.
Better BC7, against 3.1 at the default effort: opaque colour +0.09 dB, _rmaos +0.13 dB (+0.34 with specular in alpha), complex _m +0.10 dB, normal maps +0.06 dB, PBR normals +0.66 dB, model-space normals +0.14 dB.
BC7 encode time: colour takes about 5 % longer. Packed maps such as _rmaos take about 22 % longer, mostly from the channel guard that keeps their flat metal and mask areas at exactly 0 or 255.
Channel guard (BC7, in the texture panel): tick a channel, and its areas of pure 0 or 255 stay exactly 0 or 255 after compression wherever BC7 can manage it. Without it BC7 can turn a 0 into 8, so a non-metal area picks up a little metal or a transparent area shows a faint ghost. _rmaos and _rfaos guard G (metal) by default, and complex _m guards A and G. The old Exact opaque alpha is now the guard's A, and its key alpha.exact_opaque still works.
New mip settings that leave default output unchanged: anti-ringing, automatic edge mode, Kaiser width and cutout coverage ranking. Kaiser also works on in-range HDR (BC6H, RGBA16F); brighter images fall back to tent and say so with CFG-FILTER-RANGE.
3D preview: load your own .hdr as background and light (the bundled studio HDRI is gone), the sun and point light cast shadows, and a new Gradient background has a floor that catches them.
GUI: the texture panel opens on what you need and keeps the rest in groups it remembers. The bulk panel's Green row sets the convention of all selected normal maps at once.
Also: BSA archives read about 30 % faster, and a new DDS at a path of 260 characters or more is written instead of failing.

Full changelog: https://github.com/Alistra-za/Tessalith/blob/main/CHANGELOG.md
'@ -replace "`r`n", "`n"

    Check '3.2.0 notes as plain text' $notes320 $plain320.TrimEnd("`n") 'plain'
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
