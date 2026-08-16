<#
.SYNOPSIS
  Runs a guarded native-Windows smoke test for a build produced from D:\H\yunwei.

.DESCRIPTION
  This script deliberately never writes to, launches, or terminates an executable
  under D:\H\云尾兽. It refuses to run while *any* yunweishou_desktop.exe is
  already running, so a developer must close the installed/product copy manually
  before testing. It backs up the application settings, starts only the specified
  D:\H\yunwei build, repeatedly exercises the single-instance handoff, checks for
  hung windows and new AppHang WER reports, then stops only processes it launched
  and restores the original settings.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\scripts\windows-smoke.ps1

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\scripts\windows-smoke.ps1 -RelaunchCount 20
#>
[CmdletBinding()]
param(
  [ValidateRange(1, 50)]
  [int]$RelaunchCount = 10,

  [string]$TargetExe = "D:\H\yunwei\src-tauri\target\x86_64-pc-windows-msvc\release\yunweishou_desktop.exe",

  [ValidateRange(1000, 30000)]
  [int]$SecondInstanceTimeoutMs = 6000,

  [ValidateRange(0, 7200)]
  [int]$ObservationSeconds = 0,

  [ValidateRange(1, 60)]
  [int]$SampleIntervalSeconds = 1,

  [switch]$RequireActivity,

  [switch]$RequireAmbient,

  [switch]$RequireRegularAmbient,

  [string]$EvidenceRoot = "D:\H\yunwei\target\windows-smoke-evidence"
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$AllowedBuildRoot = "D:\H\yunwei"
$ProtectedInstallRoot = "D:\H\云尾兽"
$ProcessName = "yunweishou_desktop.exe"
$PetWindowTitle = "云尾兽"
$BubbleWindowTitle = "云尾兽提示"
$SettingsPath = Join-Path $env:APPDATA "com.yunweishou.desktop\settings.json"
$DiagnosticPath = Join-Path $env:APPDATA "com.yunweishou.desktop\logs\yunweishou.jsonl"
$WerRoot = "C:\ProgramData\Microsoft\Windows\WER\ReportArchive"
$startedProcessIds = [System.Collections.Generic.List[int]]::new()
$backupRoot = $null
$settingsExisted = $false
$resolvedTarget = $null
$evidenceDirectory = $null
$resourceSamples = [System.Collections.Generic.List[object]]::new()
$windowSamples = [System.Collections.Generic.List[object]]::new()

function Get-NormalizedPath([string]$Path) {
  return [System.IO.Path]::GetFullPath($Path).TrimEnd("\").ToLowerInvariant()
}

function Test-PathInside([string]$Candidate, [string]$Root) {
  $candidatePath = Get-NormalizedPath $Candidate
  $rootPath = Get-NormalizedPath $Root
  return $candidatePath.StartsWith("$rootPath\", [System.StringComparison]::OrdinalIgnoreCase) -or
    $candidatePath -eq $rootPath
}

function Get-YunweishouProcesses {
  $processes = Get-CimInstance Win32_Process -Filter "Name = '$ProcessName'"
  foreach ($process in $processes) {
    if ([string]::IsNullOrWhiteSpace($process.ExecutablePath)) {
      throw "无法确定正在运行的 $ProcessName (PID $($process.ProcessId)) 的路径；为避免误操作，已停止冒烟测试。"
    }
  }
  return @($processes)
}

function Assert-NoConflictingProcess {
  $running = @(Get-YunweishouProcesses)
  if ($running.Count -gt 0) {
    $paths = ($running | ForEach-Object { "PID $($_.ProcessId): $($_.ExecutablePath)" }) -join "; "
    throw "检测到已运行的 $ProcessName。请先手动退出后再运行本脚本；脚本不会终止任何现有进程。$paths"
  }
}

function Get-NewAppHangReports([datetime]$Since, [string]$ExpectedExe) {
  if (-not (Test-Path -LiteralPath $WerRoot)) {
    return @()
  }

  $expected = Get-NormalizedPath $ExpectedExe
  return @(
    Get-ChildItem -LiteralPath $WerRoot -Filter "Report.wer" -Recurse -File -ErrorAction SilentlyContinue |
      Where-Object { $_.LastWriteTime -ge $Since } |
      ForEach-Object {
        $content = Get-Content -LiteralPath $_.FullName -Raw -ErrorAction SilentlyContinue
        if ($content -match "(?m)^EventType=AppHang" -and $content -match "(?m)^AppPath=(.+)$") {
          $reportedPath = $Matches[1].Trim()
          if ((Get-NormalizedPath $reportedPath) -eq $expected) {
            $_.FullName
          }
        }
      }
  )
}

function Add-WindowInterop {
  if ("WindowSmoke.NativeMethods" -as [type]) {
    return
  }

  Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;
namespace WindowSmoke {
  public static class NativeMethods {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct MONITORINFO {
      public uint cbSize;
      public RECT rcMonitor;
      public RECT rcWork;
      public uint dwFlags;
    }
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc callback, IntPtr lParam);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr hWnd, StringBuilder text, int count);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr dpiContext);
    [DllImport("user32.dll")] public static extern IntPtr MonitorFromWindow(IntPtr hWnd, uint flags);
    [DllImport("user32.dll")] public static extern bool GetMonitorInfo(IntPtr monitor, ref MONITORINFO info);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsHungAppWindow(IntPtr hWnd);
    [DllImport("user32.dll", SetLastError=true)] public static extern IntPtr SendMessageTimeout(
      IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam, uint flags, uint timeout, out IntPtr result);
  }
}
"@
}

