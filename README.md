<h1 align="center">ArasakaOS</h1>

<p align="center">
  <b>A cyberpunk desktop for Windows that takes the place of Explorer.</b><br>
  Dock, Start, widgets, wallpapers, panels and window frames in one native shell, written in Rust and drawn on the GPU.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Windows-11%20x64-E8112D?style=flat-square&labelColor=0A0A0C" alt="Windows 11 x64">
  <img src="https://img.shields.io/badge/Rust-Direct2D%20%2B%20DirectComposition-E8112D?style=flat-square&labelColor=0A0A0C&logo=rust&logoColor=white" alt="Rust, Direct2D and DirectComposition">
  <img src="https://img.shields.io/badge/WebView-none-E8112D?style=flat-square&labelColor=0A0A0C" alt="No WebView">
  <img src="https://img.shields.io/badge/license-MIT%20%7C%20Apache--2.0-E8112D?style=flat-square&labelColor=0A0A0C" alt="MIT or Apache-2.0">
</p>

<p align="center">
  <a href="#why">Why</a> ·
  <a href="#tour">Tour</a> ·
  <a href="#styles">Styles</a> ·
  <a href="#performance">Performance</a> ·
  <a href="#install">Install</a> ·
  <a href="#shortcuts">Shortcuts</a> ·
  <a href="#troubleshooting">Troubleshooting</a> ·
  <a href="#under-the-hood">Under the hood</a>
</p>

<p align="center"><img src="docs/readme/hero.webp" width="100%" alt="ArasakaOS starting up: the emblem is drawn in the dark, lights up as a red sign, and the desktop comes in behind it in torn bands. Then Start opens and the wallpaper changes with a glitch"></p>

<table>
<tr>
<td width="25%" align="center"><h3>4 styles</h3>each with its own shapes, widgets and motion</td>
<td width="25%" align="center"><h3>23 palettes</h3>applied everywhere, live</td>
<td width="25%" align="center"><h3>26 animations</h3>135 variants to choose from</td>
<td width="25%" align="center"><h3>117 MB</h3>for the whole shell, and next to nothing under a fullscreen app</td>
</tr>
</table>

