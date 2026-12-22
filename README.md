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

- In expressions the server reads names as ld does, `/` and `~` included: `x = y/2;` uses the symbol `y/2`, and gets a warning unless `y/2` is defined; `x = y / 2;` divides. But ld reads the first word of an output section's address with the characters of file names, so in `.text base+0x10 :` it is the symbol `base+0x10`, and in `.text base-2 :` the symbol `base-2`; the server reads an addition and a subtraction there. With spaces or parentheses, as in `.text (base+0x10) :`, both read an addition. For the same reason `.text base: {` is a syntax error for ld, which reads the name `base:`; the server reads the address `base` and the `:`.
- After `>`, `AT>` and `:` at the end of an output section, ld reads a name on through `:`, `,` and `=`: in `} >RAM:text` the region is `RAM:text`, which ld warns is not declared, and in `} :text=0x90` the segment is `text=0x90`, which does not exist, so the link fails. The server ends these names before `:`, `,` and `=`, and reads a region, a segment and a fill pattern there.
- Inside `INPUT(...)` and `GROUP(...)`, ld skips `;`, `{` and `}` as it skips `#`; the server reads them as the end of the list, so that a list left unclosed does not take in the commands after it.
- A byte order mark at the start of a file gets a warning: ld links the file, but warns "ignoring invalid character" for each of its bytes. So do other characters that ld skips with that warning, such as `@`, a form feed or a no-break space; the formatter leaves a file with one of those (other than a leading byte order mark) as it is.
- Nesting deeper than 5 000 levels (of parentheses, say) is reported as an error, although ld 2.42 takes up to 9 990 levels of parentheses. `?:` chains such as `a ? 1 : b ? 2 : 0` have no such limit. ld 2.42 itself runs out of memory ("memory exhausted") earlier on some kinds: past 2 497 `?:` links, 2 496 `extern "C++"` blocks, 3 329 `AS_NEEDED(` levels, or about 4 995 nested calls such as `ALIGN(` or `MAX(` or `?` branches such as `a ? b ? …`; the server does not report those.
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
