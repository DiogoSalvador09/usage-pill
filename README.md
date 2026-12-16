<div align="center">

# Usage Pill

**A small always-on-top pill for Windows that shows how much of your Claude usage limit you have used.**

[![Latest release](https://img.shields.io/github/v/release/DiogoSalvador09/usage-pill?style=flat-square&color=111111&label=release)](https://github.com/DiogoSalvador09/usage-pill/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-111111?style=flat-square)](LICENSE)
[![Platform: Windows 10/11](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-111111?style=flat-square)](#requirements)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-111111?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org)

<br>

<img src="docs/pill.png" width="720" alt="The usage pill showing the Claude logo and 42%">

<br><br>

### [Download Usage Pill for Windows](https://github.com/DiogoSalvador09/usage-pill/releases/latest)

Free and open source. One small file, no account.

</div>

<br>

Usage Pill sits in a corner of your screen and shows the share of your Claude 5-hour usage limit you have used, the same number as **Settings › Usage** on claude.ai. It uses the login Claude Code already saved on your PC, so there is nothing to set up.

It is an unofficial tool and is not made by or affiliated with Anthropic.

## Contents

- [Features](#features)
- [Requirements](#requirements)
- [Install](#install)
- [Usage](#usage)
- [How it works](#how-it-works)
- [Privacy](#privacy)
- [Build from source](#build-from-source)
- [Uninstall](#uninstall)
- [Credits](#credits)
- [License](#license)

## Features

| | |
|---|---|
| **Only there when it matters** | Hidden while you are under 1%. It fades in once you start using Claude, and goes away again when the limit resets. |
| **Liquid glass** | Clear glass with a bright top edge and a warm glow behind the logo. On a bright wallpaper it turns white with dark text. |
| **Colour warnings** | The number turns amber at 80% and red at 95%. |
| **Details on hover** | Hover to see when the limit resets and how much of your weekly limit you have used. The bubble opens on whichever side fits on the screen. |
| **Stays out of the way** | 24 px tall, never takes focus, and remembers where you drag it. Right-click to hide it for an hour. |
| **Tray icon** | Click the Claude logo in the notification area to turn the pill off or on. Hover it to see your usage. |
| **Updates itself** | When there is a new release, the right-click menu shows **Update to vX.Y.Z**. The download is checked against its SHA-256 before it is used. |

<div align="center">
<img src="docs/levels.png" width="720" alt="The pill at 42%, 85% (amber) and 97% (red)">
<br><br>
<img src="docs/light.png" width="720" alt="The white glass on a light wallpaper">
<br><br>
<img src="docs/hover.png" width="720" alt="The hover bubble with the reset time and weekly usage">
</div>

## Requirements

- Windows 10 or 11 (64-bit)
- [Claude Code](https://docs.anthropic.com/en/docs/claude-code) signed in with a Claude Pro or Max account. Usage Pill reads the login it saves.

## Install

1. Download [`usage-pill-windows-x64.exe`](https://github.com/DiogoSalvador09/usage-pill/releases/latest) from the latest release.
2. Run it.

Usage Pill copies itself to `%LOCALAPPDATA%\Programs\UsagePill` and starts with Windows. No administrator rights are needed. Nothing shows until your usage is at 1% or more.

### "Windows protected your PC"

Usage Pill is not code-signed, so Windows SmartScreen may show a blue "Windows protected your PC" window the first time you run it. Click **More info**, then **Run anyway**. Every release is built from this repository by [GitHub Actions](.github/workflows/release.yml) and comes with a `.sha256` file so you can check your download.

## Usage

| Action | What it does |
|---|---|
| Hover | Shows the reset time and your weekly usage |
| Drag | Moves the pill. It stays there after a restart |
| Right-click | Menu: **Show pill**, **Hide for 1 hour**, **Start with Windows**, **Quit** (and **Update** when there is one) |
| Click the tray icon | Turns the pill off or on. Right-click it for the same menu |

<div align="center">
<img src="docs/menu.png" width="720" alt="The right-click menu, normal and with an update available">
</div>

## How it works

Every 2 minutes, Usage Pill reads the access token Claude Code keeps in `%USERPROFILE%\.claude\.credentials.json` and asks Anthropic's usage endpoint (`api.anthropic.com/api/oauth/usage`) for your current numbers. If the token has expired, the pill hides until Claude Code refreshes it the next time you use it. If the server says it is getting too many requests, the pill keeps showing the last number and waits before asking again.

That endpoint is not a documented public API, so it may change without notice; if it does, the pill hides and the problem is written to the log.

The pill is drawn by its own small renderer (Rust and the Win32 API, no web view), so it uses very little memory and CPU.

## Privacy

- The credential file is only **read**. Usage Pill never changes it, never refreshes the token and never stores it anywhere else.
- The token is sent only to `api.anthropic.com`, the same place Claude Code sends it.
- The only other network request is an update check against this repository's [GitHub Releases](https://github.com/DiogoSalvador09/usage-pill/releases), at most once a day.
- No usage data, analytics or crash reports are sent anywhere. The pill's position, update state and a small log are kept in `%LOCALAPPDATA%\usage-pill`.

## Build from source

You need [Rust](https://rustup.rs) (stable) and the [Visual Studio Build Tools](https://visualstudio.microsoft.com/downloads/) with the **Desktop development with C++** workload.

```powershell
git clone https://github.com/DiogoSalvador09/usage-pill.git
cd usage-pill
cargo build --release
```

The program is at `target\release\usage-pill.exe`. A build run from `target\` stays where it is instead of installing itself.

Useful flags:

| Flag | What it does |
|---|---|
| `--check` | Fetches your usage once and writes the result to `%LOCALAPPDATA%\usage-pill\log.txt` |
| `--shots <folder>` | Renders the pill, bubble and menu to PNG files |

Set `USAGE_PILL_FAKE=claude=42` to show a made-up number instead of calling the network.

## Uninstall

Run this in PowerShell:

```powershell
& "$env:LOCALAPPDATA\Programs\UsagePill\usage-pill.exe" --uninstall
```

It quits the pill, removes it from startup and deletes the program folder. Add `--purge` to also delete its settings and log.

## Credits

- Claude logo from [Simple Icons](https://simpleicons.org). Claude and the Claude logo are trademarks of Anthropic.
- Uses [resvg](https://github.com/linebender/resvg), [ureq](https://github.com/algesten/ureq) and [windows-sys](https://github.com/microsoft/windows-rs).
- The right-click menu matches [Sussurro](https://github.com/DiogoSalvador09/sussurro).

## License

[MIT](LICENSE)
