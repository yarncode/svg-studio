# SVG Studio

A native desktop app written in Rust with **gpui-kit** (GPUI + gpui-component + gpui-base) for **previewing, splitting and merging SVG files** and **designing SVGs in realtime** — with a built-in **MCP server** that lets AI agents operate directly on the editor.

## Screenshots

| Realtime design editor | File preview & object tree |
|---|---|
| ![Editor](assets/screenshots/editor.png) | ![File preview](assets/screenshots/file-preview.png) |

| Settings → AI Agent / MCP Server | MCP config editor (code editor) |
|---|---|
| ![AI Agent](assets/screenshots/settings-ai.png) | ![MCP config editor](assets/screenshots/mcp-config-editor.png) |

## Features

### File library & SVG preview

- **Folder-based library**: choose a folder (native dialog), browse subfolders, create new subfolders directly in the app (exports default to the open folder), view `*.svg` files with thumbnails and name filtering. Tick one or many files/folders to delete in bulk (trash button / select all), or right-click to open/delete a file or folder (with a confirmation modal). The folder is watched automatically (0.7s polling) and reloads when files/folders are added or changed — no refresh button needed. The open file also shows its image dimensions (px) and file size.
- **Fast, cursor-centered preview**: scroll to zoom around the cursor, hold middle mouse to pan, `Fit` button. The preview is rendered at the **viewport** resolution in physical pixels, so it stays crisp at every zoom level instead of upscaling a blurry image.
- **Object selection on the preview**: click to select and highlight the **actual shape outline** (rasterizes the silhouette with full `<defs>`/clip-path, then extracts the contour instead of using a rectangle bbox), `Ctrl/Shift` for multi-select, drag left mouse on empty space to marquee-select, and hover also traces the shape. Right-click to open a menu that exports the object as its own SVG file (or exports/splits the current selection).
- **Compact object tree synced with preview**: the right pane shows a tree with expand/collapse per group (large files collapse by default), an eye/eye-off toggle per row to hide/show objects in the preview (re-renders the SVG tree with hidden objects filtered out), plus Collapse all / Expand all buttons. Selecting on the preview auto-expands parent groups, ticks the node and scrolls it into view. File/object info rows are compact (10px).
- **Split**: export each selected object to its own SVG file (cropped to its bbox).
- **Merge**:
  - Merge selected objects in one file into a new SVG (cropped to the combined bbox).
  - Merge multiple files (ticked next to each file) into a grid SVG.
- **Fidelity preserved**: re-exports the original markup using `roxmltree` byte ranges, keeping `<defs>`/`<style>`/`<clipPath>`/gradients/filters and ancestor `<g>` transforms.
- **Light/dark theme** toggle in the top bar; **local settings** (theme, render backend, last folder) are stored in the app's SQLite DB at `%APPDATA%\svg-studio\app.db` (or `~/.config/svg-studio/app.db`) and restored on next launch.
- **Icons & font**: uses `AllAssets` (bundling the full gpui-kit Lucide set) so every icon renders; bundled Be Vietnam Pro font for compact desktop UI (base 14px, heading 14px).

### Realtime SVG design editor

- **Canvas & layers**: create a canvas of any size; add layers from SVG files (copy/paste), raster images, text, shapes, paths and raw SVG. Each layer has its own name and can be dragged to move, resized with 8 handles (hold `Shift` to scale from center), snapped to other layers' edges/centers, multi-selected (`Shift`/`Ctrl`), marquee-selected, copied/cut/pasted/duplicated/deleted, and undone/redone.
- **Advanced layer tree**: nested layer tree with drag-and-drop reordering / dropping into groups, sticky root while scrolling, auto-scroll to the selected layer, rename modal, hide/show, left-aligned context menu.
- **Layout & arrangement**: group/ungroup, align (left / center_x / right / top / center_y / bottom), distribute horizontally/vertically, bring forward / send backward / bring to front / send to back, set opacity, fit selection / fit canvas.
- **Custom background**: solid color, background image, editable background rect position/size, aspect lock; the background is included in SVG/PNG exports.
- **Export & persistence**: export dialog for PNG or SVG (with background), auto-save editor state to `app.db`, restored when reopening the app.
- **Shortcuts**: 12 extended actions with customizable key bindings in `Settings → Shortcuts`.

### AI Agent & built-in MCP server

