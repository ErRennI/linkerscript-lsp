use std::collections::HashMap;

use zed_extension_api::{
    self as zed,
    settings::{CommandSettings, LspSettings},
    LanguageServerId, Result,
};

const SERVER_BINARY: &str = "linkerscript-lsp";

struct LinkerScriptExtension;

impl zed::Extension for LinkerScriptExtension {
    fn new() -> Self {
        LinkerScriptExtension
    }

    fn language_server_command(
        &mut self,
        language_server_id: &LanguageServerId,
        worktree: &zed::Worktree,
    ) -> Result<zed::Command> {
        let binary = LspSettings::for_worktree(language_server_id.as_ref(), worktree)
            .ok()
            .and_then(|settings| settings.binary);

        resolve_command(
            binary,
            || worktree.which(SERVER_BINARY),
            worktree.shell_env(),
        )
    }
}

fn resolve_command(
    binary: Option<CommandSettings>,
    which: impl FnOnce() -> Option<String>,
    shell_env: zed::EnvVars,
) -> Result<zed::Command> {
    let (configured_path, args, env_overrides) = match binary {
        Some(binary) => (binary.path, binary.arguments, binary.env),
        None => (None, None, None),
    };

    let command = configured_path
        .filter(|path| !path.is_empty())
        .or_else(which)
        .ok_or_else(missing_binary_message)?;

    Ok(zed::Command {
        command,
        args: args.unwrap_or_default(),
        env: merge_env(shell_env, env_overrides),
    })
}

fn merge_env(mut base: zed::EnvVars, overrides: Option<HashMap<String, String>>) -> zed::EnvVars {
    if let Some(overrides) = overrides {
        for (key, value) in overrides {
            if let Some(entry) = base.iter_mut().find(|(k, _)| k == &key) {
                entry.1 = value;
            } else {
                base.push((key, value));
            }
        }
    }
    base
}

fn missing_binary_message() -> String {
    format!(
        "`{SERVER_BINARY}` was not found on PATH. Install it from a checkout of \
         https://github.com/ErRennI/linkerscript-lsp with `cargo install --path crates/lsp` \
         and make sure ~/.cargo/bin is on PATH, or set `lsp.{SERVER_BINARY}.binary.path` \
         in your Zed settings if ~/.cargo/bin is not on your GUI PATH."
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
        assert!(msg.contains("lsp.linkerscript-lsp.binary.path"));
    }

    #[test]
    fn resolve_command_uses_configured_binary_args_and_env() {
        let mut env = HashMap::new();
        env.insert("RUST_LOG".to_string(), "debug".to_string());
        env.insert("EXISTING".to_string(), "override".to_string());

        let binary = CommandSettings {
            path: Some("/custom/bin/linkerscript-lsp".to_string()),
            arguments: Some(vec!["--stdio".to_string()]),
            env: Some(env),
        };
        let shell_env = vec![
            ("PATH".to_string(), "/usr/bin".to_string()),
            ("EXISTING".to_string(), "base".to_string()),
        ];

        let cmd = resolve_command(
            Some(binary),
            || panic!("which should not be called when binary.path is configured"),
            shell_env,
        )
        .expect("configured binary should resolve");

        assert_eq!(cmd.command, "/custom/bin/linkerscript-lsp");
        assert_eq!(cmd.args, vec!["--stdio"]);
        assert!(cmd
            .env
            .contains(&("PATH".to_string(), "/usr/bin".to_string())));
        assert!(cmd
            .env
            .contains(&("EXISTING".to_string(), "override".to_string())));
        assert!(!cmd
            .env
            .contains(&("EXISTING".to_string(), "base".to_string())));
        assert!(cmd
            .env
            .contains(&("RUST_LOG".to_string(), "debug".to_string())));
    }

    #[test]
    fn resolve_command_falls_back_to_which_when_unconfigured_or_empty() {
        let shell_env = vec![("PATH".to_string(), "/usr/bin".to_string())];
        let cmd = resolve_command(
            None,
            || Some("/usr/local/bin/linkerscript-lsp".to_string()),
            shell_env.clone(),
        )
        .expect("PATH binary should resolve");
        assert_eq!(cmd.command, "/usr/local/bin/linkerscript-lsp");
        assert!(cmd.args.is_empty());
        assert_eq!(cmd.env, shell_env);

        let empty_path = CommandSettings {
            path: Some(String::new()),
            arguments: None,
            env: None,
        };
        let cmd = resolve_command(
            Some(empty_path),
            || Some("/usr/local/bin/linkerscript-lsp".to_string()),
            shell_env,
        )
        .expect("empty binary.path should fall back to PATH");
        assert_eq!(cmd.command, "/usr/local/bin/linkerscript-lsp");
    }

    #[test]
    fn resolve_command_errors_when_binary_missing() {
        let Err(err) = resolve_command(None, || None, Vec::new()) else {
            panic!("missing binary should return an error");
        };
        assert_eq!(err, missing_binary_message());
    }
}
