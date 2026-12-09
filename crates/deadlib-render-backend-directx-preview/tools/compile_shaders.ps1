param(
    [Parameter(Mandatory=$true)]
    [string] $Fxc
)
# Developer-only. The runtime embeds the resulting Shader Model 4 DXBC;
# building the Rust crate needs no shader compiler or SDK tooling beyond
# the ordinary platform linker.
$ErrorActionPreference = 'Stop'
$shaderDir = Join-Path $PSScriptRoot '../shaders'
foreach ($entry in @('vs_indexed','vs_strip','ps_main','vs_sprite','vs_sprite_strip','ps_sprite','ps_yuv','vs_mesh','ps_mesh','vs_model','ps_model')) {
    $profile = if ($entry.StartsWith('vs')) { 'vs_4_0' } else { 'ps_4_0' }
    $source = Join-Path $shaderDir $(if ($entry -in @('vs_indexed','vs_strip','ps_main')) { 'sprite.hlsl' } else { 'scene.hlsl' })
    $output = Join-Path $shaderDir "$entry.dxbc"
    & $Fxc /nologo /O3 /Ges /T $profile /E $entry /Fo $output $source
    if ($LASTEXITCODE -ne 0) { throw "fxc failed for $entry" }
    Get-FileHash -Algorithm SHA256 -LiteralPath $output
}
