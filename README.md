# SVG Studio

Ứng dụng desktop native viết bằng Rust với **gpui-kit** (GPUI + gpui-component + gpui-base),
để **xem trước, tách, gộp file SVG** và **thiết kế SVG realtime** ngay trong app — kèm **MCP server nội bộ** cho phép AI agent thao tác trực tiếp lên editor.

## Ảnh chụp giao diện

| Editor thiết kế realtime | Xem trước file & cây đối tượng |
|---|---|
| ![Editor](assets/screenshots/editor.png) | ![File preview](assets/screenshots/file-preview.png) |

| Settings → AI Agent / MCP Server | Trình sửa cấu hình MCP (code editor) |
|---|---|
| ![AI Agent](assets/screenshots/settings-ai.png) | ![MCP config editor](assets/screenshots/mcp-config-editor.png) |

## Tính năng

- **Thư viện theo thư mục**: chọn thư mục (native dialog), hiển thị các thư mục con để điều hướng, tạo thư mục con mới ngay trong app (mặc định file xuất lưu vào thư mục đang mở), danh sách `*.svg` kèm thumbnail, lọc theo tên. Tick chọn 1/nhiều file & thư mục để xoá hàng loạt (nút thùng rác / chọn tất cả), hoặc chuột phải để mở/xoá file/thư mục (có modal xác nhận). Tự động theo dõi thư mục (polling 0.7s) để reload khi có file/thư mục mới hoặc file thay đổi — không cần nút Tải lại. File đang mở hiển thị thêm kích thước ảnh (px) và dung lượng file.
- **Preview nhanh, zoom theo trỏ chuột**: cuộn để zoom giữ đúng điểm dưới con trỏ, giữ chuột giữa để kéo (pan), nút `Fit`. Preview là render **viewport** ở đúng độ phân giải vật lý của vùng xem nên luôn sắc nét ở mọi mức zoom, không bị phóng to ảnh mờ.
- **Chọn đối tượng trên preview**: click để chọn và highlight viền **đúng theo shape thật của đối tượng** (rasterize silhouette có đầy đủ `<defs>`/clip-path rồi trích viền, không dùng khung bbox), `Ctrl/Shift` để chọn nhiều, kéo chuột trái trên vùng trống để quét chọn (marquee), hover cũng viền theo shape. Chuột phải mở menu xuất đối tượng đó thành file SVG riêng (hoặc xuất/tách các đối tượng đang chọn).
- **Cây đối tượng gọn + đồng bộ preview**: cột phải hiển thị dạng tree có nút mở/thu gọn từng group (file lớn tự thu gọn mặc định), mỗi dòng có nút ẩn/hiện (Eye/EyeOff) để toggle visibility trong preview (render lại cây SVG đã lọc bỏ đối tượng ẩn); kèm nút Thu gọn / Mở rộng tất cả; khi chọn trên preview, tree tự mở các group cha, tick chọn và scroll tới đúng node đó. Dòng thông tin file/đối tượng được thu gọn cỡ 10px.
- **Tách (split)**: xuất từng đối tượng đã chọn ra file SVG riêng (tự crop theo bbox).
- **Gộp (merge)**:
  - Gộp các đối tượng đã chọn trong 1 file thành 1 SVG mới (crop theo bbox chung).
  - Gộp nhiều file (tick checkbox cạnh file) thành 1 SVG dạng lưới.
- **Giữ nguyên fidelity**: xuất lại đúng markup gốc (dùng byte-range của `roxmltree`), giữ `<defs>`/`<style>`/`<clipPath>`/gradient/filter... và ancestor `<g>` transform.
- **Theme sáng/tối** chuyển nhanh trên top bar; **lưu cấu hình local** (theme, chế độ render, thư mục gần nhất) trong DB SQLite của app tại `%APPDATA%\svg-studio\app.db` (hoặc `~/.config/svg-studio/app.db`) và tự khôi phục khi mở lại app.
- **Icon & font**: dùng `AllAssets` (nhúng toàn bộ bộ Lucide của gpui-kit) để mọi icon đều hiển thị; font Be Vietnam Pro cỡ gọn (base 14px, heading 14px) cho UI desktop.

