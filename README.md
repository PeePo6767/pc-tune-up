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
| **Overview** | Your drive as a ring of dots, how much space you can get back, memory and processor use, and what else is worth a look |
| **Cleanup** | Temporary files, crash dumps, shader caches, developer caches, the Recycle Bin, and the caches of browsers and apps such as Discord, Steam, Spotify, Teams and VS Code |
| **Large files** | The 100 biggest files on your drives. It only lists them and never deletes |
| **Drive care** | Optimizes the drive, removes replaced Windows updates, and turns off hibernation to get its space back |
| **Uninstall apps** | Runs an app's own uninstaller, then finds what it left behind: folders, settings, shortcuts, registry entries, services, scheduled tasks and firewall rules. You choose what goes |
| **Startup apps** | Switches apps on or off at startup, including those from the Microsoft Store, using the same setting as Task Manager |
| **Running apps** | Memory and processor use per app. Slow one down so everything else goes first, or ask it to close |
| **Gaming** | Finds your games and gives them more of the PC while you play: holds back the apps you choose, keeps the processor at full speed and the screen on, and can switch mouse acceleration off, then puts everything back. Afterwards it tells you how hard the PC worked, what held the game back and how long you played. Also switches Windows and NVIDIA settings for games, finds the nearest server region, finds out where lag comes from, checks how often your mouse reports, points out an old graphics driver or a screen below its full speed, and restarts the graphics driver, sound or Bluetooth when they act up |
| **Network** | An internet speed test with a live dial, which also tells you whether the ping stays low while the line is busy. Live traffic, a list of proxies you can test and switch, and DNS servers with a speed test of their own |
| **Speed settings** | Power plan, animations, menu delay, transparency and suggested apps, one by one or all at once. Also tells you when your screen or memory runs below its full speed |
| **Themes** | Six looks for the app, each with its own animal: a bunny, a bat, a fox, an octopus, a penguin and a cat |

Every page has a picture of its own, made of the same dots, and it always shows something real: a mountain of dust as big as what can be cleared, a city with a tower for each large file, a planet for each app. When you change pages, the dots fly from one picture to the next. The animal comes along, and can be picked up and thrown.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/cleanup-dark.png">
  <img alt="The Cleanup page: a mountain of dust made of dots, with what is selected in lime, and the size of each kind of file" src="docs/cleanup-light.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/running-dark.png">
  <img alt="The Running apps page: a line of hills for each app, as high as the memory it uses, and buttons to slow down or close it" src="docs/running-light.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/gaming-dark.png">
  <img alt="The Gaming page: a road through glowing hills, the game boost with its switches, and a report about the last game with charts for the graphics card, the processor and the memory" src="docs/gaming-light.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/gaming-checks-dark.png">
  <img alt="The checks on the Gaming page: the distance to five server cities as rows of dots, with Frankfurt as the nearest at 14 ms" src="docs/gaming-checks-light.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/uninstall-dark.png">
  <img alt="The Uninstall apps page: a planet for each app, and its maker, version, date and size" src="docs/uninstall-light.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/network-dark.png">
  <img alt="The Network page during a speed test: a dial made of dots that shows the speed, with light streaming in and the bunny running along its edge" src="docs/network-light.png">
</picture>

<img alt="The Themes page in the dark purple theme, with a card for each of the six themes and its animal" src="docs/themes-night.png">

## How it stays safe

- Nothing is deleted until you confirm a list of what will go. What Cleanup deletes does not go to the Recycle Bin.
- What an uninstalled app left behind only counts when it points into the app's own folder or is named exactly like the app. Anything doubtful is not ticked, and nothing that another installed app uses is offered.
- Leftovers go to the Recycle Bin and registry entries are saved to a file first, unless you switch that off.
- Temporary files are only removed after 7 days without use. Files in use are skipped.
- It never follows links to other folders, and refuses to empty Windows, Documents, Desktop, Downloads and similar folders, even if a setting points there.
- The cache of a browser or app is left alone while it is open. Sign-ins, messages and settings are kept in other folders, which are never touched.
- "Use fastest settings" notes your own settings first, so you can put them back later.
- The game boost is off until you switch it on. It never touches the game itself, and does not offer to hold back the big launchers, anti-cheat programs or parts of Windows. Held-back apps stay open. How each one ran before is noted in a file, so it can still be put back if the app is ended in the middle of a game. The same goes for the mouse, and Windows forgets that change anyway when you sign out.
- The report about a game is made of the numbers that Task Manager shows too. The app never looks into the game, and draws nothing on top of it.
- The NVIDIA settings go through NVIDIA's own interface. Switching one off returns it to NVIDIA's default.
- Drive care uses the tools that come with Windows (`defrag`, `DISM` and `powercfg`), and asks before it removes anything.
- Proxies and DNS servers are tested before they are switched on, because a dead one stops websites from loading.
- It runs without administrator rights and asks only when a change needs them.

