# E2E-проверка M0: трей → хоткей Ctrl+Alt+Space → захват выделенного (UIA) → перевод OpenRouter.
#
# Что делает:
#   1. Запускает release-сборку cursor-translate.exe с изолированным CURSOR_TRANSLATE_HOME.
#   2. Открывает Chrome с scripts/e2e-page.html (абзац выделен скриптом), жмёт Ctrl+A.
#   3. Кладёт в буфер маркер и шлёт Ctrl+Alt+Space через keybd_event.
#   4. Ждёт перевод и печатает лог приложения; проверяет, что буфер не изменился.
#
# Требования: Windows, Chrome, запуск из интерактивной сессии (нужен рабочий стол).
# Использование (из корня репозитория):
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\e2e-hotkey.ps1
param(
    [string]$Exe = "$PSScriptRoot\..\target\release\cursor-translate.exe",
    [string]$Chrome = "C:\Program Files\Google\Chrome\Application\chrome.exe",
    [int]$WaitSeconds = 15
)

Add-Type -AssemblyName System.Windows.Forms
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class E2E {
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] public static extern uint MapVirtualKey(uint code, uint mapType);
}
"@

function Press([byte]$vk) {
    $sc = [byte][E2E]::MapVirtualKey($vk, 0)
    [E2E]::keybd_event($vk, $sc, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40
    [E2E]::keybd_event($vk, $sc, 2, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40
}

$Exe = (Resolve-Path $Exe).Path
$page = (Resolve-Path "$PSScriptRoot\e2e-page.html").Path -replace '\\', '/'
$cthome = Join-Path $env:TEMP "ct-home-e2e"
$profileDir = Join-Path $env:TEMP "ct-chrome-profile"
if (Test-Path $cthome) { Remove-Item $cthome -Recurse -Force }
$env:CURSOR_TRANSLATE_HOME = $cthome

$tray = Start-Process $Exe -PassThru
Start-Sleep -Milliseconds 2500

Start-Process $Chrome -ArgumentList "--user-data-dir=$profileDir", "--no-first-run", "--no-default-browser-check", "--new-window", "file:///$page" | Out-Null
$w = $null
for ($i = 0; $i -lt 40 -and -not $w; $i++) {
    Start-Sleep -Milliseconds 400
    $w = Get-Process chrome -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 -and $_.MainWindowTitle -like "*CT Browser*" } | Select-Object -First 1
}
if (-not $w) { "Chrome window not found"; Stop-Process -Id $tray.Id -Force -ErrorAction SilentlyContinue; exit 1 }
$h = [IntPtr]$w.MainWindowHandle
[E2E]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero); [E2E]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
[E2E]::SetForegroundWindow($h) | Out-Null
Start-Sleep -Milliseconds 500
Press 0x41   # 'A' = Ctrl+A: выделить весь текст страницы
Start-Sleep -Milliseconds 400
Set-Clipboard -Value "SENTINEL-E2E"

# Ctrl+Alt+Space
[E2E]::keybd_event(0x11, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 50
[E2E]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 50
Press 0x20   # VK_SPACE
[E2E]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero); Start-Sleep -Milliseconds 50
[E2E]::keybd_event(0x11, 0, 2, [UIntPtr]::Zero)

Start-Sleep -Seconds $WaitSeconds
$clip = Get-Clipboard -Raw
"clipboard_untouched=" + ($clip -eq "SENTINEL-E2E")

Stop-Process -Id $tray.Id -Force -ErrorAction SilentlyContinue
Get-CimInstance Win32_Process -Filter "Name='chrome.exe'" | Where-Object { $_.CommandLine -like "*ct-chrome-profile*" } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }

$log = Join-Path $cthome "logs\app.log"
if (Test-Path $log) {
    "--- app.log ---"
    Get-Content $log -Encoding UTF8
} else {
    "no log at $log"
}
