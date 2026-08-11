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

  [string]$TargetExe = (Join-Path $PSScriptRoot "..\src-tauri\target\x86_64-pc-windows-msvc\release\yunweishou_desktop.exe"),

  [ValidateRange(1000, 30000)]
  [int]$SecondInstanceTimeoutMs = 6000
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$AllowedBuildRoot = "D:\H\yunwei"
$ProtectedInstallRoot = "D:\H\云尾兽"
$ProcessName = "yunweishou_desktop.exe"
$SettingsPath = Join-Path $env:APPDATA "com.yunweishou.desktop\settings.json"
$WerRoot = "C:\ProgramData\Microsoft\Windows\WER\ReportArchive"
$startedProcessIds = [System.Collections.Generic.List[int]]::new()
$backupRoot = $null
$settingsExisted = $false
$resolvedTarget = $null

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
  $running = Get-YunweishouProcesses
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
namespace WindowSmoke {
  public static class NativeMethods {
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc callback, IntPtr lParam);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsHungAppWindow(IntPtr hWnd);
    [DllImport("user32.dll", SetLastError=true)] public static extern IntPtr SendMessageTimeout(
      IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam, uint flags, uint timeout, out IntPtr result);
  }
}
"@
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
  $deadline = [Environment]::TickCount64 + $TimeoutMs
  do {
    try {
      Assert-ProcessResponsive $ProcessId $true
      return
    } catch {
      if ([Environment]::TickCount64 -ge $deadline) { throw }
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

try {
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
  $startedAt = Get-Date
  Write-Host "启动测试构建：$resolvedTarget"
  $primary = Start-Process -FilePath $resolvedTarget -PassThru
  $startedProcessIds.Add($primary.Id)
  Wait-For-ResponsiveVisibleWindow $primary.Id

  for ($attempt = 1; $attempt -le $RelaunchCount; $attempt++) {
    $second = Start-Process -FilePath $resolvedTarget -PassThru
    $startedProcessIds.Add($second.Id)
    if (-not $second.WaitForExit($SecondInstanceTimeoutMs)) {
      throw "第 $attempt 次第二实例未在 $SecondInstanceTimeoutMs ms 内退出；单实例交接可能失败。"
    }
    Assert-ProcessResponsive $primary.Id
  }

  Start-Sleep -Seconds 2
  $appHangReports = Get-NewAppHangReports -Since $startedAt -ExpectedExe $resolvedTarget
  if ($appHangReports.Count -gt 0) {
    throw "检测到本次测试产生的 AppHang WER 报告：$($appHangReports -join '; ')"
  }
  Write-Host "PASS: 主实例存活、$RelaunchCount 次第二实例交接完成，未发现新的 AppHang WER 报告。"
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