function Get-ProcessWindows([int]$ProcessId) {
  Add-WindowInterop
  $windows = [System.Collections.Generic.List[object]]::new()
  $callback = [WindowSmoke.NativeMethods+EnumWindowsProc] {
    param([IntPtr]$handle, [IntPtr]$unused)
    [uint32]$ownerPid = 0
    [void][WindowSmoke.NativeMethods]::GetWindowThreadProcessId($handle, [ref]$ownerPid)
    if ($ownerPid -ne $ProcessId) { return $true }

    $titleBuffer = [System.Text.StringBuilder]::new(512)
    [void][WindowSmoke.NativeMethods]::GetWindowText($handle, $titleBuffer, $titleBuffer.Capacity)
    $rect = [WindowSmoke.NativeMethods+RECT]::new()
    if (-not [WindowSmoke.NativeMethods]::GetWindowRect($handle, [ref]$rect)) { return $true }
    $dpi = [WindowSmoke.NativeMethods]::GetDpiForWindow($handle)
    if ($dpi -eq 0) { $dpi = 96 }
    $monitor = [WindowSmoke.NativeMethods]::MonitorFromWindow($handle, 2)
    $monitorInfo = [WindowSmoke.NativeMethods+MONITORINFO]::new()
    $monitorInfo.cbSize = [System.Runtime.InteropServices.Marshal]::SizeOf($monitorInfo)
    [void][WindowSmoke.NativeMethods]::GetMonitorInfo($monitor, [ref]$monitorInfo)
    $windows.Add([pscustomobject]@{
      handle = $handle.ToInt64()
      title = $titleBuffer.ToString()
      visible = [WindowSmoke.NativeMethods]::IsWindowVisible($handle)
      hung = [WindowSmoke.NativeMethods]::IsHungAppWindow($handle)
      dpi = [int]$dpi
      left = $rect.Left; top = $rect.Top; right = $rect.Right; bottom = $rect.Bottom
      width = $rect.Right - $rect.Left; height = $rect.Bottom - $rect.Top
      workLeft = $monitorInfo.rcWork.Left; workTop = $monitorInfo.rcWork.Top
      workRight = $monitorInfo.rcWork.Right; workBottom = $monitorInfo.rcWork.Bottom
    })
    return $true
  }
  # GetWindowRect is virtualized for DPI-unaware callers. Keep the enumeration
  # and geometry reads in a Per-Monitor-V2 thread context so the returned RECT
  # uses the same physical-pixel coordinate space as the native window policy.
  [IntPtr]$perMonitorV2 = -4
  $previousDpiContext = [WindowSmoke.NativeMethods]::SetThreadDpiAwarenessContext($perMonitorV2)
  try {
    [void][WindowSmoke.NativeMethods]::EnumWindows($callback, [IntPtr]::Zero)
  }
  finally {
    if ($previousDpiContext -ne [IntPtr]::Zero) {
      [void][WindowSmoke.NativeMethods]::SetThreadDpiAwarenessContext($previousDpiContext)
    }
  }
  return @($windows)
}

