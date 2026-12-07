# ag-sidekick

**Zero-Idle-Token Local Context Capsule & Side-Channel Explainer** cho **Antigravity CLI (`agy`)** và **Antigravity Desktop**.

Giải quyết triệt để bài toán **"Side-channel Context Loss"**: khi Agent dừng lại hỏi câu hỏi kiến trúc qua `ask_question` (A/B/C) hoặc chờ xác nhận, bạn có thể gọi lời giải thích sát 100% codebase ngay lập tức — **tốn đúng 0 token** nếu bạn tự hiểu và trả lời luôn, và **không bao giờ ghi rác vào context của Agent chính**.

---

## Kiến trúc 2 Pha Độc lập (Zero-Token Idle Overhead)

```mermaid
flowchart LR
    subgraph AG["Antigravity CLI / Desktop"]
        Q["Agent dừng ở ask_question / Stop"]
        TR["transcript.jsonl"]
    end

    subgraph P1["Pha 1: Local Context Capsule Builder (100% CPU Local · 0 Token · <100ms)"]
        H1[".agents/hooks.json<br/>PreToolUse + Stop"]
        H2["ag-sidekick watch / wrap<br/>Transcript Watcher & PTY"]
        EX["Extractor:<br/>1. Question & Options<br/>2. Recent 3-5 Tool Trail<br/>3. git + AST/Regex Signatures<br/>4. graphify-out/ Auto-detect"]
        RD["Secret Redactor<br/>(.env / API Keys / JWT / PEM)"]
        CAP["$XDG_RUNTIME_DIR/ag_capsule.md<br/>(luôn < 2.500 từ)"]
    end

    subgraph P2["Pha 2: On-Demand Dual-Mode Explainer (chỉ chạy khi bạn bấm gọi)"]
        MA["Mode A: ag-sidekick copy<br/>Prompt Phiên dịch Kiến trúc<br/>wl-copy / xclip / pbcopy + notify-send"]
        GW["Gemini Web (Ctrl+V · 0 Token phiên code)"]
        MB["Mode B: ag-sidekick ask<br/>tmux display-popup / Floating Terminal<br/>Gemini Flash-Lite / Custom Endpoint"]
        EP["Read-Only Multi-Turn TUI<br/>Esc / q -> Hủy sạch RAM"]
    end

    Q --> H1 --> EX
    TR --> H2 --> EX
    EX --> RD --> CAP

    CAP -. "Khi gặp câu khó (Mode A)" .-> MA --> GW
    CAP -. "Khi cần hỏi đáp nhanh (Mode B)" .-> MB --> EP
```

---

## Cấu trúc Mã nguồn

```text
ag-sidekicks/
├── .agents/
│   ├── hooks.json                       # Antigravity Lifecycle Hooks (PreToolUse: ask_question + Stop)
│   └── hooks/
│       ├── capture.py                   # Hook runner đa nền tảng (<50ms, pure stdlib)
│       └── capture.sh                   # POSIX shell wrapper
├── pyproject.toml                       # Python 3.11+, uv-managed, 0 mandatory dependencies
├── src/ag_sidekick/
│   ├── cli.py                           # CLI dispatcher với lazy imports (hook/build/watch/wrap/copy/ask/status/install-hooks)
│   ├── config.py                        # Đọc env vars & ~/.config/ag-sidekick/config.toml
│   ├── redact.py                        # Lọc tự động .env, API keys, JWT, PEM, URL credentials
│   ├── prompts.py                       # Template "Phiên dịch viên Kiến trúc Phần mềm" (vi/en)
│   ├── capsule/
│   │   ├── builder.py                   # Ghép 4 khối + giới hạn <2.500 từ + atomic write
│   │   ├── transcript.py                # Parse đuôi transcript.jsonl & auto-discover Antigravity brain
│   │   ├── code_context.py              # git status/diff + Python AST & TS/Go/Rust signature extractor
│   │   └── arch_graph.py                # Auto-detect graphify-out/graph.json, GRAPH_REPORT.md, ARCHITECTURE.md
│   ├── capture/
│   │   ├── hook_handler.py              # Xử lý chuẩn stdin/stdout JSON của Antigravity Hooks
│   │   ├── log_watcher.py               # Theo dõi tăng dần transcript.jsonl (CLI + Desktop)
│   │   └── pty_wrapper.py               # Bọc PTY nhẹ trong suốt (giữ nguyên màu, phím mũi tên, SIGWINCH)
│   ├── explain/
│   │   ├── agy_backend.py               # Backend stream-json pre-warmed dùng trực tiếp `agy` (Read-Only)
│   │   ├── clipboard_mode.py            # Mode A: Zero-Quota Clipboard Handoff
│   │   ├── llm.py                       # Streaming HTTP client (Gemini REST + OpenAI-compatible)
│   │   └── tui.py                       # Mode B: Ephemeral Read-Only Multi-Turn TUI (Esc/q thoát sạch)
│   └── platform/
│       ├── paths.py                     # XDG_RUNTIME_DIR -> tempdir, brain dirs
│       ├── clipboard.py                 # wl-copy / xclip / xsel / pbcopy / PowerShell
│       ├── notify.py                    # notify-send / osascript / Windows fallback
│       └── popup.py                     # tmux display-popup / kitty / foot / alacritty / ghostty / wt.exe
└── tests/                               # Bộ kiểm thử pytest đầy đủ
```

