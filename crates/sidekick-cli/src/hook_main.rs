//! Ultra-fast (<5ms) standalone binary for Antigravity PreToolUse/Stop lifecycle hooks.

fn main() {
    let code = sidekick_core::capture::hook_handler::run_hook_stdio();
    std::process::exit(code);
}
