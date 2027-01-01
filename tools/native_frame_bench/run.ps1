# Runs the Windows timings from a folder that the workflow "native ABI timing programs" built. Compiles nothing.
#   .\run.ps1 check
#   .\run.ps1 calls
#   .\run.ps1 short -Resources C:\path\to\resources\26.4.1
#   .\run.ps1 full
# Each step first checks every file. Measure on AC power with other programs closed. Needs Python 3.11 or newer.
param(
    [Parameter(Mandatory)] [ValidateSet('check', 'calls', 'short', 'full')] [string] $Step,
    [string] $Resources,
    [string] $Python = 'python'
)
$ErrorActionPreference = 'Stop'
if (!(Get-Command $Python -ErrorAction SilentlyContinue)) { throw 'Python was not found. Name it with -Python.' }
& $Python -c 'import sys; sys.exit(sys.version_info < (3, 11))'
if ($LASTEXITCODE) { throw 'Python 3.11 or newer is needed. Name it with -Python.' }
$arguments = @('-S', '-B', '-u', "$PSScriptRoot\repo\tools\native_frame_bench\bundle.py", $Step, $PSScriptRoot)
if ($Resources) { $arguments += @('--resources', $Resources) }
& $Python @arguments
if ($LASTEXITCODE) { throw "$Step failed" }