---

## Cài đặt nhanh trong 3 bước trên Linux

### Bước 1: Cài đặt `ag-sidekick` bằng `uv`
```bash
# Cài bản chuẩn (0 dependency, khởi chạy cực nhanh) từ thư mục repo:
uv tool install .

# (Tùy chọn) Kèm Rich Markdown cho giao diện Mode B đẹp hơn:
uv tool install ".[tui]"
```

### Bước 2: Kích hoạt Antigravity Hooks (chạy chung cho cả CLI & Desktop)
```bash
# Cài global vào ~/.gemini/config/hooks.json (tự động merge, KHÔNG ghi đè các hook có sẵn):
ag-sidekick install-hooks --global

# Kiểm tra trạng thái & các backend (wl-copy / notify-send / popup):
ag-sidekick status
```
*(Nếu không muốn dùng hooks, bạn vẫn có thể chạy `ag-sidekick watch` ở nền hoặc bọc CLI bằng `ag-sidekick wrap -- agy`.)*

### Bước 3: Gán phím tắt 1 chạm (hoạt động ngay cả khi đang bị khóa ở menu `ask_question`)

#### Option A — Kitty Split ngay trong cùng 1 tab (KHÔNG đổi tab — khuyên dùng!)
Thêm vào `~/.config/kitty/kitty.conf`:
```conf
enabled_layouts splits:split_axis=horizontal,stack
map alt+/ launch --type=window --location=hsplit --bias=45 --cwd=current --title="ag-sidekick (Read-Only)" ag-sidekick ask --inline --workspace .
```
- Bấm **`Alt + /`** khi Agent đang hỏi → nửa trên giữ nguyên câu hỏi/menu A/B/C của `agy`, nửa dưới mở khung hỏi ngược dùng luôn `agy` (`gemini-4-hydrogen-low`, không cần API key ngoài).
- Gõ thẳng thắc mắc rồi `Enter`, hoặc bấm **`Enter` trống** để tự giải thích tổng quan A/B/C.
- Gõ **`/deep <câu hỏi>`** khi cần AI đọc thêm file trong repo (chế độ Read-Only tuyệt đối, chặn ghi/sửa/chạy lệnh).
- Bấm **`m`** (hoặc gõ **`/model`**, **`/model save`**) để chọn/đổi model ngay trong khung split.
- Bấm **`Esc`** hoặc **`q`** để đóng split, xóa sạch bộ nhớ RAM và tự dọn phiên tạm `agy`.

#### Option B — Phím tắt `tmux` (`~/.tmux.conf`)
```tmux
# Prefix + ?  -> Mở Mode B (TUI Popup nổi, Read-Only, bấm Esc hoặc q để đóng & hủy sạch)
bind-key ? display-popup -E -w 86% -h 82% -T " ag-sidekick (Read-Only) " "AG_SIDEKICK_IN_POPUP=1 ag-sidekick ask --inline"

# Prefix + y  -> Chạy Mode A (Copy ngữ cảnh + Prompt vào Clipboard, 0 token, dán thẳng vào Gemini Web)
bind-key y run-shell "ag-sidekick copy"
```