### Editor thiết kế SVG realtime

- **Canvas & layer**: tạo canvas kích thước tùy ý, thêm layer từ file SVG (copy/paste), ảnh raster, text, hình khối, path, raw SVG; mỗi layer có tên riêng, có thể kéo/thả để di chuyển, resize bằng 8 handle (giữ `Shift` để scale từ tâm), snap theo cạnh/tâm layer khác, multi-select (`Shift`/`Ctrl`), quét chọn (marquee), copy/cut/paste/duplicate/delete, undo/redo.
- **Layer tree nâng cao**: cây layer lồng nhau, kéo-thả sắp xếp/đưa vào group, sticky root khi cuộn, tự động cuộn tới layer đang chọn, đổi tên bằng modal, ẩn/hiện, context menu căn trái.
- **Bố cục & sắp xếp**: group/ungroup, align (left / center_x / right / top / center_y / bottom), distribute ngang/dọc, bring forward / send backward / bring to front / send to back, set opacity, fit selection / fit canvas.
- **Background tùy chỉnh**: nền màu, ảnh nền, chỉnh rect vị trí/kích thước ảnh nền, khóa tỉ lệ (aspect lock); background được ghép vào file SVG/PNG khi export.
- **Export & lưu trữ**: export dialog xuất PNG hoặc SVG (kèm background), auto-save trạng thái editor vào `app.db`, khôi phục khi mở lại app.
- **Shortcuts**: 12 hành động mở rộng, cấu hình lại phím tắt trong `Settings → Shortcuts`.

### AI Agent & MCP server nội bộ

- **MCP server chạy trong app** (`src/mcp.rs`, bind `127.0.0.1`, tự tắt khi đóng app): JSON-RPC 2.0 / Streamable HTTP, endpoint `/mcp` hỗ trợ cả JSON lẫn SSE, xác thực `Authorization: Bearer <token>`.
- **Persistent & nhiều profile**: port + token + danh sách profile lưu trong `app.db`; token/port giữ nguyên giữa các lần chạy trừ khi bấm Regenerate. Mỗi profile có token riêng, có thể kết nối song song hoặc dùng cho subagent; server cập nhật token động không cần restart hay đổi port.
- **Profile config trực tiếp**: mỗi profile có config HTTP và stdio generated sẵn; người dùng sửa trực tiếp (override) và lưu riêng từng profile, copy dùng bản đã sửa, hoặc Reset về generated.
- **Trình sửa cấu hình MCP giống VS Code**: dialog `Edit MCP config` dùng component code editor có gutter + đánh số dòng, chọn/copy/paste nhiều dòng, con trỏ và phím tắt soạn thảo; nút **Format JSON** validate + pretty-print (báo lỗi cụ thể nếu JSON sai), tab HTTP/stdio, Reset to generated, Cancel, Save config.
- **Activity log & animation overlay**: log từng lệnh MCP (method + args + thời gian), nút Run demo animation; overlay hiển thị virtual cursor, highlight layer, ripple, toast — chỉ vẽ khi đang ở Editor và không mở Settings/modal; tùy chọn bật/tắt virtual cursor, action overlays, reduced motion, tốc độ animation.
- **Tối ưu token**: mọi response có `rev`; hỗ trợ `since_rev` để trả delta, `editor_state`/`editor_query` phân trang và chọn fields, `editor_wait_change` long-poll chờ thay đổi thay vì polling nặng.
- **Tool MCP (13 tool)**: `app_state`, `app_open`, `assets_list`, `asset_place`, `svg_query`, `svg_select`, `svg_action`, `editor_state`, `editor_query`, `editor_edit`, `editor_export`, `editor_wait_change`, `ui_cursor`.
- **`editor_edit` (40 op, chạy theo batch tuần tự)**: select/select_all/clear_selection/open_editor, copy/cut/paste/duplicate/move/resize/rename/delete, insert_into_group/move_before/bring_forward/send_backward/group/ungroup, align/distribute/bring_to_front/send_to_back/set_opacity, add_text/add_rect/add_ellipse/add_line/add_polygon/add_star/add_path/add_raw_svg/add_image, fit_selected/fit_canvas/set_canvas/set_background/set_bg_rect, undo/redo/new.
  - `asset_place` đặt trực tiếp SVG/ảnh từ thư mục lên canvas (SVG giữ vector, raster embed data URI).
  - `add_text` tự đo bbox glyph bằng usvg; `add_path` tự đo bbox path thật; `add_raw_svg` nhận raw SVG + `<defs>` (gradient/pattern/clip) làm escape hatch cho hiệu ứng tùy ý.

