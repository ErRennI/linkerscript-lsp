# Linker Script LSP Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A complete, error-tolerant language server (`linkerscript-lsp`) for GNU ld linker scripts, written in Rust, and a Zed extension that runs it.

**Architecture:** The `syntax` crate produces a lossless `rowan` CST with a context-sensitive lexer plus a hand-written event-based parser. The `analysis` crate offers pure feature functions that are independent of LSP and work with byte offsets (`TextSize`). The `lsp` crate publishes them through `tower-lsp`, converting them to UTF-16 LSP positions.

**Tech Stack:** Rust stable (1.97), `rowan`, `tower-lsp`, `tokio`, `expect-test`, `zed_extension_api`.

**Spec:** `docs/superpowers/specs/2026-12-19-linkerscript-lsp-design.md`

## Global Constraints

- Uncertain checks are `Warning`, certain ones are `Error`; a valid GNU ld script never produces an `Error`.
- The parser never panics on any input; every byte goes into a token, every token goes into the CST (`tree.text() == input`).
- The formatter preserves comments; when its output is re-parsed it yields the same semantic structure (the token sequence without comments). Indentation is 4 spaces.
- Use of an undefined symbol is only a `Warning`.
- Server binary name: `linkerscript-lsp`. The Zed extension looks for it on PATH.
- File extensions: `ld`, `lds`, `x` (no `*.ld.in` in Zed either — YAGNI).
- License: MIT.

## Review Focus

1. **Context-dependent words:** `foo-bar.o`, `.text.*`, `*crt?.o` are a single file/pattern name in an input section; in an expression `a-b` is a subtraction. Expected: both are parsed correctly (tests of Task 4, 5).
2. **Half-written code:** an unclosed block such as `.text : { *(.text` and a `/*` left unclosed at the end of the file. Expected: the error is reported once, and outline and completion keep working (tests of Task 2, 9).
3. **INCLUDE cycle:** `a.ld` includes `b.ld`, `b.ld` includes `a.ld`. Expected: no infinite loop, symbols are seen once (test of Task 7).
4. **Overflow and division by zero:** if `ORIGIN(R) + LENGTH(R)` exceeds 2^64 or there is an `x / 0`, the evaluator returns `None`, no panic (test of Task 8).
5. **UTF-16 positions:** while there are Turkish/emoji characters in a comment, positions on the following lines are mapped correctly (test of Task 14).

---

## File structure

```
Cargo.toml                         # workspace
crates/syntax/src/
  lib.rs          # pub use; parse()
  kind.rs         # SyntaxKind, LinkerScriptLang (rowan::Language)
  lexer.rs        # lex()
  parser.rs       # Parser infrastructure (events, marker, recovery)
  grammar/mod.rs  # script, commands
  grammar/expr.rs # expressions
  grammar/memory.rs, phdrs.rs, version.rs, sections.rs
  ast.rs          # typed wrappers
crates/syntax/tests/{parse.rs, corpus.rs, corpus/*.ld}
crates/analysis/src/
  lib.rs          # Analysis, FileId, FileRange
  model.rs        # semantic model (definition/use)
  workspace.rs    # files + INCLUDE graph
  eval.rs         # expression evaluator
  docs.rs         # keyword/function documentation table
  known_symbols.rs # cortex-m-rt / riscv-rt symbols
  diagnostics.rs, completion.rs, hover.rs, navigation.rs,
  symbols.rs, folding.rs, semantic_tokens.rs, format.rs,
  inlay.rs, signature.rs
crates/analysis/src/tests/ (for each module)  + test_utils.rs ($0 cursor)
crates/lsp/src/{main.rs, server.rs, line_index.rs, convert.rs}
crates/lsp/tests/smoke.rs
zed-extension/{extension.toml, Cargo.toml, src/lib.rs,
  languages/linkerscript/{config.toml, highlights.scm, brackets.scm, outline.scm}}
LICENSE, README.md
```

---

### Task 1: Workspace scaffold and lexer

**Files:**
- Create: `Cargo.toml`, `crates/syntax/Cargo.toml`, `crates/syntax/src/{lib.rs,kind.rs,lexer.rs}`, `LICENSE`, `.gitignore`
- Test: `#[cfg(test)] mod tests` inside `crates/syntax/src/lexer.rs`

**Interfaces:**
- Produces:
  - `#[repr(u16)] enum SyntaxKind` — token kinds: `WHITESPACE, COMMENT, IDENT, NUMBER, STRING, L_PAREN, R_PAREN, L_CURLY, R_CURLY, COMMA, SEMICOLON, COLON, QUESTION, EQ, PLUS_EQ, MINUS_EQ, STAR_EQ, SLASH_EQ, SHL_EQ, SHR_EQ, AMP_EQ, PIPE_EQ, CARET_EQ, PLUS, MINUS, STAR, SLASH, PERCENT, SHL, SHR, AMP, AMP2, PIPE, PIPE2, CARET, TILDE, BANG, EQ2, NEQ, LT, GT, LTEQ, GTEQ, ERROR, EOF` + the node kinds to be added in Tasks 2–5. `impl From<SyntaxKind> for rowan::SyntaxKind`.
  - `enum LinkerScriptLang {}` (`rowan::Language`), `type SyntaxNode = rowan::SyntaxNode<LinkerScriptLang>`, `SyntaxToken`, `SyntaxElement`.
  - `struct Token { kind: SyntaxKind, len: TextSize }`, `fn lex(text: &str) -> Vec<Token>`.

Lexer rule (context-independent, fine-grained): `IDENT` = `[A-Za-z_.$][A-Za-z0-9_.$]*` (keywords are also IDENT — the parser looks at the text); `NUMBER` = `[0-9A-Za-z_]*` starting with a digit (prefix/suffix validation happens in eval); `STRING` = `"..."`; characters such as `-`, `*`, `?`, `/` are separate tokens. Joining file names is done in the parser in Task 5 (adjacent tokens with no whitespace between them are collected into a single `FILE_PATTERN` node).