function Test-RectanglesOverlap($First, $Second) {
  return $First.left -lt $Second.right -and $First.right -gt $Second.left -and
    $First.top -lt $Second.bottom -and $First.bottom -gt $Second.top
}

function Assert-WindowContract([int]$ProcessId, [bool]$RequireBubble = $false) {
  $windows = @(Get-ProcessWindows $ProcessId)
  $pet = @($windows | Where-Object { $_.title -ceq $PetWindowTitle })
  $bubble = @($windows | Where-Object { $_.title -ceq $BubbleWindowTitle })
  $inventory = ($windows | ForEach-Object { "HWND=$($_.handle),title='$($_.title)',visible=$($_.visible),size=$($_.width)x$($_.height)" }) -join "; "
  if ($pet.Count -ne 1) { throw "必须且只能存在一个标题精确为 '$PetWindowTitle' 的 pet 窗口，实际为 $($pet.Count)。窗口清单：$inventory" }
  if ($bubble.Count -gt 1 -or ($RequireBubble -and $bubble.Count -ne 1)) { throw "必须且只能存在一个标题精确为 '$BubbleWindowTitle' 的独立 bubble 窗口，实际为 $($bubble.Count)。窗口清单：$inventory" }
  $pet = $pet[0]
  if (-not $pet.visible) { throw "pet 窗口存在但不可见。" }
  if ($pet.hung) { throw "pet 窗口处于无响应状态。" }

  $expectedPet = [Math]::Round(180 * $pet.dpi / 96)
  if ([Math]::Abs($pet.width - $expectedPet) -gt 2 -or [Math]::Abs($pet.height - $expectedPet) -gt 2) {
    throw "pet 几何不符合 medium 档 DPI 尺寸：$($pet.width)x$($pet.height)，DPI=$($pet.dpi)。"
  }
  if ($pet.left -lt $pet.workLeft -or $pet.top -lt $pet.workTop -or $pet.right -gt $pet.workRight -or $pet.bottom -gt $pet.workBottom) {
    throw "pet 未完整位于显示器工作区。"
  }
  if ($pet.width -ge ($pet.workRight - $pet.workLeft) -or $pet.height -ge ($pet.workBottom - $pet.workTop)) {
    throw "pet 被错误实现为全屏透明覆盖层。"
  }
  $bubbleFact = $null
  if ($bubble.Count -eq 1) {
    $bubbleFact = $bubble[0]
    if ($bubbleFact.hung) { throw "bubble 窗口处于无响应状态。" }
    $expectedBubbleWidth = [Math]::Round(260 * $bubbleFact.dpi / 96)
    $expectedBubbleHeight = [Math]::Round(96 * $bubbleFact.dpi / 96)
    if ([Math]::Abs($bubbleFact.width - $expectedBubbleWidth) -gt 2 -or [Math]::Abs($bubbleFact.height - $expectedBubbleHeight) -gt 2) {
      throw "bubble 几何不符合 DPI 尺寸：$($bubbleFact.width)x$($bubbleFact.height)，DPI=$($bubbleFact.dpi)。"
    }
  }
  if ($null -ne $bubbleFact -and $bubbleFact.visible) {
    if ($bubbleFact.left -lt $bubbleFact.workLeft -or $bubbleFact.top -lt $bubbleFact.workTop -or $bubbleFact.right -gt $bubbleFact.workRight -or $bubbleFact.bottom -gt $bubbleFact.workBottom) {
      throw "可见 bubble 未完整位于显示器工作区。"
    }
    if (Test-RectanglesOverlap $pet $bubbleFact) { throw "可见 bubble 与 pet 重叠。" }
  }
  return [pscustomobject]@{ sampledAt = (Get-Date).ToUniversalTime().ToString("o"); pet = $pet; bubble = $bubbleFact }
}

