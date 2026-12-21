# linkerscript-lsp

A fault-tolerant language server for GNU ld linker scripts (`.ld`, `.lds`, `.x`), written in Rust, plus a Zed extension that runs it.

## Features

- Diagnostics (syntax errors, semantic checks on symbols, regions and sections)
- Completion (triggers: `>`, `(`, `:`, `.`)
- Hover and signature help for keywords and built-in functions
- Go to definition, find references, rename
- Document and workspace symbols
- Folding ranges
- Semantic tokens, with custom token types `region`, `section` and `phdr`
- Formatting (4-space indentation, comments preserved)
- Inlay hints
- `INCLUDE` handling across files

The parser never panics and keeps working on half-written code.

## Install

Build and install the server (it must be on `PATH` as `linkerscript-lsp`):

```sh
cargo install --path crates/lsp
```

The repository uses Git's SHA-256 object format, so clone it with a recent Git and install from the checkout; `cargo install --git` cannot fetch SHA-256 repositories.

The server speaks LSP over stdio. `--stdio` is accepted and ignored; `--version` prints the version.

### Zed

1. Open the command palette and run `zed: install dev extension`.
2. Select the `zed-extension/` directory of this repository.

The extension looks up `linkerscript-lsp` on `PATH` and reports an error with install instructions if it is missing. It does not download binaries. To build the extension manually: `cargo build --release --target wasm32-wasip2 --manifest-path zed-extension/Cargo.toml`.

Zed needs no extra settings. Semantic tokens come from the server; it also emits the custom types `region`, `section` and `phdr`, which themes may or may not style.

### Neovim (0.11+)

```lua
vim.filetype.add({ extension = { ld = "ld", lds = "ld", x = "ld" } })

vim.lsp.config("linkerscript-lsp", {
  cmd = { "linkerscript-lsp" },
  filetypes = { "ld" },
  root_markers = { ".git" },
})
vim.lsp.enable("linkerscript-lsp")
```

### Helix

Helix ships a built-in `ld` language; attach the server to it in `languages.toml`:

```toml
[language-server.linkerscript-lsp]
command = "linkerscript-lsp"

[[language]]
name = "ld"
file-types = ["ld", "lds", "x"]
indent = { tab-width = 4, unit = "    " }
language-servers = ["linkerscript-lsp"]
```

Editor-side tree-sitter highlighting comes from third-party grammars, which may fail to parse some real-world scripts; the server's semantic tokens cover that.

## Known limitations

GNU ld reads names differently depending on where they are; the server approximates that. Where the two still differ:

- In an expression, a `/` between names written without spaces is part of one symbol name for ld: `x = y/2;` uses the symbol `y/2`. The server reads a division.
- In an input section list, a comma written right after a name is part of it for ld: `*(.text, .data)` places only `.data`, as the pattern `.text,` matches nothing. The server reads two patterns and does not warn.
- `/*` right after a number in a file name pattern opens a comment, as it does in an expression, unless the number is part of a path that starts with a name or a wildcard and goes on with only names, numbers and `/` (`build/2/*.o` and `*/1/*.o` are fine). So in `2/*.o(.text)` and `lib-1/*.o(.text)` the server reads a comment where ld reads a pattern, and reports errors; `[2]/*.o` and `lib-[1]/*.o` match the same files and work.
- Inside `INPUT(...)` and `GROUP(...)`, ld ignores a `#` and reads what follows as file names; the server reads a comment to the end of the line.
- A byte order mark at the start of a file gets a warning: ld links the file, but warns "ignoring invalid character" for each of its bytes. So do other characters that ld skips with that warning, such as `@`, a form feed or a no-break space; the formatter leaves a file with one of those (other than a leading byte order mark) as it is.
- Nesting deeper than 256 levels (of parentheses, say) is reported as an error; ld takes a few thousand.
- A script is checked with the files it `INCLUDE`s that are found next to it or in its `SEARCH_DIR`s, not with ld's `-L` paths, build output or other scripts given by more `-T` options. Names that come from those (as when riscv-rt's `link.x` is opened without its `memory.x`) get warnings, not errors, by design.

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

Layout: `crates/syntax` (lexer, parser, lossless CST), `crates/analysis` (editor features, independent of LSP), `crates/lsp` (server), `zed-extension/` (standalone crate, excluded from the workspace, built for `wasm32-wasip2`).

## License

MIT, copyright (c) 2026 ErRennI. See `LICENSE`.

Maintainer: ErRennI (<erenadadgn05@gmail.com>, [GitHub](https://github.com/ErRennI)).

## Acknowledgements

The Zed tree-sitter grammar is [tree-sitter-linkerscript](https://github.com/amaanq/tree-sitter-linkerscript) by amaanq (MIT), pinned in `zed-extension/extension.toml`. The query files in `zed-extension/languages/linkerscript/` are adapted from that repository's queries.
