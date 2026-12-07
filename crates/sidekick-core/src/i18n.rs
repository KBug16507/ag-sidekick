//! English-first (`en` default) + full Vietnamese (`vi`) localization strings.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    Vi,
}

impl Lang {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "vi" | "vn" | "vietnamese" => Self::Vi,
            _ => Self::En,
        }
    }

    pub fn as_code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Vi => "vi",
        }
    }
}

impl fmt::Display for Lang {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_code())
    }
}

pub struct UiStrings {
    pub thinking: &'static str,
    pub keybinds_bar: &'static str,
    pub loading_agy_models: &'static str,
    pub model_picker_title: &'static str,
    pub model_picker_hint: &'static str,
    pub model_picker_prompt: &'static str,
    pub invalid_number: &'static str,
    pub deep_mode_notice: &'static str,
    pub missing_creds_warning: &'static str,
    pub saved_default_model: &'static str,
    pub save_model_failed: &'static str,
    pub switched_and_saved: &'static str,
    pub switched_save_failed: &'static str,
    pub switched_model: &'static str,
    pub reloaded_capsule: &'static str,
    pub stream_interrupted: &'static str,
    pub session_closed: &'static str,
    pub copy_notif_title: &'static str,
    pub copy_notif_body_fmt: &'static str,
    pub copied_status: &'static str,
    pub input_placeholder: &'static str,
    pub empty_chat_hint: &'static str,
}

pub fn strings(lang: Lang) -> &'static UiStrings {
    match lang {
        Lang::En => &EN_STRINGS,
        Lang::Vi => &VI_STRINGS,
    }
}

static EN_STRINGS: UiStrings = UiStrings {
    thinking: "thinking...",
    keybinds_bar: "[Enter: explain A/B/C] [m: model] [/deep <q>: read-only inspect] [c: copy] [r: reload] [Esc/q: close]",
    loading_agy_models: "Loading available models from `agy models`...",
    model_picker_title: "Select Model (Read-Only Side-Channel)",
    model_picker_hint: "↑/↓: move  •  Enter: use now  •  s: use & save default  •  Esc: cancel",
    model_picker_prompt: "Model # or id> ",
    invalid_number: "Invalid model number:",
    deep_mode_notice: "may inspect repo files (writes & commands blocked)...",
    missing_creds_warning: "Neither `agy` CLI nor an external LLM API key was found for Mode B.\n  • Sign in to `agy` to use it directly with zero external API keys, OR:\n  • Set GEMINI_API_KEY / AG_SIDEKICK_BASE_URL (e.g. http://localhost:11434/v1 for Ollama)\n  • Press [c] to copy the prompt to your clipboard (0 tokens) or [Esc]/[q] to quit.",
    saved_default_model: "Saved default model",
    save_model_failed: "Failed to save default model:",
    switched_and_saved: "Switched & saved default model",
    switched_save_failed: "Switched model, but failed to save config:",
    switched_model: "Switched model to",
    reloaded_capsule: "Reloaded capsule and reset side-channel session",
    stream_interrupted: "(stream interrupted)",
    session_closed: "Session closed — ephemeral side-channel memory cleared (0 lines written to main agent).",
    copy_notif_title: "ag-sidekick · Context Copied",
    copy_notif_body_fmt: "words ready — press Ctrl+V into Gemini Web (0 tokens).",
    copied_status: "Copied context prompt to clipboard",
    input_placeholder: "Type a question, hit empty Enter to explain A/B/C, or use /deep, /model, /reload...",
    empty_chat_hint: "Read-only side-channel ready. Press [Enter] to translate & compare A/B/C options, type any question, or use /deep <question> to inspect files safely.",
};

static VI_STRINGS: UiStrings = UiStrings {
    thinking: "đang suy nghĩ...",
    keybinds_bar: "[Enter trống: giải thích A/B/C] [m: đổi model] [/deep <câu hỏi>: đọc sâu] [c: copy] [r: tải lại] [Esc/q: đóng]",
    loading_agy_models: "Đang tải danh sách model từ `agy models`...",
    model_picker_title: "Chọn Model (Kênh phụ Read-Only)",
    model_picker_hint: "↑/↓: chọn  •  Enter: dùng ngay  •  s: dùng & lưu mặc định  •  Esc: hủy",
    model_picker_prompt: "Số hoặc tên model> ",
    invalid_number: "Số không hợp lệ:",
    deep_mode_notice: "có thể đọc thêm file trong repo (chặn ghi/lệnh)...",
    missing_creds_warning: "Chưa tìm thấy `agy` hoặc API key cho Mode B.\n  • Đăng nhập `agy` để dùng trực tiếp (không cần key ngoài), hoặc:\n  • Đặt GEMINI_API_KEY / AG_SIDEKICK_BASE_URL (vd http://localhost:11434/v1 cho Ollama)\n  • Bấm [c] để copy prompt sang Clipboard (0 token) hoặc [Esc]/[q] để thoát.",
    saved_default_model: "Đã lưu model mặc định",
    save_model_failed: "Không thể lưu model mặc định:",
    switched_and_saved: "Đã chuyển & lưu mặc định",
    switched_save_failed: "Đã chuyển model nhưng không thể lưu cấu hình:",
    switched_model: "Đã đổi model sang",
    reloaded_capsule: "Đã tải lại capsule và làm mới phiên phụ",
    stream_interrupted: "(đã dừng stream)",
    session_closed: "Đã đóng phiên — xóa sạch bộ nhớ phụ trong RAM (0 dòng ghi vào Agent chính).",
    copy_notif_title: "ag-sidekick · Đã copy ngữ cảnh",
    copy_notif_body_fmt: "từ đã sẵn sàng — bấm Ctrl+V vào Gemini Web (0 token).",
    copied_status: "Đã copy prompt ngữ cảnh vào clipboard",
    input_placeholder: "Gõ câu hỏi, bấm Enter trống để giải thích A/B/C, hoặc dùng /deep, /model, /reload...",
    empty_chat_hint: "Kênh phụ Read-Only sẵn sàng. Bấm [Enter] để dịch & so sánh A/B/C, gõ câu hỏi bất kỳ, hoặc dùng /deep <câu hỏi> để AI đọc thêm file an toàn.",
};
