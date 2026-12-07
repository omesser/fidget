# The pwsh twin of e2e-run-leaves.sh, for Windows: the same leaves, verdicts and
# summary, plus the anchor scripts on a full run. Usage: e2e-run-leaves.ps1
# <leaf suffix>; $env:SCENARIOS names the leaves (empty runs them all).
param([Parameter(Mandatory)][string]$Suffix)
$ErrorActionPreference = 'Stop'

$names = if ($env:SCENARIOS) { $env:SCENARIOS.Trim() -split '\s+' } else {
  Get-ChildItem "scripts\scenarios\ci\*$Suffix" | ForEach-Object { $_.Name.Substring(0, $_.Name.Length - $Suffix.Length) }
}
if (-not $names) {
  Write-Host "::error::no leaf to run"
  exit 1
}

# A leaf that blocks (a UI Automation call can) would hold the job to its
# timeout; 3 min is well past the slowest leaf's own limit. taskkill /T stops the
# native tree a leaf spawns, which a bash process group on Windows would miss.
function Invoke-Bounded([string]$File, [string[]]$ArgList) {
  $p = Start-Process $File -ArgumentList $ArgList -NoNewWindow -PassThru
  $null = $p.Handle
  if ($p.WaitForExit(180000)) { return $p.ExitCode }
  & taskkill.exe /PID $p.Id /T /F | Out-Null
  Write-Host "timed out after 3 min"
  return 124
}

$results = @()
foreach ($name in $names) {
  Write-Host "::group::scenario $name"
  $code = Invoke-Bounded cargo @("run", "-q", "-p", "fidget-verify", "--", "scenario", $name, "--go")
  $results += [pscustomobject]@{ Name = $name; Code = $code }
  Write-Host "::endgroup::"
}
if (-not $env:SCENARIOS) {
  foreach ($anchor in 'offscreen', 'taskbar') {
    Write-Host "::group::anchor $anchor"
    $code = Invoke-Bounded powershell @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "scripts\verify-anchor-$anchor-win.ps1")
    $results += [pscustomobject]@{ Name = "anchor-$anchor"; Code = $code }
    Write-Host "::endgroup::"
  }
  # The anchor scripts write under .verify; keep their folders with the rest.
  Copy-Item -Recurse .verify\anchor-* $env:TEMP -ErrorAction SilentlyContinue
}

# A SKIP fails the job: the runner could not prove the leaf.
$label = @{ 0 = "PASS"; 2 = "SKIP" }
$summary = $results | ForEach-Object {
  $verdict = if ($label.ContainsKey($_.Code)) { $label[$_.Code] } else { "FAIL ($($_.Code))" }
  "{0,-28} {1}" -f $_.Name, $verdict
}
$summary | Write-Host
$fence = '```'
"$fence`n$($summary -join "`n")`n$fence" | Out-File $env:GITHUB_STEP_SUMMARY -Append
if ($results | Where-Object { $_.Code -ne 0 }) { exit 1 }
exit 0