It has no general registry cleaner, no "RAM booster" and no secret network tweaks. Those don't make a PC or a game faster. It also doesn't turn off security features for a few more frames per second. Registry entries are only removed together with the app they belonged to.

## What it sends

There is no telemetry and no account. The app uses the network only on two pages:

- on the Network page, a ping to `1.1.1.1` and to your router every two seconds while it is open
- on the Network page, data to and from `speed.cloudflare.com` for about 14 seconds, but only when you start a speed test. The faster your line, the more that is, up to 1 GB each way
- on the Gaming page, 30 pings to each of them when you check for lag
- on the Gaming page, connections to Amazon's computers in 16 cities when you look for the best server region. They are closed again without sending anything
- lookups of `www.microsoft.com` when you test or change DNS servers
- a small page from `microsoft.com` or `msftconnecttest.com`, loaded through a proxy when you test it or turn it on

Your theme, your proxy list, the games you added, your choices for the boost, how long you played, the report about your last game and the settings to put back are text files in `%APPDATA%\PC Tune-Up`. Proxy passwords are never stored. SOCKS proxies are not supported.

## Build it yourself

The app is written in Rust. You need [Rust](https://rustup.rs) and Microsoft's C++ build tools, which the Rust installer offers to add.

```powershell
powershell -ExecutionPolicy Bypass -File build.ps1          # builds PC Tune-Up.exe
powershell -ExecutionPolicy Bypass -File build.ps1 -Test    # runs the checks
```

The first build takes a few minutes because it also compiles the libraries. If the linker says it can't open a file, move the project to a folder with a shorter path.

The checks work on dummy files and made-up registry keys and a made-up network connection. The one for NVIDIA settings uses a driver profile of its own. They need internet access, and a few read your real settings and write the same value back.

| File | |
|---|---|
| `src/cleaner.rs` | What can be cleaned, and the rules that protect everything else |
| `src/apps.rs` | The installed apps, and running their uninstallers |
| `src/leftovers.rs`, `src/remove.rs` | What an app leaves behind, what may never be removed, and removing the rest |
| `src/startup.rs` | Startup apps |
| `src/system.rs` | Memory, processor, disk and running apps |
| `src/care.rs` | Drive optimization, replaced updates and hibernation |
| `src/hardware.rs` | Screen and memory speed |
| `src/games.rs` | Finds the games of Steam, Epic, GOG, Ubisoft, Riot and Xbox, plus Roblox, Minecraft and your own |
| `src/boost.rs`, `src/power.rs` | What happens while a game runs, and putting it back |
| `src/monitor.rs` | What the graphics card does, the report about a game, and how long you played |
| `src/regions.rs`, `src/mouse.rs` | How far away game servers are, and how often the mouse reports |
| `src/graphics.rs`, `src/nvidia.rs` | Graphics cards, their drivers and settings |
| `src/files.rs` | Large files |
| `src/network.rs`, `src/proxy.rs` | Connection, DNS and proxies |
| `src/speedtest.rs`, `src/web.rs` | The internet speed test, and loading pages |
| `src/settings.rs` | Power plans, Windows settings, and putting them back |
| `src/advisor.rs` | Decides what the Overview says |
| `src/ui/` | The window, with one file per page. The pictures are in `pictures.rs`, and what moves is in `scene.rs` and `pet.rs` |

The window is drawn with [egui](https://github.com/emilk/egui) through DirectX 12, and uses the fonts that come with Windows.

Some ideas for the Gaming page come from [Sparkle](https://github.com/thedogecraft/sparkle). None of its code is used here.

Version 1 was written in C#. Its code is still available under the [v1.0.0 tag](../../tree/v1.0.0).

Bug reports and pull requests are welcome. If you change `cleaner.rs`, please add a check for it in `tests/engine.rs`.

## License

[MIT](LICENSE)
