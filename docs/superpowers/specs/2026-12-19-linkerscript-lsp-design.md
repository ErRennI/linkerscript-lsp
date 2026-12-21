# Linker Script Language Server (Rust) + Zed Extension — Design

Date: 2026-12-19

## Purpose and rationale

In GNU ld linker scripts (`.ld`, `.lds`, `.x`), errors in MEMORY / SECTIONS /
symbols only surface at link time. Goal: see these errors in the editor while
typing, navigate quickly within scripts, and see computed addresses instantly.
The primary environment is **Zed**; since the server is editor-independent (LSP
standard), it should also work in Neovim/Helix.

## Goals

- Parse the whole GNU ld linker script language (see the scope list below).
- An extension that can be installed and used in Zed + the `linkerscript-lsp` program.
- Parsing that works (error tolerant) even on faulty / half-written code.

## Non-goals

- Being a real linker (reading object files, computing the real layout).
- Understanding command-line options (`-T`, `--defsym`) or the build system.
- Writing the highlighting grammar from scratch (the existing tree-sitter grammar is used).

## To avoid (counts as a failure even if it works)

- Showing a wrong error on a valid GNU ld script (false positive). Checks that
  cannot be certain must be warnings, not errors.
- Crashing on unknown syntax or giving up on processing the rest of the file.
- The formatter changing comments or meaning.

## Constraints

- Language: Rust (stable). Server: `tower-lsp` + `tokio`. Syntax tree: `rowan`.
- Zed extension: Rust → WASM, `zed_extension_api`; the existing
  `tree-sitter-linkerscript` grammar for highlighting.
- The server program is found on PATH by the extension (`cargo install`).

## Approaches

1. **Our own Zed extension + a separate Rust server, hand-written parser +
   rowan (CHOSEN).** Error tolerance, precise error locations, reliable
   formatting/renaming. Cost: writing the parser by hand.
2. Forking the existing `linkerscript-zed` extension — dependence on someone
   else's repository and a collision in the store; rejected.
3. Using tree-sitter in the server — coarse error messages, dependence on
   gaps in the grammar; contradicts the "complete" goal; rejected.

The user chose approach 1 (A + 1).

## Language scope

- Commands: `ENTRY`, `INCLUDE`, `INPUT`, `GROUP`, `AS_NEEDED`, `OUTPUT`,
  `SEARCH_DIR`, `STARTUP`, `OUTPUT_FORMAT`, `OUTPUT_ARCH`, `TARGET`,
  `REGION_ALIAS`, `ASSERT`, `EXTERN`, `FORCE_COMMON_ALLOCATION`,
  `INHIBIT_COMMON_ALLOCATION`, `FORCE_GROUP_ALLOCATION`, `INSERT AFTER/BEFORE`,
  `NOCROSSREFS`, `NOCROSSREFS_TO`, `LD_FEATURE`.
- `MEMORY { name (attr) : ORIGIN/org/o = expr, LENGTH/len/l = expr }`.
- `SECTIONS`: the full output section syntax
  (`name [addr] [(type)] : [AT(lma)] [ALIGN()] [ALIGN_WITH_INPUT] [SUBALIGN()]
  [ONLY_IF_RO|ONLY_IF_RW] { ... } [>region] [AT>lma_region] [:phdr...] [=fill]`),
  input section descriptions (`*(.text*)`, `KEEP`, `EXCLUDE_FILE`, `SORT*`,
  `INPUT_SECTION_FLAGS`, `COMMON`, `archive:member`), data commands
  (`BYTE/SHORT/LONG/QUAD/SQUAD`, `FILL`), `CREATE_OBJECT_SYMBOLS`,
  `CONSTRUCTORS`, `/DISCARD/`, `OVERLAY`, `. = ...` assignments.
- Assignments: `=`, `+=`, `-=`, `*=`, `/=`, `<<=`, `>>=`, `&=`, `|=`, `^=`,
  `HIDDEN`, `PROVIDE`, `PROVIDE_HIDDEN`.
- `PHDRS`, `VERSION { ... }` blocks.
- Expressions: C precedence rules, `?:`, number suffixes (`K`, `M`, octal/hexadecimal,
  `h`/`o`/`b` suffixes), built-in functions: `ABSOLUTE`, `ADDR`, `ALIGN`
  (1 and 2 arguments), `ALIGNOF`, `BLOCK`, `DATA_SEGMENT_ALIGN/END/RELRO_END`,
  `DEFINED`, `LENGTH`, `LOADADDR`, `LOG2CEIL`, `MAX`, `MIN`, `NEXT`, `ORIGIN`,
  `SEGMENT_START`, `SIZEOF`, `SIZEOF_HEADERS`, `CONSTANT(MAXPAGESIZE|COMMONPAGESIZE)`.
- `/* */` comments; the lexical rules for file names/symbols are compatible with GNU ld
  (e.g. `.text.*`, `*crtbegin.o`).

## Features

