# Taskbar Vitals — CPU, RAM, GPU usage and weather in the Windows 11 taskbar

**A tiny, native system monitor that lives inside the Windows taskbar.** Taskbar Vitals shows
live **CPU usage, RAM usage and GPU usage** (NVIDIA) plus the **current weather** at the left end
of the Windows 11 taskbar, where the Widgets weather button normally sits. Click it for
60-second graphs. One 350 KB executable, written in Rust, no installer, no runtime, no account.

![Taskbar Vitals: weather, CPU, RAM and GPU usage inside the Windows 11 taskbar](docs/taskbar-strip.png)

<img src="docs/graph-panel.png" alt="Taskbar Vitals graph panel: 60-second CPU, RAM and GPU usage history with GPU memory and temperature" width="320">

## Features

- **Inside the taskbar, not on top of it.** The strip is part of the taskbar: no floating
  window, no "always on top" fight, and it hides with the taskbar in full-screen games and
  when the taskbar auto-hides.
- **CPU, RAM and GPU at a glance.** A ring and a percentage for each, updated every second.
  Values of 90% and above turn orange.
- **Claude Code limits** (optional): how much of your 5-hour and weekly plan limit is used, and
  when each resets. See [Claude Code usage](#claude-code-usage).
- **Weather** with a Fluent color icon, temperature and conditions, updated every 15 minutes.
  °C or °F, following your Windows region by default.
- **Graphs on click.** 60 seconds of history for CPU, RAM and GPU, with used/total memory,
  GPU memory and GPU temperature.
- **Light on resources.** About 0% CPU and roughly 40 MB of memory. It draws in software, so
  the GPU driver is never woken up and the GPU numbers are not skewed by the monitor itself.
- **Survives Explorer restarts** and puts itself back on the taskbar.
- **Starts with Windows** (optional, from the right-click menu).
- Optional classic **tray icon** with three live bars and a tooltip.

## Install

1. Download **`vitals.exe`** from the
   [latest release](https://github.com/mr-abdellah/taskbar-vitals/releases/latest)
   and put it somewhere permanent, for example `%LOCALAPPDATA%\Programs\vitals\vitals.exe`.
2. Run it. The strip appears at the left end of the taskbar.
3. Right-click the strip and tick **Start with Windows**.

The exe is not code-signed, so Windows SmartScreen may say "Windows protected your PC" the
first time: choose **More info > Run anyway**. Each release lists the file's SHA-256, which you
can compare with `Get-FileHash vitals.exe` in PowerShell. Or [build it yourself](#build-from-source).

Windows 11 shows its own Widgets weather button in the same place. Turn it off in
**Settings > Personalization > Taskbar > Widgets** (Win+W still opens Widgets).

**Uninstall:** right-click the strip, untick *Start with Windows*, choose *Close Vitals*,
delete the exe. Settings live in `HKCU\Software\Vitals`; delete that key too if you like.

## Use

| Action | What happens |
| --- | --- |
| Click the strip | Opens the graph panel above it; click again or press Esc to close |
| Right-click the strip | °C / °F, tray icon on/off, Start with Windows, Close |
| Run `vitals.exe` again | Opens the panel of the copy that is already running |

## Claude Code usage

Claude Code passes your plan limits to its status line command. `tools/claude-usage.sh` is such a
command: it saves the numbers for Vitals and prints nothing. It needs Bash (on Windows, the one
that comes with Git) and a Claude subscription.

1. Create the folder `%LOCALAPPDATA%\Vitals` and copy `tools/claude-usage.sh` to `~/.claude/`.
2. Add this to `~/.claude/settings.json`, with your own user name:

```json
"statusLine": {
  "type": "command",
  "command": "bash ~/.claude/claude-usage.sh C:/Users/YOU/AppData/Local/Vitals/claude-windows.txt"
}
```

For Claude Code inside WSL, do the same there with
`/mnt/c/Users/YOU/AppData/Local/Vitals/claude-wsl.txt`. Vitals combines both, so use one account.

Vitals shows the limits Claude Code reports; sometimes that is only the weekly one.
The numbers refresh with every Claude Code answer. Use in the Claude app or on the web counts
towards the same limits, but shows up only after the next Claude Code answer.

## Requirements

- **Windows 11** (tested on 26H2). Windows 10 is untested.
- **GPU usage needs an NVIDIA GPU** (read through NVML, which ships with the NVIDIA driver).
  Without one, the GPU ring shows "–". AMD and Intel GPUs are not supported yet.
- **Weather needs location access for desktop apps**
  (Settings > Privacy & security > Location > *Let desktop apps access your location*).
  Without it, the strip simply shows CPU, RAM and GPU.

## Privacy

- Your position comes from the Windows location service and is **rounded to about 1 km**
  before it is used or stored.
- That rounded position is sent to [Open-Meteo](https://open-meteo.com/) to get the weather.
  Nothing else leaves your PC: no telemetry, no account, no API key, no other servers.

## How it works

- **The strip** is a layered child window of the taskbar (`Shell_TrayWnd`), drawn with
  Direct2D into a 32-bit bitmap and shown with per-pixel alpha (`UpdateLayeredWindow`), so the
  taskbar's own background, including translucent themes, shows through.
- **CPU** load comes from `GetSystemTimes`, **RAM** from `GlobalMemoryStatusEx`, **GPU** load,
  memory and temperature from NVIDIA's NVML.
- **Weather**: `Windows.Devices.Geolocation` for the position, WinHTTP for the request,
  Open-Meteo for the forecast. All of it runs on a background thread.
- No dependencies beyond Microsoft's [`windows`](https://github.com/microsoft/windows-rs) crate.

## Build from source

Taskbar Vitals is cross-compiled from Linux or WSL with the MinGW toolchain:

```bash
# one time
rustup target add x86_64-pc-windows-gnu
sudo apt install gcc-mingw-w64-x86-64      # provides x86_64-w64-mingw32-windres

# build: runs clippy, then writes ./vitals.exe
./build.sh
```

On Windows itself, `cargo build --release --target x86_64-pc-windows-gnu` works as long as
MinGW's `x86_64-w64-mingw32-windres` is on `PATH` (it embeds the icon and manifest).

### Settings (registry)

`HKCU\Software\Vitals`

| Value | Meaning |
| --- | --- |
| `Units` (DWORD) | 0 = follow Windows region, 1 = °C, 2 = °F |
| `Tray` (DWORD) | 1 = also show the tray icon |
| `Location` (string) | Last known position, `lat,lon`, two decimals |

Start with Windows uses the usual `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `Vitals`.

## FAQ

**How do I show CPU and RAM usage on the Windows 11 taskbar?**
Run Taskbar Vitals. It draws CPU, RAM and GPU usage right inside the taskbar, next to the Start
button area, and updates them every second.

**Does it work with Windhawk, TranslucentTB or other taskbar themes?**
Yes. It is drawn with transparency on top of whatever the taskbar looks like. It was built on
a taskbar styled with Windhawk's Windows 11 Taskbar Styler.

**Does it show over full-screen games?**
No. It is part of the taskbar, so it disappears whenever the taskbar does.

**Can it replace the Windows 11 weather widget?**
Yes. Turn off the Widgets button and the strip takes its place, with the weather plus your
system stats.

**Is it safe? Does it need admin rights?**
It runs as a normal user, never asks for elevation and installs no services or drivers.
The whole source is in this repository.

## Credits

- Weather data by [Open-Meteo.com](https://open-meteo.com/) (CC BY 4.0).
- Weather icons are Windows' own Segoe UI Emoji (Fluent) glyphs, drawn by DirectWrite.

## License

[MIT](LICENSE) © 2026 Abdellah Belkaid
