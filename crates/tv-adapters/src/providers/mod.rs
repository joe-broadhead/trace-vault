//! One module per supported provider, plus the helpers they share.

pub mod claude_code;
pub mod codex;
pub mod common;
pub mod dsh;
pub mod goose;
pub mod grok;
pub mod hermes;
pub mod openclaw;
pub mod opencode;
pub mod pi;
pub mod pi_durable;
pub mod prime;

pub use claude_code::ClaudeCodeAdapter;
pub use codex::CodexAdapter;
pub use dsh::DshAdapter;
pub use goose::GooseAdapter;
pub use grok::GrokAdapter;
pub use hermes::HermesAdapter;
pub use openclaw::OpenClawAdapter;
pub use opencode::OpenCodeAdapter;
pub use pi::PiAdapter;
pub use pi_durable::PiDurableAdapter;
pub use prime::PrimeAdapter;
