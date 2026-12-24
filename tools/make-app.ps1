# Packs Bot Console for Windows into dist\BotConsole.zip, to unpack anywhere and double-click:
#
#   powershell -ExecutionPolicy Bypass -File tools\make-app.ps1
#
# If BOT_VERSION is set, the zip has that version in its name.
# Fails if a package has a licence nobody has looked at, or if anything from this PC would end up in the zip.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$dist = Join-Path $root 'dist'
$out = Join-Path $dist 'Bot Console'
$zip = Join-Path $dist $(if ($env:BOT_VERSION) { "BotConsole-$env:BOT_VERSION.zip" } else { 'BotConsole.zip' })
$target = 'x86_64-pc-windows-msvc'
# All of these allow passing on copies, if the licence text comes along.
$allowed = 'MIT', 'ISC', '0BSD', 'BSD-2-Clause', 'BSD-3-Clause', 'Apache-2.0', 'Apache-2.0 WITH LLVM-exception', 'Unlicense', 'Zlib', 'Unicode-3.0', 'CC0-1.0', 'CDLA-Permissive-2.0'

function Stop-Build($why) { Write-Host "`nNOT BUILT: $why" -ForegroundColor Red; exit 1 }

if (Test-Path (Join-Path $out 'data')) { Stop-Build "`"$out`" has been used: it has a data folder. Move or delete it first." }
foreach ($old in $out, $zip) { if (Test-Path $old) { Remove-Item -Recurse -Force $old } }
$null = New-Item -ItemType Directory -Force (Join-Path $out 'licenses')

# ---- The program ----
# It remembers where its code was, for when something goes wrong. That's nobody's business.
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$sysroot = & rustc --print sysroot
$env:RUSTFLAGS = "-C target-feature=+crt-static -C link-arg=/PDBALTPATH:%_PDB% --remap-path-prefix=$cargo=cargo --remap-path-prefix=$sysroot=rust --remap-path-prefix=$root=bedrock-bot"
# The same for the parts written in C.
$env:CFLAGS = "/d1trimfile:$env:USERPROFILE\"
Push-Location $root
try {
    & cargo build --release --locked --target $target --target-dir (Join-Path $root 'target\app') --bin BotConsole
    if ($LASTEXITCODE) { Stop-Build "the program didn't compile." }
    $packages = & cargo metadata --format-version 1 --locked --filter-platform $target
    if ($LASTEXITCODE) { Stop-Build "cargo doesn't say which packages are used." }
} finally { Pop-Location; Remove-Item Env:RUSTFLAGS, Env:CFLAGS }
Copy-Item (Join-Path $root "target\app\$target\release\BotConsole.exe") $out
$utf8 = New-Object Text.UTF8Encoding $false
function Write-Text($file, $text) { [IO.File]::WriteAllText($file, ($text -replace "`r?`n", "`r`n"), $utf8) }
Write-Text (Join-Path $out 'README.txt') ([IO.File]::ReadAllText((Join-Path $root 'assets\windows\README.txt')))

# ---- Licences ----
# "(MIT OR Apache-2.0) AND Unicode-3.0"
function Test-Licence($expression) {
    if (-not $expression) { return $false }
    $parts = [regex]::Split(($expression -replace '/', ' OR '), '(\(|\)|\bAND\b|\bOR\b)') | ForEach-Object Trim | Where-Object { $_ }
    $sum = foreach ($part in $parts) {
        switch ($part) { 'AND' { '-and' } 'OR' { '-or' } '(' { '(' } ')' { ')' } default { if ($allowed -contains $part) { '$true' } else { '$false' } } }
    }
    Invoke-Expression ($sum -join ' ')
}
$metadata = ($packages -join "`n") | ConvertFrom-Json
$byId = @{}; foreach ($p in $metadata.packages) { $byId[$p.id] = $p }
$nodes = @{}; foreach ($n in $metadata.resolve.nodes) { $nodes[$n.id] = $n }
$used = @{}; $todo = New-Object Collections.Stack; $todo.Push($metadata.resolve.root)
while ($todo.Count) {
    $id = $todo.Pop()
    if ($used[$id]) { continue }
    $used[$id] = $true
    # Those only needed to build or test it aren't in the program.
    foreach ($d in $nodes[$id].deps) { if ($d.dep_kinds | Where-Object { $null -eq $_.kind }) { $todo.Push($d.pkg) } }
}
$used.Remove($metadata.resolve.root)
$line = '=' * 78
$mit = [IO.File]::ReadAllText((Join-Path $root 'assets\windows\mit.txt')).Trim()
$texts = foreach ($p in $used.Keys | ForEach-Object { $byId[$_] } | Sort-Object name, version) {
    if (-not (Test-Licence $p.license)) { Stop-Build "$($p.name) has the licence `"$($p.license)`", which nobody has looked at yet." }
    $files = Get-ChildItem (Split-Path $p.manifest_path) -File | Where-Object { $_.Name -match '^(licen[sc]e|copying|notice|copyright|unlicense)' } | Sort-Object Name
    $text = ($files | ForEach-Object { [IO.File]::ReadAllText($_.FullName).Trim() }) -join "`n`n"
    if (-not $text) {
        if ($p.license -notmatch '\bMIT\b') { Stop-Build "$($p.name) has no licence text." }
        $who = if ($p.authors) { ($p.authors -replace '\s*<[^>]*>') -join ', ' } else { "the $($p.name) contributors" }
        $text = "(The package has no licence file of its own. It says `"$($p.license)`"; this is the usual text.)`n`nCopyright (c) $who`n`n$mit"
    }
    "$line`n$($p.name) $($p.version)  ($($p.license))`n$($p.repository)`n$line`n`n$text`n"
}
$data = "$line`nminecraft-data 3  (MIT)`nhttps://github.com/PrismarineJS/minecraft-data`n$line`n`nCopyright (c) PrismarineJS`n`n$mit`n"
$three = "$line`nthree.js  (MIT)`nhttps://threejs.org`n$line`n`nCopyright (c) 2010-2026 three.js authors`n`n$mit`n"
Write-Text (Join-Path $out 'licenses\packages.txt') ("The packages Bot Console uses, with their licences.`n`n" + (($data, $three, $texts | ForEach-Object { $_ }) -join "`n"))
$rust = Join-Path $sysroot 'share\doc\rust\COPYRIGHT-library.html'
if (-not (Test-Path $rust)) { Stop-Build "$rust is missing. It comes with Rust." }
Copy-Item $rust (Join-Path $out 'licenses\rust.html')
Write-Text (Join-Path $out 'licenses\bedrock-bot.txt') ([IO.File]::ReadAllText((Join-Path $root 'LICENSE')))