function Wait-For-WindowContract([int]$ProcessId, [int]$TimeoutMs = 5000) {
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  do {
    try { return Assert-WindowContract $ProcessId }
    catch {
      if ([DateTime]::UtcNow -ge $deadline) { throw }
      Start-Sleep -Milliseconds 100
    }
  } while ($true)
}

function Assert-ProcessResponsive([int]$ProcessId, [bool]$RequireVisible = $true) {
  $process = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
  if ($null -eq $process -or $process.HasExited) {
    throw "主实例 PID $ProcessId 已提前退出。"
  }

  Add-WindowInterop
  $hung = [System.Collections.Generic.List[IntPtr]]::new()
  $visible = [System.Collections.Generic.List[IntPtr]]::new()
  $callback = [WindowSmoke.NativeMethods+EnumWindowsProc] {
    param([IntPtr]$handle, [IntPtr]$unused)
    [uint32]$ownerPid = 0
    [void][WindowSmoke.NativeMethods]::GetWindowThreadProcessId($handle, [ref]$ownerPid)
    if ($ownerPid -eq $ProcessId) {
      if ([WindowSmoke.NativeMethods]::IsWindowVisible($handle)) {
        $visible.Add($handle)
      }
      if ([WindowSmoke.NativeMethods]::IsHungAppWindow($handle)) {
        $hung.Add($handle)
      }
    }
    return $true
  }
  [void][WindowSmoke.NativeMethods]::EnumWindows($callback, [IntPtr]::Zero)
  if ($hung.Count -gt 0) {
    throw "主实例 PID $ProcessId 存在无响应窗口。"
  }
  foreach ($handle in $visible) {
    [IntPtr]$result = [IntPtr]::Zero
    if ([WindowSmoke.NativeMethods]::SendMessageTimeout($handle, 0, [IntPtr]::Zero, [IntPtr]::Zero, 2, 1000, [ref]$result) -eq [IntPtr]::Zero) {
      throw "主实例 PID $ProcessId 的可见窗口在 1 秒内未响应 WM_NULL。"
    }
  }
  if ($RequireVisible -and $visible.Count -eq 0) {
    throw "主实例 PID $ProcessId 未显示 pet 顶层窗口；启动握手或窗口展示失败。"
  }
}

function Wait-For-ResponsiveVisibleWindow([int]$ProcessId, [int]$TimeoutMs = 5000) {
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  do {
    try {
      Assert-ProcessResponsive $ProcessId $true
      return
    } catch {
      if ([DateTime]::UtcNow -ge $deadline) { throw }
      Start-Sleep -Milliseconds 200
    }
  } while ($true)
}

function Stop-OnlyStartedBuildProcesses([string]$ExpectedExe) {
  foreach ($processId in @($startedProcessIds)) {
    $running = Get-CimInstance Win32_Process -Filter "ProcessId = $processId" -ErrorAction SilentlyContinue
    if ($null -eq $running) {
      continue
    }
    if ([string]::IsNullOrWhiteSpace($running.ExecutablePath) -or
      (Get-NormalizedPath $running.ExecutablePath) -ne (Get-NormalizedPath $ExpectedExe)) {
      throw "拒绝终止 PID $processId：其路径不是本脚本启动的 D:\H\yunwei 构建产物。"
    }
    Stop-Process -Id $processId -ErrorAction Stop
  }
}