#### Kết nối MCP

Vào `Settings → AI Agent` để xem trạng thái server, port và bấm `Copy HTTP` / `Copy stdio`. Config HTTP mẫu:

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

Stdio bridge chạy bằng chính binary của app: `svg-studio.exe --mcp-bridge --port <port> --token <token>`.

## Kiến trúc

```
src/
  main.rs      # gpui_kit::application() + init + open_window (Root); xử lý --mcp-bridge
  app.rs       # SvgStudioApp (Entity): state + UI top/left/center/right/status, preview + editor + settings + MCP UI/handlers
  editor.rs    # EditorState/EditorItem: layer tree, render fragments, persistence, undo/redo, group/align/distribute, SVG export
  mcp.rs       # MCP server nội bộ (TCP/HTTP/SSE, JSON-RPC 2.0, auth theo profile, tool schemas, stdio bridge)
  shortcuts.rs # 12 shortcut action + cấu hình phím tắt
  svg_doc.rs   # parse XML, liệt kê đối tượng, bbox cache (nhanh cho hit-test), tạo snippet/split/combined SVG
  render.rs    # usvg parse + resvg render (full & viewport) -> tiny-skia pixmap -> GPUI RenderImage (BGRA)
  gpu.rs       # Vello + wgpu: dò adapter, chọn backend, render full/viewport có tiling, fallback CPU
  store.rs     # DB SQLite local (settings key-value): theme_mode, render_backend, last_folder, editor/mcp state
  export.rs    # gộp nhiều file thành 1 SVG dạng lưới (nested <svg>)
  fonts.rs     # đăng ký font Be Vietnam Pro + set theme font_family
  build.rs     # workaround linker manifest MinGW (xem .cargo/mingw-no-default-manifest.specs)
```

### Luồng dữ liệu

1. `SvgDoc::from_source`: parse bằng `roxmltree`, duyệt cây, thu `ObjectNode` (range byte, parent/children).
   - Bbox cho hit-test được tính nền bằng "mini SVG" không kèm `<defs>` (nhanh, ~250ms cho ~2900 đối tượng) và cache trong `SvgDoc`. Bbox xuất file vẫn dùng "mini SVG" đầy đủ `defs` + ancestor để chính xác.
2. Preview: `usvg::Tree` → GPU Vello (hoặc CPU resvg fallback) render **đúng vùng viewport** với transform `scale + translate` (theo fit, zoom, pan) ra ảnh kích thước = vùng xem × `scale_factor` → BGRA → `gpui::RenderImage` hiển thị 1:1.
3. Export: cắt/ghép trực tiếp từ source slice (giữ nguyên markup), dựng `<svg viewBox=...>` mới.

### Loading bất đồng bộ (không chặn UI)

- Mọi việc nặng chạy trên `cx.background_spawn` (thread pool của GPUI): quét thư mục, đọc + parse SVG (`roxmltree` + `usvg`), tính thumbnail (resvg 64px), render preview (GPU/CPU viewport), tính bbox nền cho hit-test, ghi file khi export/gộp.
- Bbox hit-test tính nền ngay sau khi mở file (~0.25s cho 2900 đối tượng) để click/quét chọn không phụ thuộc lúc mở; không tính bbox đầy đủ với defs cho toàn bộ nữa (trước đây gây treo).
- Có generation counter (`load_gen`, `scan_gen`, `gpu_config_gen`) để bỏ kết quả của tác vụ cũ nếu người dùng chọn file/thư mục/GPU khác giữa chừng.
- Preview chỉ render **một tác vụ tại một thời điểm** (`preview_in_flight`): khi zoom/pan liên tục sẽ coalesce, xong tác vụ hiện tại mới render theo vị trí mới nhất.
- UI hiển thị `Spinner` + trạng thái "Đang tải / Đang quét / Đang dựng preview..." thay vì đứng hình.
- Danh sách file và đối tượng dùng `v_virtual_list` (chỉ render các dòng đang nhìn thấy), thumbnail sinh lazy theo dòng hiển thị.

