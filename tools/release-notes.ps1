<#
Writes the body of RELEASE-NOTES.md for one release: every line after its "## <version>" heading, trimmed.
The release workflow posts it to Nexus Mods and to the draft GitHub release (docs/DOCUMENTATION.md section 6).

  pwsh tools/release-notes.ps1 -Version 3.1.0 -Out notes.md [-Path RELEASE-NOTES.md] [-Format markdown|bbcode]

-Format bbcode converts the Markdown to BBCode for Nexus Mods, which does not render Markdown: **bold**, *italic* and
_italic_, `code`, [text](url) and bare http(s) URLs, "- " and "1. " lists (nested by two-space indent), and "#" headings.
Everything else, including a literal [ or ], is left as written. The default, markdown, writes the notes unchanged.
tools/release-notes.tests.ps1 checks both formats.

Fails when the first line is not "## <Version>": the file still holds the Unreleased draft or another version's notes.
#>
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Out,
    [string]$Path = 'RELEASE-NOTES.md',
    [ValidateSet('markdown', 'bbcode')][string]$Format = 'markdown'
)
$ErrorActionPreference = 'Stop'

# Converts one line of Markdown text to BBCode. Code spans and URLs are set aside first, so nothing inside them is
# converted again.
function ConvertTo-BBCodeInline([string]$Text) {
    $stash = [Collections.Generic.List[string]]::new()
    $keep = {
        param([string]$Value)
        $stash.Add($Value)
        "$([char]0)$($stash.Count - 1)$([char]0)"
    }
    # A "[" in code gets a zero-width space after it: Nexus has no documented literal tag, and "[<ZWSP>b]" is not read as
    # a tag but looks the same. A copied code span carries the invisible character.
    # Only a "[" that could start a tag ("[b]", "[/url") gets it, so "items[0]" copies unchanged.
    $Text = [regex]::Replace($Text, '`([^`]+)`', { param($m) & $keep "[font=Courier New]$([regex]::Replace($m.Groups[1].Value, '\[(?=/?[A-Za-z][A-Za-z0-9]*(?:=[^\]]*)?\]|\*\])',"[$([char]0x200B)"))[/font]" })
    # A destination that is not absolute (no scheme) is a path in the repository; the notes are read away from it.
    # A "//host/path" destination keeps its host. Parentheses in a destination nest to any depth, if balanced.
    $Text = [regex]::Replace($Text, '\[([^\]]+)\]\(((?:[^()\s]|(?<o>\()|(?<-o>\)))+)(?(o)(?!))\)', {
            param($m)
            $dest = $m.Groups[2].Value
            if ($dest.StartsWith('//')) { $dest = "https:$dest" }
            if ($dest -notmatch '^([a-z][a-z0-9+.-]*:|#)') { $dest = 'https://github.com/Alistra-za/Tessalith/blob/main/' + ($dest -replace '^(\./|/)+', '') }
            "[url=$(& $keep $dest)]$($m.Groups[1].Value)[/url]"
        })
    # "_" and "*" stay in the URL, except a trailing run that closes an emphasis opened earlier in the line.
    $Text = [regex]::Replace($Text, '(?<![\w=\]])https?://(?:[^\s\[\]<>()]|(?<o>\()|(?<-o>\)))+(?(o)(?!))', {
            param($m)
            # Emphasis markers still open before the URL, found left to right.
            $open = @{}
            foreach ($t in [regex]::Matches($m.Result('$`'), '\*\*|\*|_')) {
                $v = $t.Value
                if ($v -eq '_') {
                    $p = $t.Index
                    $s = $m.Result('$`')
                    $closes = $open['_'] -and $p -gt 0 -and $s[$p - 1] -notmatch '\s' -and ($p + 1 -ge $s.Length -or $s[$p + 1] -notmatch '\w')
                    $opens = ($p -eq 0 -or $s[$p - 1] -notmatch '\w') -and $p + 1 -lt $s.Length -and $s[$p + 1] -notmatch '\s'
                    if ($closes) { $open['_'] = $false } elseif ($opens) { $open['_'] = $true }
                } else { $open[$v] = -not $open[$v] }
            }
            # The URL ends where a marker that is open here closes it.
            $url = $m.Value
            foreach ($c in [regex]::Matches($url, '\*\*|\*|_')) {
                $v = $c.Value
                $after = $c.Index + $v.Length
                # A "_" closes only before the end, whitespace, another marker, or punctuation that ends the sentence.
                $ends = $v -ne '_' -or $after -ge $url.Length -or $url[$after] -match '[*_]' -or
                    ($url.Substring($after) -match '^[.,;:!?]+$')
                if ($open[$v] -and $ends) {
                    $url = $url.Substring(0, $c.Index)
                    break
                }
            }
            $url = $url.TrimEnd('.', ',', ';', ':', '!', '?')
            (& $keep "[url]$url[/url]") + $m.Value.Substring($url.Length)
        })
    $Text = $Text -replace '\*\*(.+?)\*\*', '[b]$1[/b]'
    $Text = $Text -replace '(?<![\w*])\*(?![\s*])(.+?)(?<![\s*])\*(?![\w*])', '[i]$1[/i]'
    $Text = $Text -replace '(?<!\w)_(?!\s)(.+?)(?<!\s)_(?!\w)', '[i]$1[/i]'
    while ($Text -match "$([char]0)(\d+)$([char]0)") {
        $Text = $Text.Replace($Matches[0], $stash[[int]$Matches[1]])
    }
    $Text
}

# Converts Markdown notes to BBCode, line by line. $open holds the lists in progress, innermost last: each is
# @{ Indent; Opening }, where Opening is "[list]" or "[list=1]".
function ConvertTo-BBCode([string]$Markdown) {
    $result = [Collections.Generic.List[string]]::new()
    $open = [Collections.Generic.List[hashtable]]::new()
    $closeTo = {
        param([int]$Indent)
        while ($open.Count -gt 0 -and $open[$open.Count - 1].Indent -gt $Indent) {
            $result.Add('[/list]')
            $open.RemoveAt($open.Count - 1)
        }
    }
    $all = @($Markdown -split "`n" | ForEach-Object { $_.TrimEnd("`r") })
    for ($i = 0; $i -lt $all.Count; $i++) {
        $line = $all[$i]
        if ($open.Count -gt 0 -and $line -notmatch '\S') {
            # A blank line between two items of one list (same indent, same kind) does not end it.
            $next = $all[($i + 1)..($all.Count - 1)] | Where-Object { $_ -match '\S' } | Select-Object -First 1
            if ($next -match '^(\s*)(-|\d+\.)\s') {
                $nextIndent = $Matches[1].Length
                $nextOpening = if ($Matches[2] -eq '-') { '[list]' } else { '[list=1]' }
                if (@($open | Where-Object { $_.Indent -eq $nextIndent -and $_.Opening -eq $nextOpening }).Count -gt 0) { continue }
            }
        }
        if ($line -match '^(\s*)(-|\d+\.)\s+(.*)$') {
            $indent = $Matches[1].Length
            $opening = if ($Matches[2] -eq '-') { '[list]' } else { '[list=1]' }
            $item = $Matches[3]
            & $closeTo $indent
            if ($open.Count -gt 0 -and $open[$open.Count - 1].Indent -eq $indent -and $open[$open.Count - 1].Opening -ne $opening) {
                $result.Add('[/list]')
                $open.RemoveAt($open.Count - 1)
            }
            if ($open.Count -eq 0 -or $open[$open.Count - 1].Indent -lt $indent) {
                $result.Add($opening)
                $open.Add(@{ Indent = $indent; Opening = $opening })
            }
            $result.Add('[*]' + (ConvertTo-BBCodeInline $item))
            continue
        }
        if ($open.Count -gt 0 -and $line -match '^\s+\S') {
            # shortcut: a wrapped list item is joined to its item on its own line; upgrade when the notes use them.
            $result.Add((ConvertTo-BBCodeInline $line.Trim()))
            continue
        }
        & $closeTo -1
        if ($line -match '^(#{1,3})\s+(.*)$') {
            $size = if ($Matches[1].Length -eq 3) { 3 } else { 4 }
            $result.Add("[size=$size][b]$(ConvertTo-BBCodeInline $Matches[2])[/b][/size]")
        } else {
            $result.Add((ConvertTo-BBCodeInline $line))
        }
    }
    & $closeTo -1
    $result -join "`n"
}

$lines = @(Get-Content -LiteralPath $Path -Encoding utf8)
if ($lines.Count -lt 2 -or $lines[0] -ne "## $Version") {
    throw "$Path starts with '$($lines[0])', not '## $Version': the release commit replaces the file with this version's notes (docs/DOCUMENTATION.md section 6)"
}
$body = ($lines[1..($lines.Count - 1)] -join "`n").Trim()
if (-not $body) { throw "$Path has a heading for $Version and no notes under it" }
if ($Format -eq 'bbcode') { $body = ConvertTo-BBCode $body }
$target = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
[IO.File]::WriteAllText($target, "$body`n", [Text.UTF8Encoding]::new($false))
