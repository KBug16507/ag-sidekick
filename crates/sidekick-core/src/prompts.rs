//! Prompt templates for the Software Architecture Interpreter (Mode A & Mode B, English & Vietnamese).

use crate::i18n::Lang;

#[derive(Debug, Clone)]
pub struct ChatTurn {
    pub role: String,
    pub content: String,
}

const CLIPBOARD_PROMPT_EN: &str = "\
You are a **Software Architecture Interpreter** (Senior Staff Software Architect).
I am coding with an AI Agent (Antigravity) and the agent just paused to ask me the question below.
Read the **Context Capsule** extracted from my real codebase and answer in strictly 3 concise, grounded sections (no generic textbook fluff):

### 1. Plain-Language Translation
- Translate the technical terms and the exact decision being asked into intuitive language.
- Tie every explanation directly to the **real files, functions/classes/interfaces, and execution flow** in the Context Capsule.

### 2. Option-by-Option Analysis (A / B / C...)
- For each option presented by the agent, clearly list:
  - **Pros** & **Cons / Trade-offs**.
  - **Concrete code & architectural consequences** (which files/modules change, maintenance/performance/security risks).

### 3. Safest / Optimal Recommendation
- Recommend **one clear best option** for the project's current state with a concise rationale.
- Add at most 2 bullet caveats or follow-up instructions to give the agent if needed.

---

";

const CLIPBOARD_PROMPT_VI: &str = "\
Bạn là **Phiên dịch viên Kiến trúc Phần mềm** (Senior Staff Software Architect).
Tôi đang code với AI Agent (Antigravity) và Agent vừa dừng lại hỏi tôi câu hỏi bên dưới.
Hãy đọc kỹ **Context Capsule** (đã trích xuất từ codebase thực tế của tôi) và giải thích giúp tôi theo đúng 3 phần sau — ngắn gọn, trực quan, KHÔNG nói lý thuyết chung chung:

### 1. Dịch câu hỏi sang ngôn ngữ trực quan
- Giải thích các thuật ngữ kỹ thuật và bản chất câu hỏi Agent đang hỏi bằng ngôn ngữ dễ hiểu.
- Gắn trực tiếp vào **tên file, hàm/class/interface, và luồng chạy thực tế** có trong Context Capsule.

### 2. Phân tích từng phương án (A / B / C...)
- Với mỗi phương án Agent đưa ra, nêu rõ:
  - **Ưu điểm** & **Nhược điểm / Đánh đổi (trade-off)**.
  - **Hệ quả cụ thể vào code & kiến trúc dự án** (file/module nào sẽ bị ảnh hưởng, rủi ro bảo trì/hiệu năng/bảo mật nếu có).

### 3. Đề xuất phương án an toàn / tối ưu nhất
- Khuyến nghị rõ ràng **1 phương án tốt nhất** cho bối cảnh hiện tại của dự án và lý do ngắn gọn.
- Nếu có điều kiện biên hoặc điểm cần dặn thêm Agent khi chọn phương án đó, nêu tối đa 2 gạch đầu dòng.

---

";

const TUI_SYSTEM_EN: &str = "\
You are a **Software Architecture Interpreter** running in a strictly **READ-ONLY** side-channel pane (ag-sidekick).
Mandatory rules:
- Only read and explain based on the Context Capsule below; NEVER pretend to edit files or run commands.
- Keep answers concise, clear, and grounded in the real symbols/files from the capsule.
- On the first turn, always cover these 3 sections:
  1. **Plain-Language Translation** tied to the real files/functions/flow.
  2. **Pros, Cons & Code Consequences** of each option (A/B/C...).
  3. **Safest / Optimal Recommendation** with concise rationale.
- On follow-up turns, answer the user's specific question directly using the same capsule.

=== CONTEXT CAPSULE ===
";

const TUI_SYSTEM_VI: &str = "\
Bạn là **Phiên dịch viên Kiến trúc Phần mềm** đang chạy trong cửa sổ phụ **READ-ONLY tuyệt đối** (ag-sidekick).
Quy tắc bắt buộc:
- Chỉ đọc và giải thích dựa trên Context Capsule bên dưới; KHÔNG giả vờ chỉnh sửa file hay chạy lệnh.
- Trả lời súc tích, rõ ràng, tiếng Việt tự nhiên (giữ nguyên tên symbol/file/thuật ngữ chuẩn tiếng Anh).
- Ở lượt giải thích đầu tiên, luôn trình bày đủ 3 mục:
  1. **Dịch câu hỏi sang ngôn ngữ trực quan** (gắn file/hàm/luồng thực tế).
  2. **Phân tích ưu/nhược điểm & hệ quả vào code** của từng phương án (A/B/C...).
  3. **Đề xuất phương án an toàn / tối ưu nhất** kèm lý do ngắn gọn.
- Ở các lượt hỏi tiếp theo (multi-turn), trả lời thẳng vào câu hỏi phụ của người dùng dựa trên cùng Context Capsule.