- **Diagnostics:** syntax errors (tolerant, keeps going);
  undefined memory region (`>REGION`, `AT>`, `REGION_ALIAS`); undefined PHDR;
  overlapping MEMORY regions (if they can be evaluated as constants); duplicate MEMORY /
  output section names (warning); `INCLUDE` file not found (warning — the file
  may come from the linker's `-L` search path or from the build output, e.g. Rust `OUT_DIR`);
  use of a symbol that is not defined anywhere in the file (warning — symbols may come from
  object files); unknown function / wrong number of arguments.
  If a file has an `INCLUDE` that cannot be resolved, undefined region/PHDR errors also
  fall back to warnings (the definition may be in the missing file).
- **Completion:** context-aware — top-level commands; region
  names after `>`/`AT>`; PHDR names after `:`; inside an expression, functions + symbols +
  section names (sections inside `ADDR(`, `SIZEOF(`; regions inside `ORIGIN(`, `LENGTH(`);
  inside an output section body, `KEEP`, `SORT`, common input patterns.
- **Hover:** short documentation for every keyword/function; the definition line for symbols, regions
  and sections; the computed value of constant expressions
  (`0x20020000 (128 KiB)`).
- **Navigation:** go to definition, all references, rename (symbol, region,
  section, PHDR) — including files linked by `INCLUDE`; document symbols (outline);
  workspace symbol search.
- **Other:** folding ranges, semantic highlighting (semantic tokens),
  formatting (whole document), inlay hints (end
  address/size next to MEMORY regions), signature help for functions.

## Rust embedded projects (cortex-m-rt, riscv-rt)

- Files in the `memory.x` / `link.x` style (`.x` extension) are a first-class target:
  all constructs in these files (e.g. `. = ASSERT(…)` as an expression,
  `KEEP(*(.vector_table.reset_vector))`, `*(.text .text.*)`, `PROVIDE(X = DefaultHandler)`,
  `INSERT AFTER`, `EXTERN(__EXCEPTIONS)`) are parsed without errors.
- Symbols that cortex-m-rt and riscv-rt define in their Rust code (`#[no_mangle]`, `#[export_name]`)
  and that the linker scripts use are in the known symbols
  list: no "undefined symbol" warning is given for them; hover states
  which crate they come from. The list is extracted from the crate sources.
- Hand-written corpus examples for files of this style (not verbatim copies).

## Performance

- Measurement-based optimization in the final stage: parsing, diagnostics and completion times
  are measured with large (≈50 000 lines) and realistic scripts; the goal is that,
  for a typical file, the diagnostics + completion response after every edit
  stays under 10 ms.
- The analysis cache invalidates only the changed file and the files
  connected to it by INCLUDE.
- In the `release` profile: LTO, `codegen-units = 1`, `strip`.
- Every optimization is proven by measurement before/after.

## Architecture

Cargo workspace:

- `crates/syntax` — lexer, event-based error-tolerant parser, `rowan`
  CST, typed AST wrappers.
- `crates/analysis` — semantic model (symbols, regions, sections, PHDRs,
  INCLUDE graph), expression evaluator, diagnostics and pure functions for every LSP
  feature (independent of LSP types, easy to test).
- `crates/lsp` — the `linkerscript-lsp` binary; with `tower-lsp`, a document
  store, non-incremental (full text) synchronization, calling the analysis.
- `zed-extension/` — `extension.toml`, `languages/linkerscript/config.toml`,
  tree-sitter queries (`highlights.scm` etc.), WASM extension code (finds
  `linkerscript-lsp` on PATH).

## Testing

- Parser: snapshot (`expect-test`) tests; no crash on any faulty
  input.
- Analysis: unit tests for each feature (test texts with a cursor marker).
- Real-world corpus: STM32/Cortex-M, Zephyr-style, Linux kernel-style,
  GNU ld default script-style examples — zero syntax errors expected.
- LSP end to end: a few smoke tests driving the server over stdin/stdout.

## Left to the implementer

- The details of the error recovery points, the formatter style rules
  (default of 4-space indentation), the content of the documentation texts.
- The exact repository/commit of the tree-sitter grammar (pinned in the extension).
- License: MIT (default call).

## Implementation notes (as built)

Where the implementation departs from the text above, the implementation is
authoritative:

- The server uses `tower-lsp-server`, the maintained fork of `tower-lsp`. It
  negotiates UTF-8 positions when the client offers them, and uses UTF-16
  otherwise.
- Fragment files (a file that is only ever included inside `MEMORY`,
  `SECTIONS` or an output section) are re-parsed in the context of their
  includers. Files opened on their own get their kind inferred from content.
- Severities follow what GNU ld does with the construct. A check is an
  `Error` only when ld rejects the script.
- The formatter keeps whitespace wherever removing it would make ld read two
  tokens as one name (for example `a , b` inside file name patterns).
- An edit invalidates only the cached models of files connected to the edited
  file through INCLUDE edges, using the edges from both before and after the
  edit.
