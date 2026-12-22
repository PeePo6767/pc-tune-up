# PC Tune-Up

A small tune-up app for Windows. It shows what is slowing your PC down and what is filling the drive, then lets you decide what to do about it.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/overview-dark.png">
  <img alt="The Overview page: 45.5 GB can be freed, with a map of the drive and live memory and processor charts" src="docs/overview-light.png">
</picture>

## Download

Get `PC Tune-Up.exe` from the [latest release](../../releases/latest) and run it. There is nothing to install.

It needs 64-bit Windows 10 or 11 and has been tested on Windows 11. The file isn't code-signed, so Windows may show a "Windows protected your PC" message the first time. If you would rather not trust a download, [build it yourself](#build-it-yourself); it takes a few seconds.

## What it does

| Page | |
|---|---|
| **Overview** | How much space you can get back, live memory and processor use, and what is worth a look |
| **Cleanup** | Temporary files, crash dumps, browser caches, shader caches, npm and pip caches, the Recycle Bin |
| **Large files** | The 100 biggest files on your drives. It only lists them and never deletes |
| **Startup apps** | Switches apps on or off at startup, using the same setting as Task Manager |
| **Running apps** | Memory and processor use per app, with a polite way to close one |
| **Network** | Live speed and ping, a list of proxies you can test and switch, DNS servers with a speed test |
| **Speed settings** | Power plan, animations, transparency, Game Mode, game capture |

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/cleanup-dark.png">
  <img alt="The Cleanup page, with sizes next to each kind of file" src="docs/cleanup-light.png">
</picture>

## How it stays safe

- Nothing is deleted until you confirm a list of what will go. Deleted files do not go to the Recycle Bin.
- Temporary files are only removed after 7 days without use. Files in use are skipped.
- It never follows links to other folders, and refuses to empty Windows, Documents, Desktop, Downloads and similar folders, even if a setting points there.
- A browser's cache is left alone while that browser is open.
- Proxies and DNS servers are tested before they are switched on, because a dead one stops websites from loading.
- It runs without administrator rights and asks only when a change needs them.

It has no registry cleaner and no "RAM booster". Those don't make a PC faster.

## What it sends

There is no telemetry and no account. The app uses the network only on the Network page:

- a ping to `1.1.1.1` and to your router every two seconds while the page is open
- lookups of `www.microsoft.com` when you test or change DNS servers
- a small page from `microsoft.com` or `msftconnecttest.com`, loaded through a proxy when you test it or turn it on

Your proxy list is a text file in `%APPDATA%\PC Tune-Up`. Proxy passwords are never stored. SOCKS proxies are not supported.

## Build it yourself

The app uses the C# compiler that comes with Windows, so you don't need Visual Studio or an SDK.

```powershell
powershell -ExecutionPolicy Bypass -File build.ps1          # builds PC Tune-Up.exe
powershell -ExecutionPolicy Bypass -File build.ps1 -Test    # runs the checks
```

The checks work on dummy files and a made-up registry key and network connection. They need internet access, and a few read your real settings and write the same value back.

That compiler only understands C# 5, so newer syntax such as `$"..."` and `?.` won't build.

| File | |
|---|---|
| `src/Cleaner.cs` | What can be cleaned, and the rules that protect everything else |
| `src/Startup.cs` | Startup apps |
| `src/SystemState.cs` | Memory, processor, disk and running apps |
| `src/Network.cs` | Proxy, DNS and connection |
| `src/Tools.cs` | Large files, power plans, Windows settings |
| `src/Advisor.cs` | Decides what the Overview says |
| `src/MainView.cs`, `src/NetworkPage.cs` | The window |
| `src/MainWindow.xaml` | Layout and styles |

Bug reports and pull requests are welcome. If you change `Cleaner.cs`, please add a check for it in `tests/Tests.cs`.

## License

[MIT](LICENSE)