- [ ] **Step 1: Write the tests**

```rust
#[test] fn lex_roundtrip_lengths() { // total length == input length
    let s = "MEMORY { FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K } /* ç */";
    assert_eq!(lex(s).iter().map(|t| u32::from(t.len)).sum::<u32>() as usize, s.len());
}
#[test] fn lex_kinds() {
    let k: Vec<_> = lex("a<<=0x10;").iter().map(|t| t.kind).collect();
    assert_eq!(k, [IDENT, SHL_EQ, NUMBER, SEMICOLON]);
}
#[test] fn lex_dot_ident() { assert_eq!(kinds(".text.*"), [IDENT, STAR]); }
#[test] fn lex_unterminated_comment() { assert_eq!(kinds("/* abc"), [COMMENT]); } // + error in Task 2
#[test] fn lex_unterminated_string() { assert_eq!(kinds("\"abc"), [STRING]); }
#[test] fn lex_garbage_is_error() { assert_eq!(kinds("@"), [ERROR]); }
#[test] fn lex_never_panics_on_utf8() { lex("é🙂\u{0}"); }
```

- [ ] **Step 2: `cargo test -p syntax` — FAIL with a compile error**
- [ ] **Step 3: Implement `lex` and `SyntaxKind`**
- [ ] **Step 4: `cargo test -p syntax` — PASS**
- [ ] **Step 5: Commit** `git commit -m "syntax: workspace scaffold and lexer"`

---

### Task 2: Parser infrastructure and top-level commands

**Files:**
- Create: `crates/syntax/src/{parser.rs,grammar/mod.rs}`, `crates/syntax/tests/parse.rs`
- Modify: `kind.rs` (node kinds), `lib.rs`

**Interfaces:**
- Consumes: `lex`, `SyntaxKind`.
- Produces:
  - `struct Parse { green: rowan::GreenNode, errors: Vec<SyntaxError> }`, `impl Parse { fn syntax_node(&self) -> SyntaxNode; fn errors(&self) -> &[SyntaxError] }`
  - `struct SyntaxError { message: String, range: TextRange }`
  - `fn parse(text: &str) -> Parse`
  - Node kinds: `SCRIPT, COMMAND, ARG_LIST, MEMORY_CMD, SECTIONS_CMD, PHDRS_CMD, VERSION_CMD, ASSIGNMENT, PROVIDE, ASSERT_CMD, INCLUDE_CMD, INSERT_CMD, REGION_ALIAS_CMD, ERROR_NODE, NAME`.
  - Test helper (`tests/parse.rs`): `fn debug_tree(text) -> String` (rowan `{:#?}` + error list), `expect_test::expect_file!` snapshots in `tests/snapshots/*.txt`.

Parser: rust-analyzer-style `Event` (Start/Finish/Token/Error) + `Marker`; trivia (WHITESPACE/COMMENT) is attached automatically in the builder. `p.at_kw("MEMORY")` looks at the IDENT text (case-sensitive, like GNU ld). Recovery: an unrecognized token is wrapped in `ERROR_NODE`; `{`/`}` balance is preserved; recovery set = top-level keywords + `}` + `;`. For an unclosed `/*` and `"`, an error is added on the token coming from the lexer.

In this task: `ENTRY, INCLUDE, INPUT, GROUP, AS_NEEDED, OUTPUT, SEARCH_DIR, STARTUP, OUTPUT_FORMAT, OUTPUT_ARCH, TARGET, REGION_ALIAS, EXTERN, FORCE_COMMON_ALLOCATION, INHIBIT_COMMON_ALLOCATION, FORCE_GROUP_ALLOCATION, INSERT AFTER|BEFORE, NOCROSSREFS, NOCROSSREFS_TO, LD_FEATURE, ASSERT` and top-level assignments (until Task 3 the expression part may accept a single token — Task 3 extends it).

- [ ] **Step 1: Tests** — snapshots: `entry.ld` (`ENTRY(Reset_Handler)`), `group.ld` (`GROUP(libc.a AS_NEEDED(libm.so))`), `region_alias.ld`, `insert.ld`; and:

```rust
#[test] fn lossless() { for s in SAMPLES { assert_eq!(parse(s).syntax_node().text().to_string(), *s); } }
#[test] fn garbage_recovers() {
    let p = parse("@@@ ENTRY(main)");
    assert_eq!(p.errors().len(), 1);
    assert!(debug_tree("@@@ ENTRY(main)").contains("COMMAND"));
}
#[test] fn unterminated_comment_reports_once() { assert_eq!(parse("ENTRY(a) /* x").errors().len(), 1); }
#[test] fn never_panics_fuzz() { for s in ["(", ")", "{", "}", "=", "SECTIONS {", "MEMORY { A :", "\u{0}"] { parse(s); } }
```

- [ ] **Step 2: FAIL** — `cargo test -p syntax`
- [ ] **Step 3: Implement the infrastructure and commands**
- [ ] **Step 4: PASS** — generate the snapshots with `UPDATE_EXPECT=1 cargo test -p syntax`, review them by hand, then `cargo test -p syntax`
- [ ] **Step 5: Commit** `syntax: parser infrastructure and top-level commands`

---

### Task 3: Expressions

**Files:** Create `crates/syntax/src/grammar/expr.rs`; Test `tests/parse.rs`, snapshots.

**Interfaces:**
- Produces: `fn expr(p: &mut Parser)` (inside grammar); nodes `BIN_EXPR, PREFIX_EXPR, TERNARY_EXPR, PAREN_EXPR, CALL_EXPR, NAME_REF, LITERAL, DOT_EXPR` (the `.` location counter is DOT_EXPR instead of NAME_REF).