function Backup-Settings {
  $script:backupRoot = Join-Path $env:TEMP ("yunweishou-windows-smoke-" + [Guid]::NewGuid().ToString("N"))
  New-Item -ItemType Directory -Path $script:backupRoot -Force | Out-Null
  $script:settingsExisted = Test-Path -LiteralPath $SettingsPath -PathType Leaf
  if ($script:settingsExisted) {
    Copy-Item -LiteralPath $SettingsPath -Destination (Join-Path $script:backupRoot "settings.json") -Force
  }
}

function Restore-Settings {
  if ($null -eq $script:backupRoot) {
    return
  }
  $backupSettings = Join-Path $script:backupRoot "settings.json"
  if ($script:settingsExisted) {
    New-Item -ItemType Directory -Path (Split-Path -Parent $SettingsPath) -Force | Out-Null
    Copy-Item -LiteralPath $backupSettings -Destination $SettingsPath -Force
  } elseif (Test-Path -LiteralPath $SettingsPath -PathType Leaf) {
    Remove-Item -LiteralPath $SettingsPath -Force
  }
  Remove-Item -LiteralPath $script:backupRoot -Recurse -Force -ErrorAction SilentlyContinue
}

function Write-ObservationSettings {
  $autostartEnabled = $false
  if ($script:settingsExisted) {
    try {
      $previous = Get-Content -LiteralPath (Join-Path $script:backupRoot "settings.json") -Raw | ConvertFrom-Json
      if ($null -ne $previous.autostartEnabled) { $autostartEnabled = [bool]$previous.autostartEnabled }
    } catch {
      $autostartEnabled = $false
    }
  }
  $settings = [ordered]@{
    schemaVersion = 4; scale = "medium"; soundEnabled = $false
    autostartEnabled = $autostartEnabled; hitTestMode = "clickThrough"; positionMode = "fixed"
    homeAnchor = [ordered]@{
      monitorId = $null; normalizedAnchorX = 0.86; normalizedAnchorY = 1.0
      reference = "spriteBottomCenter"; footingPreference = "desktopWorkArea"; lastKnownGoodAtMs = 0
    }
    rhythmPreset = "default"; speechFrequency = "default"; displayMode = "aboveNormalWindows"
    hideRules = @(); tutorialStep = 3
  }
  New-Item -ItemType Directory -Path (Split-Path -Parent $SettingsPath) -Force | Out-Null
  $settingsJson = $settings | ConvertTo-Json -Depth 5
  [System.IO.File]::WriteAllText($SettingsPath, $settingsJson, [System.Text.UTF8Encoding]::new($false))
}

function Get-ProcessTreeIds([int]$RootProcessId) {
  $all = @(Get-CimInstance Win32_Process)
  $ids = [System.Collections.Generic.HashSet[int]]::new()
  [void]$ids.Add($RootProcessId)
  do {
    $changed = $false
    foreach ($process in $all) {
      if ($ids.Contains([int]$process.ParentProcessId) -and $ids.Add([int]$process.ProcessId)) { $changed = $true }
    }
  } while ($changed)
  return @($ids)
}

function Get-ResourceSample([int]$RootProcessId) {
  [long]$workingSet = 0
  [double]$cpuSeconds = 0
  $count = 0
  foreach ($id in @(Get-ProcessTreeIds $RootProcessId)) {
    try {
      $process = Get-Process -Id $id -ErrorAction Stop
      $workingSet += $process.WorkingSet64
      $cpuSeconds += $process.TotalProcessorTime.TotalSeconds
      $count += 1
    } catch { }
  }
  return [pscustomobject]@{
    sampledAt = (Get-Date).ToUniversalTime().ToString("o")
    processCount = $count; WorkingSet64 = $workingSet; TotalProcessorTime = $cpuSeconds
  }
}

