# Compila RAM Saver y su instalador en .\dist. Necesita Rust e Inno Setup 6.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

# Sin esto, el ejecutable lleva dentro rutas con el nombre de usuario de quien lo compila.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$env:CARGO_ENCODED_RUSTFLAGS = @("--remap-path-prefix=$PSScriptRoot=.", "--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$env:USERPROFILE=~") -join [char]0x1f
cargo build --release --target-dir target\publish
if ($LASTEXITCODE) { exit 1 }

New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target\publish\release\ram-saver.exe dist\ram-saver.exe -Force
Get-ChildItem target\publish\release\build\ram-saver-*\out\logo.ico | Sort-Object LastWriteTime | Select-Object -Last 1 | Copy-Item -Destination dist\logo.ico -Force

$bytes = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes("$PSScriptRoot\dist\ram-saver.exe"))
if ($bytes.Contains("\$env:USERNAME\")) { throw 'El ejecutable contiene el nombre de usuario.' }

$iscc = (Get-Command iscc -ErrorAction SilentlyContinue).Source
if (-not $iscc) { $iscc = "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" }
& $iscc /Q "/DVersion=$version" installer\ram-saver.iss
if ($LASTEXITCODE) { exit 1 }
Get-ChildItem dist\*.exe | ForEach-Object { '{0}  {1:N1} MB  {2}' -f $_.Name, ($_.Length / 1MB), (Get-FileHash $_).Hash.ToLower() }
