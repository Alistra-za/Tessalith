<#
Writes the body of RELEASE-NOTES.md for one release: every line after its "## <version>" heading, trimmed.
The release workflow posts it to Nexus Mods and to the draft GitHub release (docs/DOCUMENTATION.md section 6).

  pwsh tools/release-notes.ps1 -Version 3.1.0 -Out notes.md [-Path RELEASE-NOTES.md] [-Format markdown|plain]

-Format plain strips bold and italic markers, code backticks, heading prefixes and list markers.
Markdown links become "text (url)". Bare URLs, blank lines within the notes and other text are preserved.
The default, markdown, writes the notes without conversion. tools/release-notes.tests.ps1 checks both formats.

Fails when the first line is not "## <Version>": the file still holds the Unreleased draft or another version's notes.
#>
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Out,
    [string]$Path = 'RELEASE-NOTES.md',
    [ValidateSet('markdown', 'plain')][string]$Format = 'markdown'
)
$ErrorActionPreference = 'Stop'

# Protect code spans and URL destinations from the emphasis patterns.
function ConvertTo-PlainInline([string]$Text) {
    $stash = [Collections.Generic.List[string]]::new()
    $keep = {
        param([string]$Value)
        $stash.Add($Value)
        "$([char]0)$($stash.Count - 1)$([char]0)"
    }
    $Text = [regex]::Replace($Text, '`([^`]+)`', { param($m) & $keep $m.Groups[1].Value })
    # Markdown link destinations may contain balanced parentheses.
    $Text = [regex]::Replace($Text, '\[([^\]]+)\]\(((?:[^()\s]|(?<o>\()|(?<-o>\)))+)(?(o)(?!))\)', {
            param($m)
            "$($m.Groups[1].Value) ($(& $keep $m.Groups[2].Value))"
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
                # A "_" closes unless a letter, digit or "(" follows it, so "Normal_(geometry)" and "build_x" stay whole.
                $ends = $v -ne '_' -or $after -ge $url.Length -or $url[$after] -notmatch '[\p{L}\p{N}(]'
                if ($open[$v] -and $ends) {
                    $url = $url.Substring(0, $c.Index)
                    break
                }
            }
            $url = $url.TrimEnd('.', ',', ';', ':', '!', '?')
            (& $keep $url) + $m.Value.Substring($url.Length)
        })
    $Text = $Text -replace '\*\*(.+?)\*\*', '$1'
    $Text = $Text -replace '(?<![\w*])\*(?![\s*])(.+?)(?<![\s*])\*(?![\w*])', '$1'
    $Text = $Text -replace '(?<!\w)_(?!\s)(.+?)(?<!\s)_(?!\w)', '$1'
    while ($Text -match "$([char]0)(\d+)$([char]0)") {
        $Text = $Text.Replace($Matches[0], $stash[[int]$Matches[1]])
    }
    $Text
}

function ConvertTo-Plain([string]$Markdown) {
    $lines = foreach ($line in $Markdown -split "`n") {
        ConvertTo-PlainInline ($line -replace '^#{1,6}[ \t]+|^[ \t]*(?:-|\d+\.)[ \t]+', '')
    }
    $lines -join "`n"
}

$lines = @(Get-Content -LiteralPath $Path -Encoding utf8)
if ($lines.Count -lt 2 -or $lines[0] -ne "## $Version") {
    throw "$Path starts with '$($lines[0])', not '## $Version': the release commit replaces the file with this version's notes (docs/DOCUMENTATION.md section 6)"
}
$body = ($lines[1..($lines.Count - 1)] -join "`n").Trim()
if (-not $body) { throw "$Path has a heading for $Version and no notes under it" }
if ($Format -eq 'plain') { $body = ConvertTo-Plain $body }
$target = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
[IO.File]::WriteAllText($target, "$body`n", [Text.UTF8Encoding]::new($false))
