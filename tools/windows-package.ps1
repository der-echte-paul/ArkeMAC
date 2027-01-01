# Package the exact binary built by the GitLab Windows job, including cross-builds.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

switch ($env:ARKE_WINDOWS_TARGET) {
    'x86_64-pc-windows-msvc'  { $arch = 'x64';   $name = 'arke' }
    'aarch64-pc-windows-msvc' { $arch = 'arm64'; $name = 'arke-arm64' }
    default { throw "Unsupported Windows target: $env:ARKE_WINDOWS_TARGET" }
}
$built = Get-Item -LiteralPath "target/$env:ARKE_WINDOWS_TARGET/$env:ARKE_BUILD_PROFILE/arke.exe"
# crates/app/arke.rc embeds the full version, including any pre-release suffix.
$version = $built.VersionInfo.ProductVersion
if (!$version) { throw "Missing product version in $built" }

function Get-VerifiedDownload($url, $path, $sha256) {
    Invoke-WebRequest -Uri $url -OutFile $path -UseBasicParsing
    if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $sha256) {
        throw "SHA-256 mismatch for $url"
    }
}

# Keep the compiler and translations in sync with .github/actions/install-inno-setup.
# Use a private portable copy so concurrent shell jobs need no machine-wide installation.
$work = New-Item -ItemType Directory -Path "target/inno-$([guid]::NewGuid())"
try {
    $setup = Join-Path $work.FullName 'innosetup.exe'
    $dir = Join-Path $work.FullName 'compiler'
    Get-VerifiedDownload 'https://github.com/jrsoftware/issrc/releases/download/is-6_7_4/innosetup-6.7.4.exe' $setup `
        'a549929319f9120716677c685535ca4671e4b937b5fdc87e2585f32d8eb30e8c'
    $switches = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/SP-', '/PORTABLE=1',
                '/CURRENTUSER', '/NOICONS', '/TASKS=""', "/DIR=`"$dir`""
    $installed = Start-Process -FilePath $setup -ArgumentList $switches -Wait -PassThru
    if ($installed.ExitCode -ne 0) { throw "Inno Setup install failed ($($installed.ExitCode))" }

    $base = 'https://raw.githubusercontent.com/jrsoftware/issrc/is-6_7_4/Files/Languages/Unofficial'
    $languages = @{
        'ChineseSimplified.isl'  = '7d544b9bb1d142cfa11f2e5d3cc8abe2e55f8e066c5124e3772675aa236e1278'
        'ChineseTraditional.isl' = 'ab22b0ebf82969d1c9a7208e0e9f60e5119c0c95b9dacc00eb8e5582c7d3c604'
        'Vietnamese.isl'         = '826bc509b612d96ccfec89b81956640a3b56b547d194404e5ff95ae1a85babf0'
    }
    foreach ($lang in $languages.Keys) {
        Get-VerifiedDownload "$base/$lang" "$dir/Languages/$lang" $languages[$lang]
    }
    $env:ARKE_REQUIRE_ALL_LANGUAGES = '1'

    & "$dir/ISCC.exe" /Q "/DAppVersion=$version" "/DArch=$arch" "/DSourceExe=$($built.FullName)" `
        "/O$($work.FullName)" "/F$name-setup" installer/arke.iss
    if ($LASTEXITCODE) { throw "Inno Setup compilation failed ($LASTEXITCODE)" }

    New-Item -ItemType Directory -Force -Path dist | Out-Null
    Copy-Item -LiteralPath $built.FullName -Destination "dist/$name.exe" -Force
    Move-Item -LiteralPath "$($work.FullName)/$name-setup.exe" -Destination dist -Force
} finally {
    Remove-Item -LiteralPath $work.FullName -Recurse -Force
}
