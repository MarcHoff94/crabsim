# Makes crabsim's installer for Windows: the three programs, the example file and the licences of
# what crabsim is built on, put together by Inno Setup 6. How to run it is in README.md.
param(
    # Where everything goes. The installer lies in it once done.
    [string]$Output = "$PSScriptRoot/../../target/installer",
    # `release` as it is shipped. `ui` builds sooner, to try the installer itself.
    [string]$BuildProfile = "release",
    # Builds nothing, and packs what the last run made once more as this version, into the folder
    # `later` in the output, to try an update. The programs keep their own version.
    [string]$As
)
$ErrorActionPreference = "Stop"
$PSNativeCommandUseErrorActionPreference = $true
$repository = (Resolve-Path "$PSScriptRoot/../..").Path
$target = "x86_64-pc-windows-msvc"
New-Item -ItemType Directory -Force $Output | Out-Null
$Output = (Resolve-Path $Output).Path
Push-Location $repository
try {
    $version = ((cargo metadata --no-deps --format-version 1 --locked | ConvertFrom-Json).packages | Where-Object name -eq "crabsim-ui").version

    $programs = "$repository/target/$target/$BuildProfile"
    $licences = "$Output/licences.html"
    $to = $Output
    if ($As) {
        $version = $As
        $to = "$Output/later"
    } else {
        # With Microsoft's C library built in, since a PC without Visual C++ lacks it.
        $env:RUSTFLAGS = "-C target-feature=+crt-static"
        cargo build --locked --profile $BuildProfile --target $target -p crabsim-ui -p crabsim-cli -p crabsim-mcp

        # The example: the demo model with two expectations, and the results of a check of them in each
        # of its scenarios. A check that isn't met stops the build.
        $example = "$Output/example.crabsim"
        Remove-Item -Recurse -Force -ErrorAction Ignore "$Output/example-models", $example
        New-Item -ItemType Directory "$Output/example-models" | Out-Null
        Copy-Item "$repository/models/demo.json" "$Output/example-models/"
        & "$programs/crabsim.exe" new $example --from "$Output/example-models"
        Get-Content -Raw "$PSScriptRoot/example-expects.json" | & "$programs/crabsim.exe" call --as-user --file $example add_expectations -
        & "$programs/crabsim.exe" check --as-user --file $example demo.json

        cargo about generate --locked --fail --workspace -c "$PSScriptRoot/about.toml" -o $licences "$PSScriptRoot/about.hbs"

        # What no crate brings along: the fonts crabsim draws with.
        $fonts = foreach ($font in "Inter", "JetBrainsMono") {
            "<h3>$font</h3><pre>$([System.Net.WebUtility]::HtmlEncode((Get-Content -Raw -Encoding utf8 "ui/fonts/$font-LICENSE.txt")))</pre>"
        }
        (Get-Content -Raw -Encoding utf8 $licences).Replace("<!-- fonts -->", $fonts -join "`n") | Set-Content -Encoding utf8 $licences
    }

    & "${env:ProgramFiles(x86)}/Inno Setup 6/ISCC.exe" /Qp "/DVersion=$version" "/DPrograms=$programs" "/DMade=$Output" "/DOutput=$to" "$PSScriptRoot/crabsim.iss"
} finally {
    Pop-Location
}