### Render bằng GPU (Vello + wgpu) + chọn backend trong Cài đặt

- Preview và thumbnail (file lớn > 32KB) được rasterize bằng **Vello** (GPU compute 2D) qua `wgpu 30`, thay vì CPU `resvg`.
- GPU renderer dùng chung một `wgpu::Device` + `vello::Renderer` (khởi tạo nền 1 lần, hiển thị tên adapter + backend ở status bar).
- Renderer tự viết trên `vello_svg::RenderSink` để hỗ trợ thêm `clipPath` đơn (kể cả lồng trong `<g>`), áp đúng hệ tọa độ của group được clip (viewBox translate + transform) như `resvg` — sửa lỗi các group polygon có clip-path bị mất màu khi mở file xuất có viewBox lệch gốc. Khi xuất SVG, defs đã nằm sẵn trong group được xuất sẽ không bị chèn lặp lại (tránh trùng `id`).
- Tự động **fallback CPU `resvg`** khi: chọn CPU / GPU chưa sẵn sàng / không có GPU phần cứng / SVG dùng tính năng Vello không hỗ trợ (mask, filter, pattern, raster image, clip nhiều path). Adapter software (`DeviceType::Cpu`) bị bỏ qua để dùng CPU resvg.
- **Không có GPU rời:** chế độ Tự động vẫn dùng GPU tích hợp nếu có; nếu chỉ có software/none thì dùng CPU resvg. Người dùng cũng có thể ép CPU bất cứ lúc nào.
- **Cài đặt render** là một **view riêng** (nút `Cài đặt` trên top bar, có nút Quay lại): dùng dropdown `Select` chọn
  - `Tự động (ưu tiên GPU)` — GPU rời → GPU tích hợp → CPU; ưu tiên backend Metal > Vulkan > DX12 > GL (trên Windows Vulkan khởi tạo ~0.1s, DX12 ~3.8s nên Vulkan đứng trước);
  - `CPU (resvg)` — luôn khả dụng;
  - một GPU cụ thể trong danh sách adapter phát hiện được (kèm loại GPU và backend).
  Lựa chọn, theme và thư mục gần nhất được lưu trong DB local `%APPDATA%\svg-studio\app.db` (Windows) hoặc `~/.config/svg-studio/app.db` (Linux/macOS). View này có thể mở rộng thêm nhiều mục cài đặt sau.
- Đổi backend chạy nền (không chặn UI), giữ renderer cũ cho tới khi backend mới sẵn sàng rồi tự render lại preview; có generation counter để bỏ kết quả cấu hình cũ.
- **Zoom lớn / độ nét**: Vello có buffer nội bộ cố định — với đích lớn + scene phức tạp, GPU có thể âm thầm trả ảnh trong suốt ở từng tile. GPU renderer chia đích thành các tile ≤ 512px rồi ghép lại; tile nào trả về trống dù giao với vùng nội dung SVG sẽ được render lại bằng CPU resvg cho riêng tile đó, nên zoom không còn bị khoảng trống/mất ảnh. Preview viewport luôn có kích thước bằng vùng xem nên không phụ thuộc mức zoom. Highlight chỉ hiện khi preview đã render xong cùng view (zoom/pan) để viền không chạy trước ảnh.
- Benchmark file 1.8MB (2873 đối tượng): render GPU có tiling 2000×2000 ~90ms vs CPU `resvg` ~510ms. Bbox nền 2873 đối tượng ~254ms.

### UI / component

- `h_resizable` + `resizable_panel`: 3 pane kéo giãn (Thư viện / Preview / Đối tượng).
- `Button` (variant primary/outline/ghost), `Checkbox`, `Input` (filter), `Icon` (bộ Lucide qua `gpui_kit::assets::IconName`).
- `ScrollableElement::overflow_y_scrollbar` cho danh sách file & đối tượng.
- Thumbnail dùng trực tiếp `img(path)` (GPUI decode SVG, cache sẵn).
- Preview dùng `img(Arc<RenderImage>)` để kiểm soát độ nét khi zoom.