Precedence (high to low, GNU ld = C): unary `- ! ~` ; `* / %` ; `+ -` ; `<< >>` ; `< <= > >=` ; `== !=` ; `&` ; `^` ; `|` ; `&&` ; `||` ; `?:` (right-associative). Pratt parsing. `CALL_EXPR`: `IDENT(` — arguments separated by commas; the argument of `CONSTANT(MAXPAGESIZE)` and `SIZEOF(.text)` is a NAME_REF (including an IDENT that starts with a dot).

- [ ] **Step 1: Tests** — snapshot `expr_precedence.ld`: `x = 1 + 2 * 3 << 1 == 14 ? a : b;`, `y = ALIGN(., 8) - ADDR(.text);`, `z = -~!1;`, `w = (a);`. Additionally:

```rust
#[test] fn binary_minus_in_expr() { assert!(debug_tree("a = b-c;").contains("BIN_EXPR")); }
#[test] fn missing_operand_recovers() { assert_eq!(parse("a = 1 + ;").errors().len(), 1); }
```

- [ ] **Step 2: FAIL** · **Step 3: Implement the Pratt parser; assignments (`=`, `+=` … `^=`, `HIDDEN`, `PROVIDE`, `PROVIDE_HIDDEN`) use this expression** · **Step 4: PASS** · **Step 5: Commit** `syntax: expressions`

---

### Task 4: MEMORY, PHDRS, VERSION

**Files:** Create `grammar/{memory.rs,phdrs.rs,version.rs}`; snapshots.

**Interfaces:**
- Produces nodes: `MEMORY_REGION` (children: `NAME`, `MEMORY_ATTRS`, `ORIGIN_SPEC`, `LENGTH_SPEC`), `PHDR` (`NAME`, type IDENT/NUMBER, optional `FILEHDR`, `PHDRS`, `AT(expr)`, `FLAGS(expr)`), `VERSION_NODE` (`NAME`?, `VERSION_SCOPE` (`global:`/`local:` + `VERSION_PATTERN`s, `extern "C++" {}`), dependency NAME_REF).

MEMORY: `name [(attrs)] : (ORIGIN|org|o) = expr , (LENGTH|len|l) = expr`; the comma is optional; attrs `[rwxailRWXAIL!]+`. The region name is an IDENT; `INCLUDE` is valid inside MEMORY as well.

- [ ] **Step 1: Tests** — snapshots: `memory_stm32.ld` (`FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K` + `RAM (xrw) : org = 0x20000000, len = 128K`), `phdrs.ld` (`headers PT_PHDR PHDRS ; text PT_LOAD FILEHDR PHDRS ; dyn PT_DYNAMIC FLAGS(6);`), `version.ld` (`VERS_1.1 { global: foo1; local: old*; }; VERS_2.0 { extern "C++" { ns::*; }; } VERS_1.1;`). Additionally: `#[test] fn memory_missing_length() { assert_eq!(parse("MEMORY { R : ORIGIN = 0 }").errors().len(), 1); }`
- [ ] **Step 2: FAIL** · **Step 3: Implement** · **Step 4: PASS** · **Step 5: Commit** `syntax: MEMORY, PHDRS, VERSION`

---

### Task 5: SECTIONS (full)

**Files:** Create `grammar/sections.rs`; snapshots.

**Interfaces:**
- Produces nodes: `OUTPUT_SECTION` (`NAME`, `SECTION_ADDR`, `SECTION_TYPE` (`NOLOAD|DSECT|COPY|INFO|OVERLAY|READONLY|TYPE=expr`), `AT_LMA`, `ALIGN_SPEC`, `ALIGN_WITH_INPUT`, `SUBALIGN_SPEC`, `SECTION_CONSTRAINT`, `SECTION_BODY`, `REGION_REF` (`>`), `LMA_REGION_REF` (`AT>`), `PHDR_REF` (`:`), `FILL_EXPR` (`=`)), `INPUT_SECTION` (`FILE_PATTERN`, `INPUT_SECTION_FLAGS`, `EXCLUDE_FILE`, `SECTION_PATTERN_LIST` (`SORT_BY_NAME|SORT_BY_ALIGNMENT|SORT_BY_INIT_PRIORITY|SORT_NONE|SORT|REVERSE` nested)), `KEEP`, `DATA_CMD` (`BYTE|SHORT|LONG|QUAD|SQUAD`), `FILL_CMD`, `CREATE_OBJECT_SYMBOLS`, `CONSTRUCTORS`, `OVERLAY_CMD` (+ `OVERLAY_SECTION`), `COMMON`.

The output section name: IDENT, `/DISCARD/` (SLASH IDENT SLASH adjacent), or a quoted STRING. `FILE_PATTERN` / `SECTION_PATTERN`: joining adjacent tokens — `IDENT|STAR|QUESTION|MINUS|L_BRACK..R_BRACK|COLON(archive:member)|NUMBER` tokens are collected into a single node when there is no trivia between them. Telling an expression apart from a file pattern in a section body: `IDENT` followed by `=`/`+=` etc. → assignment; `IDENT(` and the IDENT is a known command → command; otherwise an input section.

- [ ] **Step 1: Tests** — snapshots: `sections_cortexm.ld` (`.isr_vector`, `.text` with `KEEP(*(.isr_vector))`, `*(.text*)`, `. = ALIGN(4); _etext = .;`, `.data : AT(_sidata) { ... } >RAM AT> FLASH`, `.bss (NOLOAD) : { *(COMMON) } >RAM`, `/DISCARD/ : { libc.a ( * ) }`), `sections_sort.ld` (`*(SORT_BY_NAME(SORT_BY_ALIGNMENT(.text.*)))`, `*(EXCLUDE_FILE(*crtend.o *otherfile.o) .ctors)`), `overlay.ld` (the OVERLAY example from the GNU ld manual), `phdr_fill.ld` (`.text : { *(.text) } :text =0x90909090`). Additionally:

