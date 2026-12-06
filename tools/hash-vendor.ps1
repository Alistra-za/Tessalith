# Rewrites crates/encoders-sys/vendor/SHA256SUMS ("<sha256>  <relative/path>", sorted, ASCII): every file under
# vendor, hidden ones included, except the root SHA256SUMS; crates/encoders-sys/tests/vendor_manifest.rs walks the
# same set and rejects any other spelling of a path (a `.` or `..` segment, a backslash). Clean the folder first: a stray or untracked file gets listed, and a retired patch path still fails that test.
$ErrorActionPreference = "Stop"
$v = (Resolve-Path "$PSScriptRoot\..\crates\encoders-sys\vendor").Path
$sums = Join-Path $v "SHA256SUMS"
Get-ChildItem $v -Recurse -File -Force | Where-Object FullName -ne $sums | Sort-Object FullName | ForEach-Object {
  "{0}  {1}" -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(), ($_.FullName.Substring($v.Length + 1) -replace '\\', '/')
} | Set-Content -Encoding ascii $sums