# ---- Nothing personal may go along ----
$words = @($env:USERNAME, $env:COMPUTERNAME, $env:USERPROFILE, $root, (& git -C $root config user.name), (& git -C $root config user.email)) | Where-Object { $_ -and $_.Length -gt 3 } | Select-Object -Unique
# As words of their own, since a short name can be part of any other word.
$look = [regex]::new('(?i)(?<![a-z0-9])(' + (($words | ForEach-Object { [regex]::Escape($_) }) -join '|') + ')(?![a-z0-9])')
$latin1 = [Text.Encoding]::GetEncoding(28591)
# (The licences are texts by others, with the names of others in them.)
foreach ($f in Get-ChildItem $out -File) {
    $text = $latin1.GetString([IO.File]::ReadAllBytes($f.FullName))
    foreach ($form in $text, $text.Replace("`0", '')) {
        $found = $look.Match($form)
        if ($found.Success) { Stop-Build "$($f.Name) has something from this PC in it: $found" }
    }
}

& "$env:SystemRoot\System32\tar.exe" -a --options 'zip:compression-level=9' -cf $zip -C $dist 'Bot Console'
if ($LASTEXITCODE) { Stop-Build "the zip couldn't be made." }
$size = (Get-ChildItem $out -Recurse -File | Measure-Object Length -Sum).Sum
"Made {0}: {1:n1} MB zipped, {2:n1} MB unpacked, {3} packages." -f $zip, ((Get-Item $zip).Length / 1MB), ($size / 1MB), $used.Count