```rust
#[test] fn file_pattern_with_dash() { assert!(debug_tree("SECTIONS { .t : { foo-bar.o(.text) } }").contains("FILE_PATTERN")); }
#[test] fn archive_member() { assert!(!debug_tree("SECTIONS { .t : { libc.a:printf.o(.text) } }").contains("ERROR")); }
#[test] fn unclosed_body_recovers() {
    let p = parse("SECTIONS { .text : { *(.text\n .data : { } }");
    assert!(!p.errors().is_empty());
    assert!(debug_tree("SECTIONS { .text : { *(.text\n .data : { } }").contains("OUTPUT_SECTION"));
}
```

- [ ] **Step 2: FAIL** · **Step 3: Implement** · **Step 4: PASS** · **Step 5: Commit** `syntax: SECTIONS`

---

### Task 6: Typed AST + real-world corpus

**Files:** Create `crates/syntax/src/ast.rs`, `crates/syntax/tests/corpus.rs`, `crates/syntax/tests/corpus/{stm32f4.ld, zephyr_like.ld, linux_vmlinux_like.lds, gnu_ld_default_x86_64.x, riscv_baremetal.ld, avr.x, cortex_m_rt_link.x, cortex_m_memory.x, riscv_rt_link.x}`; Modify `crates/syntax/src/grammar/expr.rs` (ASSERT as an expression)

**Additional requirements (embedded Rust):**
- `ASSERT(expr, "msg")` is also valid in expression position (`. = ASSERT(…);`, `x = ASSERT(…);`) → `CALL_EXPR` (arguments: expression + LITERAL). Linux vmlinux.lds and cortex-m-rt use this.
- `cortex_m_rt_link.x`, `riscv_rt_link.x`: imitate the `link.x` structure of cortex-m-rt / riscv-rt (vector table, `KEEP(*(.vector_table.reset_vector))`, `*(.text .text.*)`, `PROVIDE(Handler = DefaultHandler)` lists, `EXTERN(__EXCEPTIONS)`, `INCLUDE memory.x`, `INCLUDE device.x`, `. = ASSERT(…)` and top-level `ASSERT`s, `.uninit (NOLOAD) : ALIGN(4)`, `INSERT AFTER`). The structure is verified during implementation by looking at the crate sources (github.com/rust-embedded/cortex-m, rust-embedded/riscv — anonymous git read works); the text is not copied verbatim. `cortex_m_memory.x`: a typical user `memory.x` (MEMORY + assignments such as `_stack_start`).

**Interfaces:**
- Produces (`ast` module): `trait AstNode { fn cast(SyntaxNode) -> Option<Self>; fn syntax(&self) -> &SyntaxNode; }`; types: `Script, MemoryRegion, OutputSection, Overlay, Phdr, VersionNode, Assignment, Provide, IncludeCmd, RegionAlias, RegionRef, LmaRegionRef, PhdrRef, CallExpr, NameRef, Name, Literal, Expr (enum)`. Accessors: `Script::items()`, `MemoryRegion::{name(), attrs(), origin() -> Option<Expr>, length() -> Option<Expr>}`, `OutputSection::{name(), region() , lma_region(), phdrs(), body()}`, `Assignment::{target() -> Option<NameRef>, op() -> Option<SyntaxToken>, value() -> Option<Expr>, is_provide(), is_hidden()}`, `CallExpr::{func_name() -> String, args()}`, `IncludeCmd::path() -> Option<String>`, `Name::text()`, `NameRef::text()`.

The corpus files are written by hand and imitate the typical structures of real scripts (not verbatim copies, because of copyright), each 40–200 lines, touching the whole language scope.

- [ ] **Step 1: Tests**

```rust
#[test] fn corpus_has_no_errors() { for f in corpus_files() { assert!(parse(&read(f)).errors().is_empty(), "{f}: {:?}", ...); } }
#[test] fn ast_memory_region() {
    let s = Script::cast(parse("MEMORY { RAM (xrw) : ORIGIN = 0x20000000, LENGTH = 128K }").syntax_node()).unwrap();
    let r = s.memory_regions().next().unwrap();
    assert_eq!(r.name().unwrap().text(), "RAM");
    assert_eq!(r.attrs().as_deref(), Some("xrw"));
}
#[test] fn ast_output_section_regions() { /* `.data : {} >RAM AT> FLASH` → region()=="RAM", lma_region()=="FLASH" */ }
#[test] fn assert_as_expression() { /* `SECTIONS { . = ASSERT(. <= 0x1000, "too big"); }` and `x = ASSERT(1, "m");` → no error, CALL_EXPR */ }
#[test] fn glob_section_patterns() { /* `*(.text .text.*)`, `*(.rodata .rodata.*)`, `KEEP(*(.init_array.*))`, `*(.text.[ab]*)` → no error; SECTION_PATTERN texts ".text", ".text.*" … */ }
```

- [ ] **Step 2: FAIL** · **Step 3: Implement the AST; if the corpus produces an error, fix the grammar** · **Step 4: PASS** · **Step 5: Commit** `syntax: typed AST and corpus`

---

### Task 7: Analysis — workspace, INCLUDE graph, semantic model

**Files:** Create `crates/analysis/{Cargo.toml, src/lib.rs, src/workspace.rs, src/model.rs, src/test_utils.rs}`; Test `src/tests/model.rs`

