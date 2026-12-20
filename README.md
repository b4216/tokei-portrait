# uma_portrait

Standalone Rust plugin DLL that enables native **Portrait Mode** in **Umamusume: Pretty Derby (Steam Global)** using in-memory IL2CPP hooks. Loaded by Trackside's `version.dll` proxy from `trackside_plugins\uma_portrait.dll`.

## Features
- Native unstretched **9:16** (`1080×1920`) and **3:4** (`1440×1920`) Portrait Mode.
- Automatic portrait ↔ landscape switching for races, concerts, and other horizontal scenes.
- 1:1 cursor-aligned UI hitboxes, input scaling, and tap burst/trail effects.
- **Portrait Title screen** (`TitleViewController.GetChangeViewOrientation` forced to Portrait).
- Restored native mobile menus hidden in Steam's 3-pane layout:
  - Home top-right **Menu** button (`Header._menuButton` re-enabled & wired, framed center dialog).
  - Career bottom-right **Log** button (`PartsSingleModeCommonFooter._logButton` re-enabled & wired, framed center dialog).
  - Career **burger menu** with **Career Profile** kept (`DialogSingleModeTopMenu.SetupButtonPositions` skipped in portrait).
  - Event **Effects (Choices)** popup and other `SteamRight (0x3e9)` dialogs redirected to the center `DialogCanvas`.

## Controls
- **`F9`**: Toggle Portrait Mode ↔ Steam 3-pane Landscape (`16:9`).
- **`F10`**: Toggle portrait aspect ratio between `9:16` and `3:4` (applies while in portrait mode).

> **Note:** Unity caches UI layout widths (`1080` vs `1440`) when views initialize, so avoid rapidly toggling `F9`/`F10` mid-scene.

## Build & Deploy

```powershell
# Build release DLL (requires MSVC x64 Build Tools)
cmd /c """C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat"" && cargo build --release --offline --manifest-path C:\Users\ymara\Desktop\dper\uma_portrait\Cargo.toml"

# Deploy to Steam Global trackside_plugins
Copy-Item -Force "C:\Users\ymara\Desktop\dper\uma_portrait\target\release\uma_portrait.dll" "D:\Game Launcher\Steam\steamapps\common\UmamusumePrettyDerby\trackside_plugins\uma_portrait.dll"
```

## Notes for Development
- `GameAssembly.dll` on disk has packed `.text`/`.il2cpp`/`.pdata` sections; inspect unpacked memory dumps in `re_dumps/` (gitignored) rather than raw disk bytes.
- **`retour-0.3.1` x64 trampoline pitfall:** functions whose prologue starts with `sub rsp, 0x28; cmp byte ptr [rip + ...], 0` crash if their trampoline is called. Audit prologues first and use pure replacements when unsafe.
- **Do NOT hook** `DialogManager.PushDialog/1` or `DialogManager.PushDialogSequence/2` (Trackside hooks those).
- **Do NOT export `hachimi_init`** so Trackside's `uma_bridge` remains active.
- Always guard `UnityEngine.Screen.SetResolution` with `w >= 360 && h >= 480` so registry window settings stay valid.
