# linkerscript-lsp

A fault-tolerant language server for GNU ld linker scripts (`.ld`, `.lds`, `.x`), written in Rust, plus a Zed extension that runs it.

## Features

- Diagnostics (syntax errors, semantic checks on symbols, regions and sections)
- Warnings where GNU ld reads a script other than it looks: an operator glued into a name (`y/2`), a comma glued to a pattern (`*(.text, .data)`), an assignment read as a file name (`_etext=.;` in an output section), a command read as one (`ENTRY(.text)` in an output section)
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

The server reports an error only where the script alone makes GNU ld 2.42 stop, whatever the command line and the input files. What ld decides with those, or only as it lays out the sections, is a warning at most, or not reported:

- Names that an input file, an `-L` path or the build may provide get warnings, not errors: undefined symbols (also one that only `x += 1` defines, or one in `ALIGN(y)`), names that ld reads as files it cannot find (as `x=.` or `a.o,` in a section body), and `INCLUDE`d files that are not next to the script or in its `SEARCH_DIR`s. A script is checked with the files it includes that the server finds there, not with ld's working directory or `-L` paths, where ld finds them: so an include cycle or a chain of more than 10 included files gets a warning, and a name from such a file (as when riscv-rt's `link.x` is opened without its `memory.x`) is found only where the server finds the files.
- A `REGION_ALIAS` of a region that is not declared, or declared only after it, gets a warning, as a script given before with `-T` may declare it; `>A` before `REGION_ALIAS("A", ...)` is an error, as ld then stops whatever it read before.
- Another script given with `-T` before this one can place sections and assign segments, so these are warnings: `ADDR` or `LOADADDR` of a section that ld has not placed where it evaluates them (in an address, `AT(...)`, `SUBALIGN` or an assignment to `.`), and `PHDRS` segments that no output section is assigned to.
- ld's configuration decides which names `OUTPUT_FORMAT`, `TARGET` and `OUTPUT_ARCH` take, and its default script where `INSERT AFTER` or `INSERT BEFORE` goes; the server checks neither.
- ld finds some failures only as it lays out the sections, and the server does not lay them out: overlapping load addresses (an `OVERLAY` with `AT(...)` included), a region that its sections overflow, the location counter moving backwards, and an `ASSERT` on the layout that fails. A division by zero is an error where its divisor is 0 whatever the inputs and the command line (`1 / 0`, `y / ABSOLUTE(0)`, `1 / (CONSTANT(MAXPAGESIZE) - CONSTANT(MAXPAGESIZE))`); one whose divisor holds a symbol, a section or `.`, as `1 / (y - y)` or `1 / ALIGN(0)`, is not reported, as the server does not work out their values.
- A symbol in a branch of `?:` that ld never takes still gets the warning of an undefined symbol.
- Nesting is reported where ld's parser runs out of stack ("memory exhausted": it holds 10 000 states, and each kind of nesting takes its own number of them), and at 5 000 levels of the server's parser. For kinds that take the server two levels for each of ld's, such as `1 + (` nested in itself, the server reports an error from about 2 500 levels on, where ld takes up to about 3 330. In an `INCLUDE`d file, the nesting is counted from the start of that file, so ld, which counts the states of the script around the `INCLUDE` too, may stop earlier than reported.
- A byte order mark at the start of a file gets a warning: ld links the file, but warns "ignoring invalid character" for each of its bytes. So do other characters that ld skips with that warning, such as `@`, a form feed or a no-break space; outside of expressions and section bodies, characters such as `|`, `%` and `<`, which start no token where ld reads commands; and `[` and `]` in expressions, as in `x = [1] + 2;`; the formatter leaves a file with one of those (other than a leading byte order mark) as it is.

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