**Interfaces:**
- Consumes: `syntax::{parse, Parse, ast::*}`.
- Produces:
  - `#[derive(Copy, Clone, Eq, Hash, PartialEq, Debug)] struct FileId(u32)`; `struct FileRange { file: FileId, range: TextRange }`.
  - `struct Analysis` (`Default`) — `fn set_file(&mut self, path: PathBuf, text: String) -> FileId` (same path → same id), `fn remove_file(&mut self, FileId)`, `fn file_path(&self, FileId) -> &Path`, `fn file_text(&self, FileId) -> &str`, `fn parse(&self, FileId) -> &Parse`, `fn file_for_path(&self, &Path) -> Option<FileId>`.
  - `INCLUDE` resolution: first the directory of the including file, then the `SEARCH_DIR`s in that file and in the root file. A file that is not in memory is read from disk (`std::fs`); if that fails it is unresolved.
  - `fn include_closure(&self, FileId) -> Vec<FileId>` — the file itself + all files that include it / that it includes (bidirectional, cycle-safe with a visited set).
  - `enum DefKind { Symbol, Region, Section, Phdr, VersionNode }`; `struct Def { kind, name: String, file: FileId, name_range: TextRange, full_range: TextRange }`; `struct Ref { kind, name: String, file: FileId, range: TextRange }`.
  - `fn model(&self, FileId) -> Arc<Model>` — a combined model over `include_closure`; `Model { defs: Vec<Def>, refs: Vec<Ref> }`, `fn defs_named(&self, kind, name) -> impl Iterator<&Def>`, `fn def_at / ref_at(file, offset) -> Option<..>`. Cache: when a file's text changes, the relevant closures are invalidated (simple: any `set_file` clears the whole cache — YAGNI).
  - Definition sources: assignment target / PROVIDE → Symbol; MEMORY region and the first argument of `REGION_ALIAS` → Region; output section → Section; PHDRS → Phdr. Uses: NAME_REF in an expression (`ORIGIN/LENGTH` argument → Region, `ADDR/SIZEOF/LOADADDR/ALIGNOF` argument → Section, `DEFINED` → Symbol, other → Symbol), `>R`/`AT>R` → Region, `:phdr` → Phdr, `ENTRY(x)` → Symbol.
  - `test_utils`: `fn fixture(text: &str) -> (Analysis, FileId, TextSize)` (`$0` cursor), multi-file `fn multi_fixture("//- /a.ld\n...\n//- /b.ld\n...")` — virtual paths `/fixture/a.ld`.

- [ ] **Step 1: Tests**

```rust
#[test] fn defs_collected() { /* MEMORY RAM + .data + _sdata = . + PROVIDE(end = .) → kinds: Region, Section, Symbol, Symbol */ }
#[test] fn refs_classified() { /* `x = ORIGIN(RAM) + SIZEOF(.data);` → Ref Region "RAM", Ref Section ".data" */ }
#[test] fn include_resolved_relative() { /* a.ld: INCLUDE b.ld ; b.ld: MEMORY{RAM...} → model(a) contains RAM */ }
#[test] fn include_cycle_terminates() {
    let (an, a) = multi_fixture("//- /a.ld\nINCLUDE b.ld\nx = 1;\n//- /b.ld\nINCLUDE a.ld\n");
    assert_eq!(an.model(a).defs_named(DefKind::Symbol, "x").count(), 1);
}
```

- [ ] **Step 2: FAIL** · **Step 3: Implement** · **Step 4: PASS** (`cargo test -p analysis`) · **Step 5: Commit** `analysis: workspace, include graph, semantic model`

---

### Task 8: Expression evaluator

**Files:** Create `crates/analysis/src/eval.rs`; Test `src/tests/eval.rs`

**Interfaces:**
- Produces: `fn parse_number(text: &str) -> Option<u64>`; `fn eval(analysis: &Analysis, file: FileId, expr: &ast::Expr) -> Option<u64>`; `fn region_bounds(analysis, file, name) -> Option<(u64 /*origin*/, u64 /*length*/)>`.

Number rules: `0x`/`0X` hexadecimal; a leading `0` octal; suffix `h|H` hexadecimal, `o|O` octal, `b|B` binary, `d|D` decimal (if there is no prefix); then `K` ×1024, `M` ×1024². Evaluable: constants, arithmetic/logical operators (C meaning, `checked_*`; overflow/division by zero → `None`), `ORIGIN`, `LENGTH`, `MIN`, `MAX`, `LOG2CEIL`, `ALIGN(x, a)` (2 arguments), `DEFINED` → `None` (unknown), symbols whose value is constant (recursion depth 32, cycle → `None`). `.`, `ADDR`, `SIZEOF` etc. → `None`.

- [ ] **Step 1: Tests**

```rust
#[test] fn numbers() {
    assert_eq!(parse_number("0x10"), Some(16)); assert_eq!(parse_number("010"), Some(8));
    assert_eq!(parse_number("1Fh"), Some(31)); assert_eq!(parse_number("101b"), Some(5));
    assert_eq!(parse_number("512K"), Some(524288)); assert_eq!(parse_number("2M"), Some(2097152));
    assert_eq!(parse_number("0x"), None);
}
#[test] fn origin_plus_length() { /* RAM ORIGIN 0x20000000 LENGTH 128K; `ORIGIN(RAM)+LENGTH(RAM)` → 0x20020000 */ }
#[test] fn overflow_is_none() { /* ORIGIN=0xFFFFFFFFFFFFFFFF LENGTH=1 → None */ }
#[test] fn div_by_zero_is_none() {}
#[test] fn symbol_cycle_is_none() { /* a = b; b = a; eval(a) → None */ }
#[test] fn ternary_and_compare() { /* (2 > 1) ? 10 : 20 → 10 */ }
```

- [ ] **Step 2: FAIL** · **Step 3: Implement** · **Step 4: PASS** · **Step 5: Commit** `analysis: expression evaluator`

---

### Task 9: Documentation table + diagnostics

**Files:** Create `src/docs.rs`, `src/diagnostics.rs`; Test `src/tests/diagnostics.rs`