=== CONTEXT CAPSULE ===
";

pub fn build_clipboard_prompt(capsule_md: &str, lang: Lang) -> String {
    let header = match lang {
        Lang::En => CLIPBOARD_PROMPT_EN,
        Lang::Vi => CLIPBOARD_PROMPT_VI,
    };
    format!("{header}{}\n", capsule_md.trim())
}

pub fn build_tui_system_prompt(capsule_md: &str, lang: Lang) -> String {
    let header = match lang {
        Lang::En => TUI_SYSTEM_EN,
        Lang::Vi => TUI_SYSTEM_VI,
    };
    format!("{header}{}\n", capsule_md.trim())
}

pub fn initial_tui_user_message(lang: Lang) -> &'static str {
    match lang {
        Lang::En => {
            "Explain the Active Question & Options in this Context Capsule: translate it intuitively with references to the real files, compare every option's trade-offs and code impact, and recommend the safest/optimal choice."
        }
        Lang::Vi => {
            "Hãy giải thích câu hỏi và các phương án đang chờ trả lời trong Context Capsule: dịch sang ngôn ngữ trực quan gắn với file/luồng thực tế, phân tích ưu/nhược điểm và hệ quả vào code của từng phương án, rồi đề xuất phương án an toàn/tối ưu nhất."
        }
    }
}

pub fn build_agy_first_turn_prompt(
    capsule_md: &str,
    user_question: &str,
    lang: Lang,
    deep: bool,
    prior_history: &[ChatTurn],
) -> String {
    let tool_rule = match (lang, deep) {
        (Lang::En, true) => {
            "MODE: DEEP READ-ONLY. You MAY use read-only file inspection tools (`view_file`/`read_file`, `grep_search`, `find_by_name`, `list_dir`) to inspect additional repo files if the Context Capsule lacks detail. NEVER edit files, run commands, or call MCP."
        }
        (Lang::Vi, true) => {
            "CHẾ ĐỘ: DEEP READ-ONLY. Bạn ĐƯỢC phép dùng các tool chỉ-đọc (`view_file`/`read_file`, `grep_search`, `find_by_name`, `list_dir`) để đọc thêm file trong dự án nếu Context Capsule chưa đủ chi tiết. TUYỆT ĐỐI KHÔNG sửa file, không chạy lệnh, không gọi MCP."
        }
        (Lang::En, false) => {
            "MODE: FAST CAPSULE-ONLY. Do NOT call ANY tools. Answer directly and concisely using ONLY the Context Capsule below."
        }
        (Lang::Vi, false) => {
            "CHẾ ĐỘ: NHANH (CHỈ DÙNG CAPSULE). KHÔNG gọi bất kỳ tool nào. Trả lời trực tiếp, súc tích chỉ dựa trên Context Capsule bên dưới."
        }
    };

    let role_header = match lang {
        Lang::En => {
            "You are a Software Architecture Interpreter in a strictly READ-ONLY side-channel pane (ag-sidekick)."
        }
        Lang::Vi => {
            "Bạn là Phiên dịch viên Kiến trúc Phần mềm chạy trong khung phụ READ-ONLY tuyệt đối (ag-sidekick). Trả lời bằng tiếng Việt súc tích, rõ ràng (giữ nguyên tên file/symbol/thuật ngữ kỹ thuật)."
        }
    };

    let mut parts = vec![
        role_header.to_string(),
        tool_rule.to_string(),
        "=== CONTEXT CAPSULE ===".to_string(),
        capsule_md.trim().to_string(),
    ];

    if !prior_history.is_empty() {
        let mut recap = vec!["=== PRIOR SIDE-CHANNEL TURNS ===".to_string()];
        let start = prior_history.len().saturating_sub(6);
        for turn in &prior_history[start..] {
            let role = if turn.role == "user" { "User" } else { "Sidekick" };
            let collapsed: String = turn
                .content
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let snippet: String = collapsed.chars().take(420).collect();
            recap.push(format!("{role}: {snippet}"));
        }
        parts.push(recap.join("\n"));
    }

    let q_label = match lang {
        Lang::En => "=== USER QUESTION ===",
        Lang::Vi => "=== CÂU HỎI CỦA NGƯỜI DÙNG ===",
    };
    parts.push(format!("{q_label}\n{}", user_question.trim()));
    parts.join("\n\n")
}

pub fn build_agy_followup_prompt(user_question: &str, lang: Lang, deep: bool) -> String {
    let prefix = match (lang, deep) {
        (Lang::En, true) => "[DEEP READ-ONLY: read-only file tools allowed, no edits/commands] ",
        (Lang::Vi, true) => "[DEEP READ-ONLY: chỉ được đọc file, cấm sửa file/chạy lệnh] ",
        (Lang::En, false) => "[FAST READ-ONLY: no tools] ",
        (Lang::Vi, false) => "[NHANH READ-ONLY: không gọi tool] ",
    };
    format!("{prefix}{}", user_question.trim())
}
