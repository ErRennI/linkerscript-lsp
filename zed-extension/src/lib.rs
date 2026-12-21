use zed_extension_api::{self as zed, LanguageServerId, Result};

const SERVER_BINARY: &str = "linkerscript-lsp";

struct LinkerScriptExtension;

impl zed::Extension for LinkerScriptExtension {
    fn new() -> Self {
        LinkerScriptExtension
    }

    fn language_server_command(
        &mut self,
        _language_server_id: &LanguageServerId,
        worktree: &zed::Worktree,
    ) -> Result<zed::Command> {
        let path = worktree
            .which(SERVER_BINARY)
            .ok_or_else(missing_binary_message)?;
        Ok(zed::Command {
            command: path,
            args: Vec::new(),
            env: worktree.shell_env(),
        })
    }
}

fn missing_binary_message() -> String {
    format!(
        "`{SERVER_BINARY}` was not found on PATH. Install it from a checkout of \
         https://github.com/ErRennI/linkerscript-lsp with `cargo install --path crates/lsp` \
         and make sure ~/.cargo/bin is on PATH."
    )
}

zed::register_extension!(LinkerScriptExtension);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_binary_message_explains_how_to_install() {
        let msg = missing_binary_message();
        assert!(msg.contains("linkerscript-lsp"));
        assert!(msg.contains("cargo install --path crates/lsp"));
    }
}