function Get-RuntimeMilestones([datetime]$Since) {
  if (-not (Test-Path -LiteralPath $DiagnosticPath -PathType Leaf)) { return @() }
  $sinceUnixMs = [DateTimeOffset]::new($Since.ToUniversalTime()).ToUnixTimeMilliseconds()
  $records = [System.Collections.Generic.List[object]]::new()
  foreach ($line in @(Get-Content -LiteralPath $DiagnosticPath -ErrorAction SilentlyContinue)) {
    try {
      $record = $line | ConvertFrom-Json
      if ($null -ne $record.milestone -and [uint64]$record.timestampMs -ge $sinceUnixMs) { $records.Add($record) }
    } catch { }
  }
  return @($records)
}

function Assert-RuntimeMilestones($Milestones, [switch]$Activity, [switch]$Ambient, [switch]$RegularAmbient) {
  $session = @($Milestones | Where-Object { $_.milestone -ceq "visibleSessionStarted" } | Select-Object -First 1)
  if (($Activity -or $Ambient -or $RegularAmbient) -and $session.Count -eq 0) {
    throw "诊断日志缺少 visibleSessionStarted，无法建立本次运行的单调时间基线。"
  }
  if ($Activity) {
    $epoch = [uint64]$session[0].visibleSessionEpoch
    $started = [uint64]$session[0].runtimeElapsedMs
    $inPlace = @($Milestones | Where-Object {
      $_.milestone -ceq "inPlaceStarted" -and [uint64]$_.visibleSessionEpoch -eq $epoch -and
        [uint64]$_.runtimeElapsedMs -ge $started -and [uint64]$_.runtimeElapsedMs -le ($started + 10000)
    })
    $motion = @($Milestones | Where-Object {
      $_.milestone -ceq "motionCompleted" -and [uint64]$_.visibleSessionEpoch -eq $epoch -and
        [uint64]$_.runtimeElapsedMs -ge $started -and [uint64]$_.runtimeElapsedMs -le ($started + 90000)
    })
    if ($inPlace.Count -eq 0) { throw "可见会话开始后 10 秒内没有权威 inPlaceStarted。" }
    if ($motion.Count -eq 0) { throw "可见会话开始后 90 秒内没有权威 motionCompleted。" }
  }
  $ambientBubbles = @($Milestones | Where-Object {
    $_.milestone -ceq "bubblePresented" -and $_.bubbleSource -ceq "ambient"
  })
  if ($Ambient -and $ambientBubbles.Count -lt 1) { throw "观测期内没有已呈现的 ambient bubble。" }
  if ($RegularAmbient -and $ambientBubbles.Count -lt 2) { throw "观测期内没有首句加至少一次后续 ambient bubble。" }
}

