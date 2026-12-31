# tokei-portrait

Standalone **Portrait Mode** plugin for [Tokei](https://github.com/b4216/Tokei) (*Umamusume: Pretty Derby*, Steam Global).

## Features
- Native unstretched **9:16** and **3:4** Portrait Mode (`F9` toggle, `F10` aspect ratio) with automatic portrait ↔ landscape switching for races, concerts, and other horizontal scenes.
- Exact aspect-ratio window resize lock (`180×320` minimum in portrait, `320×180` in landscape), saved window positions, and **Always on Top** (`F11`).
- 1:1 cursor-aligned UI hitboxes, input scaling, and tap effects.
- **Portrait Title screen** and restored mobile menus hidden in Steam's 3-pane layout:
  - Home top-right **Menu** button
  - Career bottom-right **Log** button
  - Career **Profile** menu
  - Center-framed event **Effects (Choices)** and other popups
  - Club **Item Request** button and portrait dialog form
- Configurable live from **Insert → Plugins → Local plugins → Uma Portrait**.

## Install
1. Copy `uma_portrait.dll` and `uma_portrait.menu.cfg` into `<game_dir>\trackside_plugins\`.
2. Start the game and configure options under **Insert → Plugins → Local plugins → Uma Portrait**.

> **Note:** Unity caches UI layout widths when views initialize, so avoid rapidly toggling `F9`/`F10` mid-scene.

## Controls
- **`F9`** — Toggle Portrait Mode ↔ Landscape (`16:9`)
- **`F10`** — Switch portrait aspect ratio between `9:16` and `3:4`
- **`F11`** — Toggle Always on Top

## Build
Requires Rust and MSVC x64 Build Tools:

```powershell
cargo test
cargo build --release
```

Output: `target\release\uma_portrait.dll`.

## License
MIT
