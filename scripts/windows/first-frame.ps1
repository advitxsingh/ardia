function Wait-FirstFrame([System.Diagnostics.Process]$Ardia, [scriptblock]$AskWindows) {
  $firstFrameLimit = (Get-Date).AddSeconds(30)
  while ($true) {
    if ($Ardia.HasExited) { throw "Ardia.exe exited early with code $($Ardia.ExitCode) before it drew its first frame" }
    $firstFrameState = "its main window hasn't drawn yet"
    try {
      $health = & $AskWindows
      if ($health.windows -isnot [array]) { throw "debug.windows named no windows: $($health | ConvertTo-Json -Depth 5 -Compress)" }
      if ($health.windows | Where-Object { $_.category -eq "main" -and $_.first_frame_drawn -eq $true }) {
        return "PASS  first frame -> drawn $("{0:0.0}" -f ((Get-Date) - $Ardia.StartTime).TotalSeconds) s after the launch"
      }
    } catch {
      if ("$_" -notmatch "Ardia didn't answer in time") { throw }
      $firstFrameState = "debug.windows is still waiting for an answer"
    }
    if ((Get-Date) -ge $firstFrameLimit) { throw "Ardia drew no first frame within 30 s after its window opened ($firstFrameState)" }
    Start-Sleep -Milliseconds 100
  }
}