- **MCP server runs inside the app** (`src/mcp.rs`, binds `127.0.0.1`, stops when the app closes): JSON-RPC 2.0 / Streamable HTTP with a `/mcp` endpoint supporting both JSON and SSE, authenticated via `Authorization: Bearer <token>`.
- **Persistent & multi-profile**: port, token and profiles are stored in `app.db`; port/token stay the same across launches unless you press Regenerate. Each profile has its own token and can connect in parallel or power separate subagents; the server updates tokens dynamically without restarting or changing the port.
- **Editable profile config**: every profile ships with generated HTTP and stdio config; you can edit overrides directly and save them per profile, copy the edited version, or reset to generated.
- **VS Code-like MCP config editor**: the `Edit MCP config` dialog uses a code editor component with gutter + line numbers, multi-line selection/copy/paste, cursor and editing shortcuts; a **Format JSON** button validates and pretty-prints the JSON (with a concrete error message when invalid), plus HTTP/stdio tabs, Reset to generated, Cancel and Save config.
- **Activity log & animation overlay**: logs every MCP call (method + args + duration) with a Run demo animation button; the overlay shows a virtual cursor, layer highlights, ripples and toasts — only drawn while the editor is open and Settings/modals are closed. Options include virtual cursor, action overlays, reduced motion and animation speed.
- **Token-efficient responses**: every response includes `rev`; supports `since_rev` for delta responses, paginated/field-filtered `editor_state` and `editor_query`, and `editor_wait_change` long-polling instead of heavy polling.
- **MCP tools (13)**: `app_state`, `app_open`, `assets_list`, `asset_place`, `svg_query`, `svg_select`, `svg_action`, `editor_state`, `editor_query`, `editor_edit`, `editor_export`, `editor_wait_change`, `ui_cursor`.
- **`editor_edit` (40 sequential batch ops)**: select/select_all/clear_selection/open_editor, copy/cut/paste/duplicate/move/resize/rename/delete, insert_into_group/move_before/bring_forward/send_backward/group/ungroup, align/distribute/bring_to_front/send_to_back/set_opacity, add_text/add_rect/add_ellipse/add_line/add_polygon/add_star/add_path/add_raw_svg/add_image, fit_selected/fit_canvas/set_canvas/set_background/set_bg_rect, undo/redo/new.
  - `asset_place` places SVG/image files from the folder directly onto the canvas (SVG stays vector; raster images are embedded as data URIs).
  - `add_text` measures real glyph bounds with usvg; `add_path` measures the actual path bbox; `add_raw_svg` accepts raw SVG + `<defs>` (gradients/patterns/clips) as an escape hatch for arbitrary effects.

#### Connecting MCP

Open `Settings → AI Agent` to see server status and port, then click `Copy HTTP` / `Copy stdio`. Example HTTP config:

```json
{
  "mcpServers": {
    "svg-studio": {
      "type": "http",
      "url": "http://127.0.0.1:<port>/mcp",
      "headers": {
        "Authorization": "Bearer <token>"
      }
    }
  }
}
```

The stdio bridge runs from the app binary itself: `svg-studio.exe --mcp-bridge --port <port> --token <token>`.

## Architecture

```
src/
  main.rs      # gpui_kit::application() + init + open_window (Root); handles --mcp-bridge
  app.rs       # SvgStudioApp (Entity): state + top/left/center/right/status UI, preview + editor + settings + MCP UI/handlers
  editor.rs    # EditorState/EditorItem: layer tree, render fragments, persistence, undo/redo, group/align/distribute, SVG export
  mcp.rs       # Built-in MCP server (TCP/HTTP/SSE, JSON-RPC 2.0, per-profile auth, tool schemas, stdio bridge)
  shortcuts.rs # 12 shortcut actions + configurable key bindings
  svg_doc.rs   # XML parsing, object listing, cached bbox (fast hit-test), snippet/split/combined SVG builders
  render.rs    # usvg parse + resvg render (full & viewport) -> tiny-skia pixmap -> GPUI RenderImage (BGRA)
  gpu.rs       # Vello + wgpu: adapter detection, backend selection, tiled full/viewport rendering, CPU fallback
  store.rs     # Local SQLite settings (key-value): theme_mode, render_backend, last_folder, editor/mcp state
  export.rs    # Merge multiple files into a grid SVG (nested <svg>)
  fonts.rs     # Register Be Vietnam Pro and set theme font_family
  build.rs     # MinGW linker manifest workaround (see .cargo/mingw-no-default-manifest.specs)
```

