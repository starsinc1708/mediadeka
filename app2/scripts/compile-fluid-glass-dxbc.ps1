param(
    [Parameter(Mandatory)][string]$Hlsl,
    [Parameter(Mandatory)][string]$Fxc,
    [string]$Output = (Join-Path $PSScriptRoot '../src/ui/fluid_glass/graphics/d3d11')
)

$ErrorActionPreference = 'Stop'
$inputPath = (Resolve-Path -LiteralPath $Hlsl).Path
$fxcPath = (Resolve-Path -LiteralPath $Fxc).Path
$stage = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString()))
try {
    foreach ($shader in @(
        @{ Profile = 'vs_5_0'; Entry = 'gpui_shader_vertex'; Name = 'fluid-glass.vs.dxbc' },
        @{ Profile = 'ps_5_0'; Entry = 'gpui_shader_fragment'; Name = 'fluid-glass.ps.dxbc' }
    )) {
        $bytecode = Join-Path $stage.FullName $shader.Name
        & $fxcPath /nologo /O3 /T $shader.Profile /E $shader.Entry /Fo $bytecode $inputPath
        if ($LASTEXITCODE -ne 0) {
            throw "FXC failed for $($shader.Profile) with exit $LASTEXITCODE."
        }
    }
    Copy-Item -LiteralPath $inputPath -Destination (Join-Path $stage.FullName 'fluid-glass.hlsl')
    $destination = New-Item -ItemType Directory -Force -Path $Output
    foreach ($name in 'fluid-glass.hlsl', 'fluid-glass.vs.dxbc', 'fluid-glass.ps.dxbc') {
        Copy-Item -LiteralPath (Join-Path $stage.FullName $name) -Destination $destination.FullName
        Get-FileHash -LiteralPath (Join-Path $destination.FullName $name)
    }
} finally {
    Get-ChildItem -LiteralPath $stage.FullName -File | Remove-Item
    Remove-Item -LiteralPath $stage.FullName
}
