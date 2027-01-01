# ring needs clang.exe when cross-compiling for Windows ARM64, even with MSVC installed.
# Run in the same PowerShell process as Cargo so only this job inherits the PATH change.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

if (!(Get-Command clang.exe -CommandType Application -ErrorAction SilentlyContinue)) {
    $version = '22.1.8'
    $root = Join-Path $PWD "target/llvm-$version"
    $candidates = @(
        "$env:ProgramFiles/LLVM/bin/clang.exe"
        "$env:ProgramFiles/Microsoft Visual Studio/*/*/VC/Tools/Llvm/x64/bin/clang.exe"
        "${env:ProgramFiles(x86)}/Microsoft Visual Studio/*/*/VC/Tools/Llvm/x64/bin/clang.exe"
        "$root/bin/clang.exe"
    )
    $clang = Get-Item -Path $candidates -ErrorAction SilentlyContinue | Select-Object -First 1
    if (!$clang) {
        # Use the x64 host compiler. Extract only the driver and its built-in headers.
        $package = "clang+llvm-$version-x86_64-pc-windows-msvc"
        $url = "https://github.com/llvm/llvm-project/releases/download/llvmorg-$version/$package.tar.xz"
        $sha256 = 'd96c2cc1736f4eb7fa43cb9bbdf56d93551a9ae0a9aadb9c99c3c3b2b712a234'
        $archive = "$root.tar.xz"
        New-Item -ItemType Directory -Force -Path $root | Out-Null
        Write-Host "Downloading LLVM $version for the Windows ARM64 build"
        try {
            Invoke-WebRequest -Uri $url -OutFile $archive
            if ((Get-FileHash -Algorithm SHA256 -LiteralPath $archive).Hash -ne $sha256) {
                throw 'LLVM archive checksum mismatch'
            }
            tar.exe -xf $archive -C $root --strip-components=1 "$package/bin/clang.exe" "$package/lib/clang/22/include"
            if ($LASTEXITCODE) { throw 'Failed to extract Clang. Check tar.exe support for .tar.xz.' }
        } finally {
            Remove-Item -LiteralPath $archive -ErrorAction SilentlyContinue
        }
        $clang = Get-Item -LiteralPath "$root/bin/clang.exe"
    }
    $env:PATH = $clang.DirectoryName + [IO.Path]::PathSeparator + $env:PATH
}

clang.exe --version
if ($LASTEXITCODE) { throw 'Clang failed to start' }