### Data flow

1. `SvgDoc::from_source`: parses with `roxmltree`, walks the tree and collects `ObjectNode` entries (byte range, parent/children).
   - Hit-test bboxes are computed in the background using a "mini SVG" without `<defs>` (fast, ~250ms for ~2900 objects) and cached inside `SvgDoc`. Export bboxes still use a full "mini SVG" with `defs` + ancestors for accuracy.
2. Preview: `usvg::Tree` → GPU Vello (or CPU resvg fallback) renders the **exact viewport** with a `scale + translate` transform into an image sized viewport × `scale_factor` → BGRA → shown 1:1 via `gpui::RenderImage`.
3. Export: slices/combines source ranges directly (markup preserved) and wraps them in a new `<svg viewBox=...>`.

### Async loading (non-blocking UI)

- All heavy work runs on `cx.background_spawn` (GPUI thread pool): scanning folders, reading/parsing SVG (`roxmltree` + `usvg`), generating thumbnails (resvg 64px), rendering previews (GPU/CPU viewport), computing background hit-test bboxes, and writing export/merge files.
- Background hit-test bboxes are computed right after opening a file (~0.25s for 2900 objects) so click/marquee selection is not blocked by file opening; full bboxes with defs are no longer computed for the entire document (this previously froze the app).
- Generation counters (`load_gen`, `scan_gen`, `gpu_config_gen`) discard results from stale tasks when the user switches file/folder/GPU mid-flight.
- Only **one preview task runs at a time** (`preview_in_flight`): continuous zoom/pan coalesces, and the newest position is rendered once the current task finishes.
- UI shows a `Spinner` + status text ("Loading / Scanning / Building preview...") instead of freezing.
- File and object lists use `v_virtual_list` (renders only visible rows), and thumbnails are generated lazily as rows become visible.

### GPU rendering (Vello + wgpu) and backend selection

- Previews and thumbnails (large files > 32KB) are rasterized by **Vello** (GPU compute 2D) via `wgpu 30` instead of CPU `resvg`.
- The GPU renderer shares one `wgpu::Device` + `vello::Renderer` (initialized lazily in the background, showing adapter name + backend in the status bar).
- Custom `vello_svg::RenderSink` implementation adds support for simple `clipPath`s (including nested inside `<g>`), applying the clipped group's coordinate space correctly (viewBox translate + transform) like `resvg` — fixing polygon groups with clip-paths losing color when opening exports with non-zero-origin viewBoxes. Exported SVGs keep existing defs inside exported groups instead of inserting duplicates (avoiding duplicate `id`s).
- **Automatic CPU `resvg` fallback** when: CPU is selected / GPU is not ready / no hardware GPU / SVG uses features unsupported by Vello (mask, filter, pattern, raster images, multi-path clips). Software adapters (`DeviceType::Cpu`) are skipped in favor of CPU resvg.
- **No discrete GPU**: Auto mode still uses an integrated GPU if available; if only software/none exists, it uses CPU resvg. Users can force CPU at any time.
- **Rendering settings** is a **separate view** (`Settings` button on the top bar, with a Back button) with a `Select` dropdown:
  - `Auto (prefer GPU)` — discrete GPU → integrated GPU → CPU; backend priority Metal > Vulkan > DX12 > GL (on Windows Vulkan initializes in ~0.1s vs DX12 ~3.8s, so Vulkan comes first);
  - `CPU (resvg)` — always available;
  - a specific GPU adapter detected (with GPU type and backend).
  The selection, theme and last folder are stored in the local DB `%APPDATA%\svg-studio\app.db` (Windows) or `~/.config/svg-studio/app.db` (Linux/macOS). This view is ready for additional settings sections.
- Backend switching runs in the background (non-blocking), keeps the old renderer until the new backend is ready, then re-renders the preview; generation counters discard stale config results.
- **High zoom / crispness**: Vello has a fixed internal buffer — with large destinations + complex scenes, GPU rendering can silently return transparent tiles. The GPU renderer splits the destination into tiles ≤ 512px and stitches them back; any tile returned empty even though it intersects SVG content is re-rendered with CPU resvg for that tile only, so zooming no longer produces gaps/missing pixels. The preview viewport always matches the view size regardless of zoom. Highlights only draw after the preview for the current view (zoom/pan) finishes rendering so outlines do not run ahead of the image.
- Benchmark on a 1.8MB file (2873 objects): tiled GPU render at 2000×2000 ~90ms vs CPU `resvg` ~510ms. Background bbox for 2873 objects ~254ms.