### Vì sao chọn các crate này

| Crate | Vai trò |
|-------|---------|
| `gpui-kit` | Framework native GPU (GPUI) + bộ component styled shadcn-style + icon Lucide |
| `usvg` | Parse SVG chuẩn hoá, resolve transform, tính bbox |
| `vello` + `vello_svg` + `wgpu` | Rasterize SVG trên GPU (Vello compute, wgpu backend) |
| `resvg` + `tiny-skia` | Rasterize SVG trên CPU (fallback / khi GPU không hỗ trợ) |
| `roxmltree` | Đọc DOM XML kèm byte-range để giữ nguyên source gốc |
| `rfd` | Native dialog chọn thư mục / lưu file |
| `rusqlite` (bundled) | DB SQLite local để lưu cấu hình app (theme, render, thư mục, editor, MCP) |
| `serde` + `serde_json` | JSON-RPC MCP, tool schemas, serialize state |
| `async-channel` | Kênh gửi lệnh MCP → UI thread |
| `anyhow` | Xử lý lỗi gọn |

### Font

Font UI bundle tại `assets/fonts/BeVietnamPro-Regular.ttf` (Be Vietnam Pro, SIL OFL — xem `assets/fonts/OFL.txt`),
nhúng vào binary và đăng ký bằng `cx.text_system().add_fonts(...)` trong `src/fonts.rs`, sau đó đặt `theme.font_family = "Be Vietnam Pro"`.

## Chạy thử

Môi trường đã cấu hình sẵn:
- Rust toolchain `stable-x86_64-pc-windows-gnu` + MinGW-w64 (WinLibs UCRT) làm linker.
- `tools/fxc.exe`: công cụ HLSL của Windows SDK, dùng bởi renderer D3D11 của GPUI. `.cargo/config.toml` đặt sẵn `GPUI_FXC_PATH`.

```powershell
cargo run --release

# Mở nhanh một file hoặc thư mục khi khởi động:
cargo run --release -- "C:\duong\dan\file.svg"
cargo run --release -- "C:\duong\dan\thu-muc"
# hoặc chạy trực tiếp:
.\target\release\svg-studio.exe "C:\duong\dan\file.svg"
```

### Nếu cài lại từ đầu trên Windows

```powershell
winget install --id BrechtSanders.WinLibs.POSIX.UCRT -e
rustup toolchain install stable-x86_64-pc-windows-gnu
rustup default stable-x86_64-pc-windows-gnu
```

GPUI cần `fxc.exe` để biên dịch shader D3D11. Repo đã có sẵn `tools/fxc.exe` và `.cargo/config.toml`:
```toml
[env]
GPUI_FXC_PATH = { value = "tools/fxc.exe", relative = true }
```
(Nếu dùng Windows SDK đầy đủ thì có thể bỏ cấu hình này, GPUI tự tìm `fxc.exe`.)

Lần build đầu compile toàn bộ GPUI khá lâu. Bin sau khi build: `target/release/svg-studio.exe`.

## Skills của gpui-kit

Đã cài hai skill chính thức của gpui-kit vào project tại `.commandcode/skills/`:
- `gpui-kit` — hướng dẫn kiến trúc, component, state, theming, testing của gpui-kit.
- `gpui-kit-design-guides` — design guides chuẩn cho UI gpui-kit.

Command Code tự load các skill project-level này; gọi `/gpui-kit` hoặc `/gpui-kit-design-guides` trong phiên mới.

## Ghi chú / hướng mở rộng

- Hit-test chọn đối tượng đã pixel-accurate (rasterize đúng shape tại điểm chuột, có defs/clip-path), không còn chọn nhầm theo bbox chữ nhật.
- Editor có undo/redo cho thao tác layer; file preview có undo/redo cho chỉnh sửa tách/gộp.
- Cache thumbnail xuống đĩa để mở thư mục lớn nhanh hơn.
- Hướng phát triển tiếp cho MCP/editor: rotate/flip layer, boolean path ops, sửa text của layer có sẵn, tool screenshot để AI tự kiểm tra thành quả, recolor/array layer.