#### Option C — Phím tắt hệ thống trên Hyprland (`~/.config/hypr/hyprland.conf`)
```ini
# Cửa sổ nổi gọn cho Mode B
windowrulev2 = float, class:^(ag-sidekick-popup)$
windowrulev2 = center, class:^(ag-sidekick-popup)$
windowrulev2 = size 960 680, class:^(ag-sidekick-popup)$

# Super + Shift + C -> Mode A (Zero-Quota Copy sang Clipboard + notify-send)
bind = SUPER SHIFT, C, exec, ag-sidekick copy

# Super + Shift + E -> Mode B (Mở cửa sổ TUI nổi giải thích ngay)
bind = SUPER SHIFT, E, exec, ag-sidekick ask --popup
```

#### Option D — GNOME / KDE Plasma Custom Shortcuts
- **Mode A (Copy 0 token):** gán phím tắt (vd `Ctrl+Alt+C`) chạy lệnh `ag-sidekick copy`
- **Mode B (Popup giải thích):** gán phím tắt (vd `Ctrl+Alt+E`) chạy lệnh `ag-sidekick ask --popup`

---

## Cấu hình Biến môi trường (Mode B & Tùy chỉnh)

| Biến môi trường | Mặc định | Mô tả |
| :--- | :--- | :--- |
| `AG_SIDEKICK_PROVIDER` | `auto` | `auto` (ưu tiên `agy` nếu không đặt key ngoài), `agy`, `gemini`, hoặc `openai` (tương thích Ollama / OpenRouter / Groq / vLLM). |
| `AG_SIDEKICK_AGY_MODEL` | `gemini-4-hydrogen-low` | Model nhanh mặc định khi dùng backend `agy` (không cần API key ngoài). |
| `AG_SIDEKICK_DEEP_MODEL` | `gemini-4-carbon-low` | Model Read-Only mặc định cho lệnh `/deep` trên backend `agy`. |
| `GEMINI_API_KEY` / `AG_SIDEKICK_API_KEY` | _(trống)_ | API key ngoài cho Mode B (không bắt buộc nếu dùng backend `agy` hoặc Mode A). |
| `AG_SIDEKICK_MODEL` | _(theo provider)_ | Ép model cho Mode B (vd `gemini-2.5-flash-lite`, `gemini-4-neon-low`, `qwen2.5:7b`...). |
| `AG_SIDEKICK_BASE_URL` | _(mặc định theo provider)_ | Endpoint tùy chỉnh, vd `http://localhost:11434/v1` cho Ollama local. |
| `AG_SIDEKICK_LANG` | `vi` | Ngôn ngữ giải thích (`vi` hoặc `en`). |
| `AG_SIDEKICK_CAPSULE` | `$XDG_RUNTIME_DIR/ag_capsule.md` | Đường dẫn file capsule tùy chỉnh. |
| `AG_SIDEKICK_TERMINAL` | _(auto-detect)_ | Ép terminal emulator cho Mode B popup (vd `kitty --class ag-sidekick-popup --`). |

---

## An toàn & Bảo mật
- **Tự động bỏ qua file nhạy cảm:** `.env`, `.env.*`, `*.pem`, `*.key`, `id_rsa`, `credentials.json`, `secrets.*`, `.npmrc`, `.netrc` không bao giờ bị đọc nội dung vào capsule.
- **Lọc secret 2 lớp (Defense-in-Depth):** Tự động redact API keys (Gemini, OpenAI, Anthropic, GitHub, GitLab, Slack, AWS, Stripe, HuggingFace), JWT, Bearer/Basic Auth, Private Key PEM, password trong URL, và các biến môi trường nhạy cảm trước khi ghi `ag_capsule.md` **và** lần nữa trước khi copy vào Clipboard hoặc gửi lên Mode B.
- **Read-Only tuyệt đối:** Mode B chỉ giữ lịch sử hội thoại phụ trong RAM và xóa sạch khi nhấn `Esc` hoặc `q`.