### UI / components

- `h_resizable` + `resizable_panel`: three resizable panes (Library / Preview / Objects).
- `Button` (primary/outline/ghost variants), `Checkbox`, `Input` (filter), `Icon` (Lucide set via `gpui_kit::assets::IconName`).
- `ScrollableElement::overflow_y_scrollbar` for file and object lists.
- Thumbnails use `img(path)` directly (GPUI decodes SVG and caches it).
- Preview uses `img(Arc<RenderImage>)` for crisp zoom control.

### Why these crates

| Crate | Role |
|-------|------|
| `gpui-kit` | Native GPU framework (GPUI) + shadcn-style component set + Lucide icons |
| `usvg` | Standards-compliant SVG parsing, transform resolution, bbox computation |
| `vello` + `vello_svg` + `wgpu` | GPU SVG rasterization (Vello compute, wgpu backend) |
| `resvg` + `tiny-skia` | CPU SVG rasterization (fallback / unsupported GPU features) |
| `roxmltree` | XML DOM with byte ranges to preserve the original source |
| `rfd` | Native dialogs for choosing folders / saving files |
| `rusqlite` (bundled) | Local SQLite DB for app settings (theme, render, folder, editor, MCP) |
| `serde` + `serde_json` | MCP JSON-RPC, tool schemas, state serialization |
| `async-channel` | MCP → UI thread command channel |
| `anyhow` | Concise error handling |

### Font

The UI font is bundled at `assets/fonts/BeVietnamPro-Regular.ttf` (Be Vietnam Pro, SIL OFL — see `assets/fonts/OFL.txt`), embedded in the binary and registered with `cx.text_system().add_fonts(...)` in `src/fonts.rs`, then set as `theme.font_family = "Be Vietnam Pro"`.

## Running

Prerequisites already configured in this environment:
- Rust toolchain `stable-x86_64-pc-windows-gnu` + MinGW-w64 (WinLibs UCRT) linker.
- `tools/fxc.exe`: HLSL compiler from the Windows SDK used by GPUI's D3D11 renderer. `.cargo/config.toml` sets `GPUI_FXC_PATH`.

```powershell
cargo run --release

# Open a file or folder at startup:
cargo run --release -- "C:\path\to\file.svg"
cargo run --release -- "C:\path\to\folder"
# or run the built binary directly:
.\target\release\svg-studio.exe "C:\path\to\file.svg"
```

### Fresh Windows setup

```powershell
winget install --id BrechtSanders.WinLibs.POSIX.UCRT -e
rustup toolchain install stable-x86_64-pc-windows-gnu
rustup default stable-x86_64-pc-windows-gnu
```

GPUI needs `fxc.exe` to compile D3D11 shaders. This repo includes `tools/fxc.exe` and `.cargo/config.toml`:
```toml
[env]
GPUI_FXC_PATH = { value = "tools/fxc.exe", relative = true }
```
(If you have the full Windows SDK you can remove this config; GPUI will find `fxc.exe` itself.)

The first build compiles all of GPUI and takes a while. Output binary: `target/release/svg-studio.exe`.

## gpui-kit skills

Two official gpui-kit skills are installed in the project under `.commandcode/skills/`:
- `gpui-kit` — guidance on gpui-kit architecture, components, state, theming and testing.
- `gpui-kit-design-guides` — standard design guides for gpui-kit UI.

Command Code automatically loads these project-level skills; call `/gpui-kit` or `/gpui-kit-design-guides` in a new session.

## Notes / roadmap

- Object hit-testing is pixel-accurate (rasterizes the actual shape at the pointer, including defs/clip-path), no longer selecting by rectangular bbox.
- The editor has undo/redo for layer operations; file preview has undo/redo for split/merge edits.
- Disk thumbnail caching to make large folders open even faster.
- Next steps for MCP/editor: rotate/flip layers, boolean path operations, editing text of existing layers, a screenshot tool so AI can self-check results, recolor/array layers.