**Interfaces:**
- Produces:
  - `docs.rs`: `struct KeywordDoc { name: &'static str, kind: DocKind /*Command|Function|SectionKeyword|MemoryAttr*/, signature: &'static str, min_args: u8, max_args: u8, doc: &'static str }`; `fn lookup(name: &str) -> Option<&'static KeywordDoc>`; `fn all() -> &'static [KeywordDoc]`. All commands and functions from the design are in the list; the documentation text is 1–3 sentences in **English**, not Turkish (using the terminology of the GNU ld manual, so the user can use it in other editors too — the implementer's call).
  - `enum Severity { Error, Warning, Hint }`; `struct Diagnostic { range: TextRange, severity, code: &'static str, message: String }`; `fn diagnostics(an: &Analysis, file: FileId) -> Vec<Diagnostic>` (only ranges inside `file`).

Codes and severity: `syntax` (Error), `undefined-region` (Error; Warning if there is an unresolved INCLUDE in the file's `include_closure`), `undefined-phdr` (same rule), `overlapping-regions` (Warning, only if both regions can be fully evaluated), `duplicate-region` (Error), `duplicate-section` (Warning), `include-not-found` (Warning — the file may come from the `-L` path or from Rust `OUT_DIR`), `undefined-symbol` (Warning; no warning for `.`, `ENTRY`, `EXTERN`, inside `DEFINED(x)`, `PROVIDE` targets, `TYPE = SHT_*` and those in the `known_symbols` list), `unknown-function` (Error: `IDENT(` in an expression and no `docs::lookup`), `arg-count` (Error), `invalid-number` (Error).

`src/known_symbols.rs`: `struct KnownSymbol { name: &'static str, source: &'static str /* "cortex-m-rt" | "riscv-rt" */, doc: &'static str }`; `fn lookup_known(name: &str) -> Option<&'static KnownSymbol>`. Content: the symbols that cortex-m-rt and riscv-rt define in their Rust code and that the linker script uses (e.g. `Reset`, `DefaultHandler_`, `__pre_init`, `__EXCEPTIONS`, `__INTERRUPTS`, `__RESET_VECTOR`, exception handler names; in riscv-rt `_start`, `_start_trap`, `_mp_hook`, `_setup_interrupts`, etc.) — the list is extracted from the crate sources during implementation (`#[no_mangle]` / `#[export_name]`, `extern "C"` definitions), not written from guesses. The hover of Task 11 shows `source` + `doc` for these symbols.

- [ ] **Step 1: Tests** — one positive and one negative test for each code; additionally:

```rust
#[test] fn valid_corpus_has_no_errors() { /* syntax corpus files → number of Severity::Error is 0 */ }
#[test] fn undefined_region() { assert_codes("MEMORY{RAM:o=0,l=1K} SECTIONS{.d:{} >FLSH}", &["undefined-region"]); }
#[test] fn region_alias_counts() { assert_codes("MEMORY{RAM:o=0,l=1K} REGION_ALIAS(\"R\", RAM) SECTIONS{.d:{}>R}", &[]); }
#[test] fn overlap() { assert_codes("MEMORY{A:o=0,l=0x100 B:o=0x80,l=0x100}", &["overlapping-regions"]); }
#[test] fn touching_not_overlap() { assert_codes("MEMORY{A:o=0,l=0x100 B:o=0x100,l=0x100}", &[]); }
#[test] fn undefined_symbol_is_warning() {}
#[test] fn region_from_include() { /* the region is in the INCLUDEd file → no error */ }
#[test] fn include_not_found_is_warning() {}
#[test] fn unresolved_include_downgrades_undefined_region() { /* `INCLUDE memory.x` (missing) + `>FLASH` → undefined-region is a Warning, not an Error */ }
#[test] fn cortex_m_rt_symbols_not_warned() { /* `PROVIDE(NonMaskableInt = DefaultHandler); EXTERN(__EXCEPTIONS); ENTRY(Reset);` + `x = __pre_init;` → no undefined-symbol */ }
#[test] fn rust_corpus_no_errors() { /* cortex_m_rt_link.x with cortex_m_memory.x in the same directory under the name `memory.x` → no Severity::Error; device.x missing → only a Warning */ }
```

- [ ] **Step 2: FAIL** · **Step 3: Implement** · **Step 4: PASS** · **Step 5: Commit** `analysis: keyword docs and diagnostics`

---

### Task 10: Completion + signature help

**Files:** Create `src/completion.rs`, `src/signature.rs`; Tests `src/tests/{completion.rs,signature.rs}`

**Interfaces:**
- Produces:
  - `enum CompletionKind { Keyword, Function, Region, Section, Symbol, Phdr, Snippet }`; `struct CompletionItem { label: String, kind, detail: Option<String>, insert_snippet: Option<String> }`; `fn completions(an, file, offset: TextSize) -> Vec<CompletionItem>`.
  - `struct SignatureHelp { label: String, params: Vec<TextRange /*within the label*/>, active_param: u32, doc: String }`; `fn signature_help(an, file, offset) -> Option<SignatureHelp>`.

Context detection: the token before the cursor and the ancestor nodes are examined (including CST error nodes). Contexts: top level → command keywords + `MEMORY`/`SECTIONS` snippets; after `>` or `AT>` → regions; `:` after an output section → phdrs; `ORIGIN(`/`LENGTH(` → regions; `ADDR(`/`SIZEOF(`/`LOADADDR(`/`ALIGNOF(` → sections; other expressions → functions + symbols + `.`; section body → `KEEP`, `SORT*`, `EXCLUDE_FILE`, `BYTE…`, `FILL`, a `*(...)` snippet; section attribute `(` → `NOLOAD, COPY, INFO, OVERLAY, READONLY`.

- [ ] **Step 1: Tests**

```rust
#[test] fn regions_after_gt() { assert_labels("MEMORY{RAM:o=0,l=1 FLASH:o=0,l=1} SECTIONS{.d:{} >$0}", &["FLASH","RAM"]); }
#[test] fn regions_after_at_gt_incomplete() { assert_labels("MEMORY{RAM:o=0,l=1} SECTIONS{.d:{} AT>$0", &["RAM"]); }
#[test] fn sections_in_sizeof() { assert_contains("SECTIONS{.text:{} x = SIZEOF($0", ".text"); }
#[test] fn top_level_keywords() { assert_contains("$0", "SECTIONS"); assert_contains("$0", "ENTRY"); }
#[test] fn body_keywords() { assert_contains("SECTIONS{.t:{ $0 }}", "KEEP"); }
#[test] fn symbols_in_expr() { assert_contains("_estack = 1; SECTIONS{ x = $0 }", "_estack"); }
#[test] fn sig_help_align_second_param() { /* `x = ALIGN(., $0` → label "ALIGN(exp, align)", active_param 1 */ }
```

- [ ] **Step 2: FAIL** · **Step 3: Implement** · **Step 4: PASS** · **Step 5: Commit** `analysis: completion and signature help`

---

### Task 11: Hover + inlay hints

**Files:** Create `src/hover.rs`, `src/inlay.rs`; Tests

**Interfaces:**
- Produces: `struct HoverResult { range: TextRange, markdown: String }`; `fn hover(an, file, offset) -> Option<HoverResult>`; `struct InlayHint { offset: TextSize, label: String }`; `fn inlay_hints(an, file) -> Vec<InlayHint>`.

Hover: keyword/function → ```` ```ld\n<signature>\n``` ```` + doc. Symbol/region/section/phdr → the definition line in a code block + (if it can be evaluated) a line `= 0x20020000 (131200 bytes)`; for a region, `origin 0x… · length 128 KiB · end 0x…`. On an expression (assignment value) → the computed value. Size format: `N KiB`/`N MiB` if exactly divisible by 1024, otherwise bytes.
Inlay: at the end of the line of each MEMORY region, `→ end 0x20020000` (if it can be evaluated).

- [ ] **Step 1: Tests** — `hover_function_doc` (`ALIGN` → contains "ALIGN(align)"), `hover_region_shows_end` (contains `0x20020000` and `128 KiB`), `hover_symbol_value` (use of `_estack` in `_estack = ORIGIN(RAM)+LENGTH(RAM);` → `0x20020000`), `hover_unknown_none`, `inlay_region_end`.
- [ ] **Step 2: FAIL** · **Step 3: Implement** · **Step 4: PASS** · **Step 5: Commit** `analysis: hover and inlay hints`

---

### Task 12: Navigation — definition, references, rename, symbols

**Files:** Create `src/navigation.rs`, `src/symbols.rs`; Tests

**Interfaces:**
- Produces:
  - `fn goto_definition(an, file, offset) -> Vec<FileRange>` (on an INCLUDE path → the start of the target file)
  - `fn references(an, file, offset, include_declaration: bool) -> Vec<FileRange>`
  - `fn prepare_rename(an, file, offset) -> Option<TextRange>`; `fn rename(an, file, offset, new_name: &str) -> Result<Vec<(FileId, TextRange, String)>, String>` — `Err` on a keyword/function and on an invalid new name (if the `IDENT` lex is not a single token).
  - `enum SymbolKind { Region, Section, Symbol, Phdr, VersionNode, Block /*MEMORY, SECTIONS…*/ }`; `struct DocumentSymbol { name, kind, range, selection_range, children: Vec<DocumentSymbol> }`; `fn document_symbols(an, file) -> Vec<DocumentSymbol>` (MEMORY > regions; SECTIONS > output sections > symbol assignments inside them); `fn workspace_symbols(an, query: &str) -> Vec<(String, SymbolKind, FileRange)>` (substring, case-insensitive).

- [ ] **Step 1: Tests** — `goto_region_from_gt`, `goto_symbol_across_include`, `goto_include_path`, `references_region_all_kinds` (`>RAM`, `AT>RAM`, `ORIGIN(RAM)` all of them), `rename_region_across_files`, `rename_keyword_rejected`, `rename_invalid_name_rejected` (`"a b"`), `document_symbols_tree`, `outline_survives_unclosed_brace`, `workspace_symbols_query`.
- [ ] **Step 2: FAIL** · **Step 3: Implement** · **Step 4: PASS** · **Step 5: Commit** `analysis: navigation and symbols`

---

### Task 13: Folding, semantic tokens, formatter

**Files:** Create `src/folding.rs`, `src/semantic_tokens.rs`, `src/format.rs`; Tests

**Interfaces:**
- Produces:
  - `fn folding_ranges(an, file) -> Vec<TextRange>` — every `{…}` block (if multi-line) and multi-line comments.
  - `enum TokenType { Keyword, Function, Region, Section, Symbol, Number, String, Comment, Operator, Phdr }` (order = LSP legend order); `fn semantic_tokens(an, file) -> Vec<(TextRange, TokenType)>` (sorted, non-overlapping).
  - `fn format(an, file) -> Option<String>` — `None` if there is a syntax error (leaves it untouched).

Formatting rules: 4 spaces inside a block; `{` on the same line; every statement/command on its own line; a single space around binary operators and `=`; a single space after `,`, none before; no spaces inside parentheses; blank lines are reduced to at most 1; comments are preserved in place with their own indentation; trailing whitespace is removed; the file ends with a single `\n`.

- [ ] **Step 1: Tests** — `folding_sections_block`, `semantic_kinds` (`RAM` inside `>RAM` → Region, `ALIGN` → Function), `format_basic` (expect snapshot), `format_preserves_comments`, `format_idempotent` (on the corpus files `format(format(x)) == format(x)`), `format_semantics_preserved` (corpus: token sequence excluding trivia is equal), `format_refuses_on_error`.
- [ ] **Step 2: FAIL** · **Step 3: Implement** · **Step 4: PASS** · **Step 5: Commit** `analysis: folding, semantic tokens, formatter`

---

### Task 14: LSP server

**Files:** Create `crates/lsp/{Cargo.toml, src/main.rs, src/server.rs, src/line_index.rs, src/convert.rs}`, `crates/lsp/tests/smoke.rs`

**Interfaces:**
- Consumes: all `pub fn`s of the `analysis` crate (the tasks above).
- Produces: the `linkerscript-lsp` binary (stdio). The `--version` flag prints the version and exits.
  - `struct LineIndex` — `fn new(text) -> Self; fn position(&self, TextSize) -> lsp_types::Position /*UTF-16*/; fn offset(&self, Position) -> Option<TextSize>`.
  - `Backend { client, state: tokio::sync::RwLock<Analysis> }` + `impl LanguageServer`.

Capabilities: full text synchronization; `completion` (triggers `>`, `(`, `:`, `.`), `hover`, `signatureHelp` (`(`, `,`), `definition`, `references`, `rename` (+prepare), `documentSymbol`, `workspaceSymbol`, `foldingRange`, `semanticTokensProvider` (full), `documentFormatting`, `inlayHint`. On every `didOpen/didChange/didSave`, diagnostics are republished for all open files (INCLUDE effect). `didClose` → diagnostics are cleared. URI ↔ path via `Url::to_file_path`.

- [ ] **Step 1: Tests**

```rust
// line_index unit
#[test] fn utf16_after_non_ascii() { /* "/* ğ🙂 */\nRAM" → offset of 'R' ↔ Position{line:1, character:0}; '🙂' is 2 UTF-16 units */ }
// smoke.rs: start the binary with `env!("CARGO_BIN_EXE_linkerscript-lsp")`, write/read JSON-RPC frames
#[test] fn initialize_and_diagnostics() { /* initialize → capabilities.hover_provider present; didOpen ">FLSH" → "undefined-region" in publishDiagnostics */ }
#[test] fn completion_roundtrip() { /* didOpen + completion at `>|` → "RAM" label */ }
#[test] fn shutdown_exit() { /* shutdown → null result; exit → process ends with 0 */ }
```

- [ ] **Step 2: FAIL** · **Step 3: Implement** · **Step 4: PASS** (`cargo test --workspace`) · **Step 5: Commit** `lsp: tower-lsp server`

---

### Task 15: Zed extension + README

**Files:** Create `zed-extension/{extension.toml, Cargo.toml, src/lib.rs, languages/linkerscript/{config.toml, highlights.scm, brackets.scm, outline.scm, indents.scm}}`, `README.md`

**Interfaces:**
- Consumes: the `linkerscript-lsp` binary name.
- Produces: a Zed dev extension.

`extension.toml`: `id = "linkerscript-lsp"`, `name = "Linker Script (LSP)"`, `[grammars.linkerscript]` → the `tree-sitter-linkerscript` repository + a pinned commit (verified during implementation; if it is unreachable, ask the user), `[language_servers.linkerscript-lsp] languages = ["Linker Script"]`. `config.toml`: `name = "Linker Script"`, `grammar = "linkerscript"`, `path_suffixes = ["ld", "lds", "x"]`, `line_comments = []`, `block_comment = ["/* ", " */"]`, `brackets` `{}`/`()`/`[]`. `src/lib.rs`: `language_server_command` → `worktree.which("linkerscript-lsp")`, otherwise a descriptive error ("install it with `cargo install --path crates/lsp`"). The `.scm` queries are written with the node names of the chosen grammar; since semantic highlighting comes from the LSP, `highlights.scm` can stay at a basic level.

- [ ] **Step 1: Verification** — `rustup target add wasm32-wasip2` (or the target that `zed_extension_api` asks for) and `cargo build --target <target> --manifest-path zed-extension/Cargo.toml` succeeds.
- [ ] **Step 2: Grammar queries** — download the grammar and, with the `tree-sitter` CLI, run the `highlights.scm` query on the corpus files (`tree-sitter query`), no query errors.
- [ ] **Step 3: README** — installation: `cargo install --path crates/lsp`, in Zed *zed: install dev extension* → `zed-extension/`; feature list; short examples for other editors (Neovim `vim.lsp.config`, Helix `languages.toml`).
- [ ] **Step 4: Commit** `zed: extension and README`

---

### Task 16: Final verification

- [ ] `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` — all clean.
- [ ] `cargo install --path crates/lsp --root <scratch>` and run the binary on a corpus file with the smoke test: 0 errors in diagnostics.
- [ ] Commit `chore: final verification fixes` (if needed).

---

### Task 17: Measurement-based optimization

**Files:** Create `crates/analysis/benches/analysis.rs` (`criterion`, dev-dep), `crates/syntax/benches/parse.rs`, `crates/analysis/tests/perf_inputs.rs` (large input generator); Modify `Cargo.toml` (`[profile.release] lto = "fat", codegen-units = 1, strip = true`), `crates/analysis/src/{lib.rs,workspace.rs,model.rs}` and the hot spots the measurements reveal.

**Interfaces:**
- Consumes: the whole `analysis` API (unchanged — the optimization does not change externally visible behavior).
- Produces: `fn generate_large_script(lines: usize) -> String` (test/bench helper; MEMORY + hundreds of output sections + assignments + an INCLUDE chain).

Measurements (to be reported as a before/after table): (a) `parse` of 50 000 lines; (b) `diagnostics` of 50 000 lines; (c) a single-character edit in a typical file (stm32f4.ld, cortex_m_rt_link.x) → `set_file` + `diagnostics` + `completions`; (d) recomputation when one file changes in a 20-file INCLUDE chain. Target: (c) < 10 ms (release). Cache: `set_file` invalidates only the models of that file and of the files in its `include_closure`.

- [ ] **Step 1: Bench + input generator; take the baseline measurements** (`cargo bench -p analysis`, `cargo bench -p syntax`) — write them into the report.
- [ ] **Step 2: Test** — `cache_invalidation_scoped`: two independent files; change one → the other's `Arc<Model>` is the same pointer (`Arc::ptr_eq`). `edit_latency_budget` (only with `--release`, not `#[ignore]` but skipped in debug): scenario (c) < 10 ms.
- [ ] **Step 3: FAIL → narrow the cache scope → PASS.**
- [ ] **Step 4: Profile** (`cargo flamegraph`, or `perf` if unavailable) to find the 3 most expensive spots, a separate commit for each; after every commit the bench + `cargo test --workspace` are green.
- [ ] **Step 5: Release profile** — LTO/codegen-units/strip; binary size before/after.
- [ ] **Step 6: Commit** `perf: scoped cache invalidation, release profile, hot-path fixes`