> [!WARNING]
> ArasakaOS replaces the Windows shell: once installed, Explorer no longer starts with your session. Create a restore point first and keep [the way back](#remove) at hand. There is no prebuilt download yet, you build it from source.

## Why

I wanted a fully custom Arasaka theme, with real style. The usual way, Windhawk and the like, was heavy and impractical: it cannot replace `explorer.exe`, only pile up on top of it, and the whole setup ended up taking close to 1 GB of memory.

So I looked for a way to replace `explorer.exe` itself with something lightweight, and came across [WinRust](https://github.com/HuhDept/WinRust): a native Windows shell written in Rust. ArasakaOS is built on it.

## Tour

<p align="center"><img src="docs/readme/in-use.webp" width="100%" alt="The desktop in use: the file manager and the task manager open over the wallpaper, with the widgets, the dock and the status bar around them"></p>

### The desktop

- **Widgets**: clock, CPU, GPU, memory, network and disk gauges, media player, quick actions. Each one can be moved, restyled or turned off.
- **App rail**: your programs and games in groups at the edge of the screen. Drag to reorder them, or from the rail to the dock.
- **Wallpapers**: rotation, one picture per screen, panoramas spread over three. A picture can have rain, floating dust or lightning. My own wallpapers are not included for now: they are not finished.
- **Smart idle**: after a while without input the desktop fades in over your windows and dims. It stays away from fullscreen apps and, by choice, from open games, playing videos and calls.

<table>
<tr>
<td width="50%"><img src="docs/readme/wallpaper-glitch.webp" width="100%" alt="The wallpaper changing with a glitch: strips of the new picture flicker over the old one, red and cyan apart"><p align="center"><sub>Wallpaper change, <i>Glitch</i></sub></p></td>
<td width="50%"><img src="docs/readme/wallpaper-breach.webp" width="100%" alt="The wallpaper changing under a wave of red blocks"><p align="center"><sub>Wallpaper change, <i>Breach</i></sub></p></td>
</tr>
<tr>
<td width="50%"><img src="docs/readme/idle-lockdown.webp" width="100%" alt="The desktop going idle: two red lines close on the screen and seal it, then it wakes"><p align="center"><sub>Idle and wake, <i>Lockdown</i></sub></p></td>
<td width="50%"><img src="docs/readme/idle.webp" width="100%" alt="The desktop going idle under a rain of code"><p align="center"><sub>Idle, <i>Rain</i></sub></p></td>
</tr>
</table>

### Dock, Start and panels

<p align="center"><img src="docs/readme/panels.webp" width="100%" alt="The network, Bluetooth, calendar, sound and power panels, the volume display, a notification, the window switcher and two menus"></p>

- **Dock**: pins, running apps, window previews, badges and progress. The Recycle Bin and Downloads tiles show their size.
- **Start**: type to find an app, a Windows setting or an admin tool.
- **Panels**: Wi-Fi, Bluetooth, sound outputs, calendar and notifications, keyboard layouts, power. Sign out, restart and shut down ask for a held click.
- **Alt+Tab, notifications and the volume display** follow the same style.
- **Tray icons** work as they do in Windows.

### Your other programs too

Ordinary windows open, close, minimize and maximize in your style, and wear its frame.

<p align="center"><img src="docs/readme/windows.webp" width="100%" alt="The same file window opening in the four styles: bands, scan, glitch and projection"></p>
<p align="center"><sub>One window, four styles. Slowed down about five times.</sub></p>

This works through a small module loaded into the programs you start. Games are left alone: anti-cheat components, game engines and store folders are detected before a process is touched. You can turn the module off in **Animations and idle**.

### Matching apps

| App | Role |
|---|---|
| **RustyFiles** | Default file manager: tabs, dual panes, archives, previews |
| **rust-explorer** | Alternative file manager, drawn in the ArasakaOS look. Choose either in the settings |
| **Task manager** | Opens in place of the Windows one, Ctrl+Shift+Esc included |
| **Settings** | Display, sound, network, apps and the other Windows settings |

## Styles

A style changes the shape of things, not only their colour. Mix them if you like: every element can have its own.

<table>
<tr>
<td width="50%"><img src="docs/readme/style-corpo.webp" width="100%" alt="Corpo style in black and red"><p align="center"><b>Corpo</b><br><sub>Cut corners, a red line</sub></p></td>
<td width="50%"><img src="docs/readme/style-netrunner.webp" width="100%" alt="Netrunner style in green and acid yellow"><p align="center"><b>Netrunner</b><br><sub>Brackets, steps, code</sub></p></td>
</tr>
<tr>
<td width="50%"><img src="docs/readme/style-neon.webp" width="100%" alt="Neon Street style in pink and cyan"><p align="center"><b>Neon Street</b><br><sub>Tubes and glow</sub></p></td>
<td width="50%"><img src="docs/readme/style-holo.webp" width="100%" alt="Holo style in translucent blue"><p align="center"><b>Holo</b><br><sub>Glass and depth</sub></p></td>
</tr>
</table>

<details>
<summary><b>All 23 palettes</b></summary>
<br>
<p align="center"><img src="docs/readme/palettes.webp" width="100%" alt="The Start menu in each of the 23 palettes"></p>
</details>

Everything is set from **ArasakaOS settings**, at the bottom of the Start menu, with a live preview.

<table>
<tr>
<td width="50%"><img src="docs/readme/settings-style.webp" width="100%" alt="The Style and colors page: live preview, families and palettes"></td>
<td width="50%"><img src="docs/readme/settings-animations.webp" width="100%" alt="The Animations page: a variant, a speed and a preview button for each animation"></td>
</tr>
</table>

## Performance

A shell should leave the machine to you. Every surface shares one process and one GPU device, animations run in the Windows compositor, and what cannot be seen is not drawn.

### Against Explorer

Private memory, with two 2560x1440 screens.

| | Explorer with my previous theme | Explorer alone | ArasakaOS |
|---|--:|--:|--:|
| Desktop, taskbar, Start | 193 MB | 142 MB | **117 MB** |
| Theme and widgets | 480 MB | none | included |
| Windows' own search, Start and shell processes | 353 MB | 386 MB | 335 MB |
| **Total** | **1,026 MB** | **528 MB** | **452 MB** |

| CPU at rest, ms per second | Explorer alone | ArasakaOS |
|---|--:|--:|
| Dock or taskbar, wallpaper, no widgets | 0.4 to 0.8 | 0.5 |
| With live gauges and wallpaper effects | not available | 13 |

A themed desktop for less memory than a bare Explorer. At equal content the CPU cost is the same; the gauges and the effects are what you pay for, and each can be turned off.

<sub>The last two columns come from the PC described below. Explorer ran there as the shell of a second, hidden desktop, 28 s after its start: its GPU work could not be measured. The first column comes from my previous PC, Windows 11 23H2 with a Ryzen 5 4500, on 6 December 2026 while a game was running; that theme was drawn by a web engine. Windows keeps its own processes running with either shell.</sub>

### In a game

| | CPU, ms per second | GPU work | Memory | Video memory |
|---|--:|--:|--:|--:|
| Desktop in view, everything on | 13 | 28 | 97 MB | 77 MB |
| Smart idle | 7 | 4 | 100 MB | |
| Fullscreen app on the main screen | 0.5 | 1.2 | 91 MB | |
| Fullscreen app on every screen, after 30 s | **0.1** | **0** | **52 MB** | **0 MB** |

10 ms per second is 1 % of one CPU core. When every screen is covered, ArasakaOS gives its graphics device back until you return to the desktop.

### By component

| | CPU, ms per second | GPU work |
|---|--:|--:|
| Dock, status bar and wallpaper alone | 0.5 | 1.6 |
| Gauges, twice a second | + 7 | + 5 |
| Wallpaper effects, here floating dust | + 5 | + 18 |
| Scrolling names in the app rail | not measurable | + 3 |
| Clock, quick actions, player with nothing playing | not measurable | not measurable |

Each process on its own:

| Process | Role | CPU, ms per second | Memory |
|---|---|--:|--:|
| `arasaka-shell` | Everything you see | 13 | 110 MB |
| `arasaka-shell`, helper | Optional: CPU temperature, or keys in elevated apps | 0.02 | 2.1 MB |
| `rs-shell` | Session, restarts | 0.15 | 1.6 MB |
| `reshell` | Win shortcuts | 0 | 1.3 MB |
| `arasaka-inject` | Loads the window module | 0 to 2 | 1.9 MB |

<sub>Ryzen 7 7800X3D, RTX 3060, two 2560x1440 screens, Windows 11, 23 December 2026. CPU is counted in processor cycles over 6 to 30 s. GPU work is the time spent by the shell and the Windows compositor, in ms per second, brought to a 1 GHz card. Fullscreen apps were plain test windows, not a real game. The 110 MB were read after nine hours of use, the other figures shortly after a reload.</sub>

## Install

**You need** Windows 11 x64, an administrator account, Git, [Rust](https://rustup.rs) 1.88 or later and the Visual Studio C++ build tools.

**1. Get the source**

```powershell
git clone -b main-dev https://github.com/d3Ex22/ArasakaOS-WinRust.git
cd ArasakaOS-WinRust
rustup target add i686-pc-windows-msvc
```

**2. Build** the shell, the 32-bit window module and RustyFiles

```powershell
cargo build --release --locked --workspace --exclude plugin-launcher
cargo build --release --locked --target i686-pc-windows-msvc -p arasaka-winmod -p arasaka-inject
cargo build --release --manifest-path rustyfiles\Cargo.toml -p rf-app --bin rustyfiles
```

**3. Install**, from a normal terminal. Windows asks for administrator rights once.

```powershell
powershell -ExecutionPolicy Bypass -File arasaka\install.ps1
```

ArasakaOS starts at once and replaces Explorer from the next sign-in.

### Update

Pull, build and run the install script again. Your settings, pins and wallpapers are kept.

### Remove

```powershell
powershell -ExecutionPolicy Bypass -File arasaka\install.ps1 -Remove
```

Explorer is back at the next sign-in. Your ArasakaOS settings stay in `%LOCALAPPDATA%\ArasakaOS-Data`; delete that folder if you no longer want them.

## Shortcuts

| Keys | Action |
|---|---|
| <kbd>Win</kbd> | Start |
| <kbd>Win</kbd> <kbd>X</kbd> | System menu |
| <kbd>Alt</kbd> <kbd>Tab</kbd> | Window switcher |
| <kbd>Win</kbd> <kbd>E</kbd> | File manager |
| <kbd>Win</kbd> <kbd>D</kbd> | Show the desktop |
| <kbd>Win</kbd> <kbd>I</kbd> | Settings |
| <kbd>Win</kbd> <kbd>R</kbd> | Run |
| <kbd>Win</kbd> <kbd>1</kbd> to <kbd>3</kbd> | Go to virtual desktop 1 to 3 |
| <kbd>Win</kbd> <kbd>Space</kbd> | Next keyboard layout |
| <kbd>PrtSc</kbd>, <kbd>Win</kbd> <kbd>Shift</kbd> <kbd>S</kbd> | Screen capture |

## Troubleshooting

<details>
<summary><b>The screen has no dock and no desktop</b></summary>
<br>

The shell restarts on its own when it stops. If it does not come back, press Ctrl+Alt+Del, open the task manager, run a new task and type `explorer.exe`. You can then run the remove command above.
</details>

<details>
<summary><b>Nothing is animated</b></summary>
<br>

ArasakaOS follows the **Animation effects** setting of Windows, which some lightened versions of Windows turn off. Turn it back on, or turn off **Respect Windows' "Show animations"** in **Animations and idle**.
</details>

<details>
<summary><b>The processor temperature is missing</b></summary>
<br>

Windows does not give it to apps. It is read through the [PawnIO](https://pawnio.eu) driver, which you install separately, on AMD Zen processors only.
</details>

<details>
<summary><b>A program keeps its old frame</b></summary>
<br>

A program that was open during an install keeps the previous module until you restart it. Some Store apps keep part of their own frame.
</details>

<details>
<summary><b>An antivirus complains</b></summary>
<br>

The programs are not signed, replace the shell, listen for system keys and load a module into other programs. Heuristic scanners can flag that. The whole source is here to read and build.
</details>

## Under the hood

```mermaid
flowchart LR
  rs["rs-shell<br/>session, restarts"] --> shell
  rs --> reshell["reshell<br/>Win shortcuts"]
  shell["arasaka-shell<br/>every surface, one GPU device"] --> ui["arasaka-ui<br/>Direct2D, DirectComposition"]
  shell <--> winfx["arasaka-winfx<br/>shared contract"]
  inject["arasaka-inject<br/>trusted loader"] --> winmod["arasaka-winmod<br/>inside your programs"]
  winmod <--> winfx
  topbar["topbar<br/>settings window"] --> look[("look and theme files")]
  look --> shell
  look --> apps["file manager, task manager,<br/>settings"]
```

| Path | Contents |
|---|---|
| `arasaka/shell` | The desktop, dock, Start, panels, widgets, wallpapers and idle |
| `arasaka/ui` | Drawing and motion |
| `arasaka/winmod`, `winfx`, `inject` | Frames and animations of the other programs' windows |
| `arasaka/install.ps1` | Install, update and remove |
| `common` | Styles, palettes, settings and Windows helpers shared by every program |
| `plugins`, `ReShell` | WinRust programs: settings window, file manager, task manager, shell keys |
| `rustyfiles` | RustyFiles, in its own workspace |
| `tools/render-bench` | Renders the interface offscreen and compares it with approved pictures |

**Tests**, in their own folder so that they do not replace the release programs:

```powershell
cargo test --release --locked --no-fail-fast --workspace --exclude plugin-launcher --target-dir target\tests
```

The build notes are in [docs/agents/build-and-test.md](docs/agents/build-and-test.md), the parts in [docs/agents/architecture.md](docs/agents/architecture.md).

<sub>The pictures on this page come from the shell's own offscreen renderer, with sample data. The windows shown over the desktop were laid on afterwards. The wallpapers shown are not in the repository.</sub>

## Credits

- [WinRust](https://github.com/HuhDept/WinRust), the project ArasakaOS is a fork of. Its authors do not allow Anthropic to train on their work: [read their statement](ANTHROPIC-AI-TRAINING-REFUSAL.md).
- [RustyFiles](https://github.com/gelenmedya/rustyfiles), the default file manager, under the [MIT license](rustyfiles/LICENSE).
- [PawnIO.Modules](https://github.com/namazso/PawnIO.Modules) by namazso, LGPL-2.1-or-later, for the processor temperature.
- Barlow, Chakra Petch and Exo 2, under the SIL Open Font License.

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option, like WinRust. The components above keep their own licenses.

ArasakaOS is a fan project. It is not affiliated with or endorsed by CD PROJEKT RED. Cyberpunk 2077, Arasaka and related names belong to their owners.
