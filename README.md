# PC Tune-Up

A small tune-up app for Windows. It shows what is slowing your PC down and what is filling the drive, then lets you decide what to do about it.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/overview-dark.png">
  <img alt="The Overview page: 45.5 GB can be freed. The drive is half a ring made of dots, with what can be cleared in lime and a dust bunny on top" src="docs/overview-light.png">
</picture>

## Download

Get `PC.Tune-Up.exe` from the [latest release](../../releases/latest) and run it. There is nothing to install.

It needs 64-bit Windows 10 or 11 and has been tested on Windows 11. The file isn't code-signed, so Windows may show a "Windows protected your PC" message the first time. If you would rather not trust a download, [build it yourself](#build-it-yourself); it takes a few minutes.

## What it does

| Page | |
|---|---|
| **Overview** | Your drive as a ring of dots, how much space you can get back, memory and processor use, and what else is worth a look. The dust bunny can be picked up and thrown |
| **Cleanup** | Temporary files, crash dumps, shader caches, developer caches, the Recycle Bin, and the caches of browsers and apps such as Discord, Steam, Spotify, Teams and VS Code |
| **Large files** | The 100 biggest files on your drives. It only lists them and never deletes |
| **Drive care** | Optimizes the drive, removes replaced Windows updates, and turns off hibernation to get its space back |
| **Uninstall apps** | Runs an app's own uninstaller, then finds what it left behind: folders, settings, shortcuts, registry entries, services, scheduled tasks and firewall rules. You choose what goes |
| **Startup apps** | Switches apps on or off at startup, including those from the Microsoft Store, using the same setting as Task Manager |
| **Running apps** | Memory and processor use per app. Slow one down so everything else goes first, or ask it to close |
| **Network** | Live speed and ping, a list of proxies you can test and switch, DNS servers with a speed test |
| **Speed settings** | Power plan, animations, menu delay, transparency, suggested apps, Game Mode, windowed games and game capture, one by one or all at once. Also tells you when your screen or memory runs below its full speed |

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/cleanup-dark.png">
  <img alt="The Cleanup page, with sizes next to each kind of file and a row of dots for how much is selected" src="docs/cleanup-light.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/running-dark.png">
  <img alt="The Running apps page, with memory and processor use, and buttons to slow down or close each app" src="docs/running-light.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/uninstall-dark.png">
  <img alt="The Uninstall apps page, with the maker, version, date and size of each app" src="docs/uninstall-light.png">
</picture>

## How it stays safe

- Nothing is deleted until you confirm a list of what will go. What Cleanup deletes does not go to the Recycle Bin.
- What an uninstalled app left behind only counts when it points into the app's own folder or is named exactly like the app. Anything doubtful is not ticked, and nothing that another installed app uses is offered.
- Leftovers go to the Recycle Bin and registry entries are saved to a file first, unless you switch that off.
- Temporary files are only removed after 7 days without use. Files in use are skipped.
- It never follows links to other folders, and refuses to empty Windows, Documents, Desktop, Downloads and similar folders, even if a setting points there.
- The cache of a browser or app is left alone while it is open. Sign-ins, messages and settings are kept in other folders, which are never touched.
- "Use fastest settings" notes your own settings first, so you can put them back later.
- Drive care uses the tools that come with Windows (`defrag`, `DISM` and `powercfg`), and asks before it removes anything.
- Proxies and DNS servers are tested before they are switched on, because a dead one stops websites from loading.
- It runs without administrator rights and asks only when a change needs them.

It has no general registry cleaner and no "RAM booster". Those don't make a PC faster. Registry entries are only removed together with the app they belonged to.

## What it sends

There is no telemetry and no account. The app uses the network only on the Network page:

- a ping to `1.1.1.1` and to your router every two seconds while the page is open
- lookups of `www.microsoft.com` when you test or change DNS servers
- a small page from `microsoft.com` or `msftconnecttest.com`, loaded through a proxy when you test it or turn it on

Your proxy list and the settings to put back are text files in `%APPDATA%\PC Tune-Up`. Proxy passwords are never stored. SOCKS proxies are not supported.

## Build it yourself

The app is written in Rust. You need [Rust](https://rustup.rs) and Microsoft's C++ build tools, which the Rust installer offers to add.

```powershell
powershell -ExecutionPolicy Bypass -File build.ps1          # builds PC Tune-Up.exe
powershell -ExecutionPolicy Bypass -File build.ps1 -Test    # runs the checks
```

The first build takes a few minutes because it also compiles the libraries. If the linker says it can't open a file, move the project to a folder with a shorter path.

The checks work on dummy files and made-up registry keys and a made-up network connection. They need internet access, and a few read your real settings and write the same value back.

| File | |
|---|---|
| `src/cleaner.rs` | What can be cleaned, and the rules that protect everything else |
| `src/apps.rs` | The installed apps, and running their uninstallers |
| `src/leftovers.rs`, `src/remove.rs` | What an app leaves behind, what may never be removed, and removing the rest |
| `src/startup.rs` | Startup apps |
| `src/system.rs` | Memory, processor, disk and running apps |
| `src/care.rs` | Drive optimization, replaced updates and hibernation |
| `src/hardware.rs` | Screen and memory speed |
| `src/files.rs` | Large files |
| `src/network.rs`, `src/proxy.rs` | Connection, DNS and proxies |
| `src/settings.rs` | Power plans, Windows settings, and putting them back |
| `src/advisor.rs` | Decides what the Overview says |
| `src/ui/` | The window, with one file per page |

The window is drawn with [egui](https://github.com/emilk/egui) through DirectX 12, and uses the fonts that come with Windows.

Version 1 was written in C#. Its code is still available under the [v1.0.0 tag](../../tree/v1.0.0).

Bug reports and pull requests are welcome. If you change `cleaner.rs`, please add a check for it in `tests/engine.rs`.

## License

[MIT](LICENSE)
