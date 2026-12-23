# linkerscript-lsp

A fault-tolerant language server for GNU ld linker scripts (`.ld`, `.lds`, `.x`), written in Rust, plus a Zed extension that runs it.

## Features

- Diagnostics (syntax errors, semantic checks on symbols, regions and sections)
- Warnings where GNU ld reads a script other than it looks: an operator glued into a name (`y/2`), a comma glued to a pattern (`*(.text, .data)`), an assignment read as a file name (`_etext=.;` in an output section)
- Warnings for a file `INCLUDE`d twice that declares memory regions (an error if it has a `REGION_ALIAS`), and for `ADDR`, `SIZEOF` and the like of a name that is no output section
- Quick fixes: "Change to …" for undefined names, "Add to MEMORY", "Remove the comma(s)", "Add spaces around `/`" and "Add spaces around `=`"
- Completion (triggers: `>`, `(`, `:`, `.`)
- Hover and signature help for keywords and built-in functions
- Go to definition, find references, rename
- Document highlights of the name under the cursor, and document links for `INCLUDE` paths
- Document and workspace symbols
- Folding ranges
- Semantic tokens, with custom token types `region`, `section` and `phdr`
- Formatting (4-space indentation, comments preserved, the file's dominant line ending kept, what ld reads unchanged)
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

- In expressions the server reads names as ld does, `/` and `~` included: `x = y/2;` uses the symbol `y/2`, and gets a warning unless `y/2` is defined; `x = y / 2;` divides. But ld reads the first word of an output section's address with the characters of file names, so in `.text base+0x10 :` it is the symbol `base+0x10`, and in `.text base-2 :` the symbol `base-2`; the server reads an addition and a subtraction there, in hover and inlay hints too. The same holds for `~`: in `.data ~0 :` the address is the symbol `~0` for ld, and the complement of 0 for the server. With spaces or parentheses, as in `.text (base+0x10) :`, both read an addition. For the same reason `.text base: {` is a syntax error for ld, which reads the name `base:`; the server reads the address `base` and the `:`.
- ld reads a word of hex digits with a radix suffix (`h`, `x`, `o`, `b` or `d`, in either case), such as `ABh`, and `$` followed by hex digits, such as `$1f`, as numbers. In expressions the server reads these as symbol names, and warns that they are not defined.
- A byte order mark at the start of a file gets a warning: ld links the file, but warns "ignoring invalid character" for each of its bytes. So do other characters that ld skips with that warning, such as `@`, a form feed or a no-break space, and, outside of expressions and section bodies, characters such as `|`, `%` and `<`, which start no token where ld reads commands; the formatter leaves a file with one of those (other than a leading byte order mark) as it is.
- In expressions ld also skips `[` and `]`, warning "ignoring invalid character `[' in expression": it links `x = [1] + 2;` as `x = 1 + 2;`, and `.text ALIGN(4) [ : {` as if the `[` were not there. The server reports a syntax error there.
- Some scripts that ld stops at with a syntax error get no error from the server: a command given more names than it takes, as in `ENTRY(a b)` or `ENTRY(_start ~)` (a `~` alone is a name for ld); `ENTRY(_start =)` and `ENTRY(_start <=)`; and a second `>`, or a `<=`, before the `AT>` of an output section, as in `>RAM > AT>RAM` (the server warns only that there is no region `AT`). A script with `PHDRS` that assigns no output section to any of its segments makes ld stop with "no sections assigned to phdrs"; the server does not report it.
- Nesting deeper than 5 000 levels is reported as an error: of parentheses, say, or of links of a `?:` chain such as `a ? 1 : b ? 2 : 0`, each of which nests one level deeper. ld 2.42 takes up to 9 990 levels of parentheses. It runs out of memory ("memory exhausted") earlier on some kinds: past 2 497 `?:` links, 2 496 `extern "C++"` blocks, 3 329 `AS_NEEDED(` levels, or about 4 995 nested calls such as `ALIGN(` or `MAX(` or `?` branches such as `a ? b ? …`; the server does not report those up to 5 000 levels.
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