try {
  if ($RequireActivity -and $ObservationSeconds -lt 95) {
    throw "RequireActivity 至少需要 ObservationSeconds=95。"
  }
  if ($RequireAmbient -and $ObservationSeconds -lt 300) {
    throw "RequireAmbient 至少需要 ObservationSeconds=300，以覆盖 2–4 分钟首次说话窗口。"
  }
  if ($RequireRegularAmbient -and $ObservationSeconds -lt 1200) {
    throw "RequireRegularAmbient 至少需要 ObservationSeconds=1200，以覆盖首次 2–4 分钟和后续 8–15 分钟窗口。"
  }
  if (-not (Test-Path -LiteralPath $AllowedBuildRoot -PathType Container)) {
    throw "找不到允许的构建根目录 $AllowedBuildRoot。"
  }
  $resolvedTarget = (Resolve-Path -LiteralPath $TargetExe -ErrorAction Stop).Path
  if (-not (Test-PathInside $resolvedTarget $AllowedBuildRoot)) {
    throw "TargetExe 必须位于 $AllowedBuildRoot；拒绝运行 $resolvedTarget。"
  }
  if (Test-PathInside $resolvedTarget $ProtectedInstallRoot) {
    throw "拒绝运行受保护安装目录中的可执行文件：$resolvedTarget。"
  }

  Assert-NoConflictingProcess
  Backup-Settings
  Write-ObservationSettings
  New-Item -ItemType Directory -Path $EvidenceRoot -Force | Out-Null
  $evidenceDirectory = Join-Path $EvidenceRoot (Get-Date -Format "yyyyMMdd-HHmmss")
  New-Item -ItemType Directory -Path $evidenceDirectory -Force | Out-Null
  $startedAt = Get-Date
  Write-Host "启动测试构建：$resolvedTarget"
  $primary = Start-Process -FilePath $resolvedTarget -PassThru
  $startedProcessIds.Add($primary.Id)
  Wait-For-ResponsiveVisibleWindow $primary.Id
  $windowSamples.Add((Wait-For-WindowContract $primary.Id))
  $resourceSamples.Add((Get-ResourceSample $primary.Id))

  for ($attempt = 1; $attempt -le $RelaunchCount; $attempt++) {
    $second = Start-Process -FilePath $resolvedTarget -PassThru
    $startedProcessIds.Add($second.Id)
    if (-not $second.WaitForExit($SecondInstanceTimeoutMs)) {
      throw "第 $attempt 次第二实例未在 $SecondInstanceTimeoutMs ms 内退出；单实例交接可能失败。"
    }
    Assert-ProcessResponsive $primary.Id
    [void](Assert-WindowContract $primary.Id)
  }

  $observationDeadline = (Get-Date).AddSeconds($ObservationSeconds)
  while ((Get-Date) -lt $observationDeadline) {
    Start-Sleep -Seconds $SampleIntervalSeconds
    Assert-ProcessResponsive $primary.Id
    $windowSamples.Add((Assert-WindowContract $primary.Id))
    $resourceSamples.Add((Get-ResourceSample $primary.Id))
  }

  Start-Sleep -Seconds 2
  $appHangReports = @(Get-NewAppHangReports -Since $startedAt -ExpectedExe $resolvedTarget)
  if ($appHangReports.Count -gt 0) {
    throw "检测到本次测试产生的 AppHang WER 报告：$($appHangReports -join '; ')"
  }
  $milestones = @(Get-RuntimeMilestones -Since $startedAt)
  Assert-RuntimeMilestones $milestones -Activity:$RequireActivity -Ambient:$RequireAmbient -RegularAmbient:$RequireRegularAmbient
  if (($RequireAmbient -or $RequireRegularAmbient) -and @($windowSamples | Where-Object { $null -ne $_.bubble -and $_.bubble.visible }).Count -eq 0) {
    throw "日志记录了说话要求，但采样中从未观察到独立可见 bubble HWND。"
  }
  $evidence = [ordered]@{
    schemaVersion = 1
    result = "passed"
    startedAt = $startedAt.ToUniversalTime().ToString("o")
    completedAt = (Get-Date).ToUniversalTime().ToString("o")
    targetExe = $resolvedTarget
    targetSha256 = (Get-FileHash -LiteralPath $resolvedTarget -Algorithm SHA256).Hash.ToLowerInvariant()
    primaryProcessId = $primary.Id
    relaunchCount = $RelaunchCount
    observationSeconds = $ObservationSeconds
    sampleIntervalSeconds = $SampleIntervalSeconds
    requirements = [ordered]@{ activity = [bool]$RequireActivity; ambient = [bool]$RequireAmbient; regularAmbient = [bool]$RequireRegularAmbient }
    windowSamples = @($windowSamples)
    resourceSamples = @($resourceSamples)
    runtimeMilestones = @($milestones)
    appHangReports = @($appHangReports)
  }
  $evidencePath = Join-Path $evidenceDirectory "evidence.json"
  $evidence | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $evidencePath -Encoding UTF8
  Write-Host "PASS: 精确 pet/bubble 窗口契约、主实例存活、$RelaunchCount 次第二实例交接和 WER 检查通过。证据：$evidencePath"
}
finally {
  try {
    if ($null -ne $resolvedTarget) {
      Stop-OnlyStartedBuildProcesses $resolvedTarget
    }
  }
  finally {
    Restore-Settings
  }
}
