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

The extension looks up `linkerscript-lsp` on `PATH` (or uses `lsp.linkerscript-lsp.binary` in Zed settings if configured) and reports an error with install instructions if it is missing. It does not download binaries. To build the extension manually: `cargo build --release --target wasm32-wasip2 --manifest-path zed-extension/Cargo.toml`.

Zed disables LSP semantic tokens by default; to use the server's semantic tokens, set `"semantic_tokens": "combined"` (or `"full"`) globally or under `"languages": { "Linker Script": ... }` in your Zed settings. The extension bundles `semantic_token_rules.json` to map the server's custom token types `region`, `section`, and `phdr` to standard Zed theme styles (`type`, `label`, and `enum`/`constant`).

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

The server reports an error only where the script alone makes GNU ld 2.42 stop, whatever the command line and the input files. What ld decides with those, or only as it lays out the sections, is a warning at most, or not reported. What remains, each with the reason:

- Names that an input file, an `-L` path or the build may provide get warnings, not errors, as only those decide whether ld finds them: undefined symbols (also one that only `x += 1` defines, or one in `ALIGN(y)`), and names that ld reads as files it cannot find (as `x=.`, `a.o,` or `ENTRY(.text)` in a section body, where ld takes no command but `ASSERT`, `INCLUDE` and the `PROVIDE`s).
- `INCLUDE`d files are looked for next to the script and in its `SEARCH_DIR`s, not in ld's working directory or its `-L` paths, which the server does not know. So an include cycle, a chain of more than 10 included files and an `INCLUDE` of a file the server does not find get warnings; a name from such a file (as when riscv-rt's `link.x` is opened without its `memory.x`) is found only where the server finds the files; and an error that rests on what an included file holds, such as a region it declares again, holds where ld finds the same file.
- A file that no open file `INCLUDE`s, that does not start with a command and that has syntax errors as a script but none as the inside of a `MEMORY`, `SECTIONS` or output section block (as a `memory.x` holding only regions), is checked as such a fragment, meant to be included: the syntax errors that ld reports when it is given to `-T` alone are not shown for it, as the server cannot tell which way the file is used.
- A `REGION_ALIAS` of a region that is not declared, or declared only after it, gets a warning, as a script given before with `-T` may declare it; `>A` before `REGION_ALIAS("A", ...)` is an error, as ld then stops whatever it read before.
- Another script given with `-T` before this one can place sections and assign segments, so these are warnings: `ADDR` or `LOADADDR` of a section that ld has not placed where it evaluates them (in an address, `AT(...)`, `SUBALIGN` or an assignment to `.`), and `PHDRS` segments that no output section is assigned to.
- A segment that `PHDRS` does not define gets a warning where a section is placed in it, as in `.foo : { ... } :nope`: ld stops there only if it makes a section placed in it, which can depend on the input files and which the server does not work out (it makes a section that an input section goes in, or whose body has an assignment, data, a fill or `CREATE_OBJECT_SYMBOLS`, even where the section ends up empty), and only if no `PHDRS` in another script given with `-T`, before or after this one, defines the segment.
- ld's configuration decides which names `OUTPUT_FORMAT`, `TARGET` and `OUTPUT_ARCH` take, and its default script where `INSERT AFTER` or `INSERT BEFORE` goes; the server checks neither.
- ld finds some failures only as it lays out the sections, and the server does not lay them out: overlapping load addresses (an `OVERLAY` with `AT(...)` included), a region that its sections overflow, the location counter moving backwards, and an `ASSERT` on the layout that fails.
- A division by zero is an error where its divisor is 0 whatever the inputs and the command line and ld surely evaluates it (`1 / 0`, `y / ABSOLUTE(0)`, `1 / (CONSTANT(MAXPAGESIZE) - CONSTANT(MAXPAGESIZE))`). It is a warning where ld evaluates it only for some inputs: in the address of an output section that `ONLY_IF_RO` or `ONLY_IF_RW` keeps or drops by its input sections, in the `AT(...)` or `ALIGN(...)` of a section that ld makes only if an input section goes in it, in a `SUBALIGN(...)`, which ld evaluates only where an input section goes in the section, and in a `PROVIDE` or a branch of `?:` (see below). `DEFINED(y)` is 0 where ld evaluates it unless an input file or a `--defsym` given before the script defines `y`, or the script does before it, so `1 / DEFINED(y)` is a warning where the script assigns no `y`; where it does, the order of the definitions decides, which the server does not follow, and it is not reported. The server works out no values of symbols, sections or `.`, so a divisor that holds one is not reported, even where ld stops whatever the inputs, as at `1 / (y - y)`. An assignment to a symbol that divides by `.`, as `x = 1 / .;`, makes ld stop wherever it stands, at top level, in `SECTIONS` or in a section body, whatever script comes before, because ld first works out each such assignment with `.` at 0, before it places any section. `1 / ALIGN(0)` (which is `.`) and an assignment `. = 1 / .;` make ld stop only where `.` is 0 at that point: up to the first output section of the link, as at the start of a script and of its first `SECTIONS`, unless a script given before with `-T` has placed sections; at the start of a section body, where `.` is 0 whatever comes before; and later in a body where no input section has gone in before them, which the inputs and the scripts given before decide. None of these is reported.
- The server takes `CONSTRUCTORS` and an `INCLUDE` in a section body for what may place input sections in the section, as an input section description does: so its constraint, and what ld does with its attributes, get warnings there, also where ld decides them whatever the inputs, as the server works out neither what `CONSTRUCTORS` does for each output format nor what the included file holds.
- Some syntax errors of GNU ld are not reported, as the server does not read the text there as ld does yet: a comment written right after a word where ld reads commands, which ld reads on with the word (`SECTIONS/* c */{`, `.text/* c */ :`, `>RAM/* c */`, `MEMORY { RAM/* c */ :`), and the name of a memory region that is a keyword of expressions, such as `NOLOAD`, right after the expression of the region before it with no comma between them.
- ld evaluates a `PROVIDE` only if something uses its symbol and nothing else defines it, which an input or `--defsym` may do, and a branch of `?:` only if its condition takes it. So what stops ld only as it evaluates (an unknown `CONSTANT(...)` name, a zero divisor) gets a warning there, as in `PROVIDE(x = CONSTANT(PAGESIZE)); y = x;`, unless the server works out the condition, which it does only without symbols (`1 ? ... : ...`, not `y ? ... : ...` after `y = 1;`). A symbol in a branch of `?:` that ld never takes still gets the warning of an undefined symbol.
- Nesting is reported where ld's parser runs out of stack ("memory exhausted": it holds 10 000 states, and each kind of nesting takes its own number of them), and at 5 000 levels of the server's parser, which it needs to stay within its own stack. So parentheses, `~`, `!` and unary `-` nested from 5 000 levels on are errors, where ld takes up to about 9 990. For kinds that take the server two levels for each of ld's, such as `1 + (` nested in itself, the server reports an error from about 2 500 levels on, where ld takes up to about 3 330. In an `INCLUDE`d file, the nesting is counted from the start of that file, so ld, which counts the states of the script around the `INCLUDE` too, may stop earlier than reported.
- A byte order mark at the start of a file gets a warning: ld links the file, but warns "ignoring invalid character" for each of its bytes. So do other characters that ld skips with that warning, such as `@`, a form feed or a no-break space; outside of expressions and section bodies, characters such as `|`, `%` and `<`, which start no token where ld reads commands; and `[` and `]` in expressions and `EXTERN`, as in `x = [1] + 2;`; the formatter leaves a file with one of those (other than a leading byte order mark) as it is.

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
