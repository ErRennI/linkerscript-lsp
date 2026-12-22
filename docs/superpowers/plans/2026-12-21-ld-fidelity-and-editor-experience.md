# ld Fidelity and Editor Experience Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make the server read scripts exactly as GNU ld does (no false errors, warnings where ld silently misreads text, errors where ld rejects), then add quick fixes, document links and highlights, completion and recovery fixes, and formatter polish.

**Architecture:** Phase 1 changes the lexer and parser in `crates/syntax` so that the parser selects the ld lexer state (expression, pattern list, `INPUT`/`GROUP` list) for the text it is about to read, and adds diagnostics and ld-faithful evaluation in `crates/analysis`. Phase 2 adds `code_actions`, `document_links` and `document_highlights` to `crates/analysis` and exposes them in `crates/lsp`. GNU ld 2.42 is the oracle throughout, through the two-direction ld-differential test.

**Tech Stack:** Rust (stable, edition 2021), rowan, tower-lsp-server 0.23, criterion, GNU ld 2.42 and `as`/`nm` for probes.

**Spec:** `docs/superpowers/specs/2026-12-21-ld-fidelity-and-editor-experience-design.md` (read it, including "Designer's calls"); original design: `docs/superpowers/specs/2026-12-19-linkerscript-lsp-design.md`.

## Global Constraints

- An Error only where GNU ld 2.42 rejects the script. The one exception is nesting deeper than 5 000 levels of parentheses.
- Uncertain checks are Warnings. Undefined symbols are only Warnings.
- The parser never panics and is lossless (`tree.text() == input`).
- The formatter keeps comments and semantics, uses 4-space indentation and is idempotent. Formatted output must link with ld exactly like the input.
- All repository text is in English: code comments, docs, Markdown, test names and messages, commit messages.
- Keystroke latency stays under 10 ms (`cargo test --release -p analysis --test perf edit_latency_budget`), with no measurable regression in `cargo bench`.
- Every behaviour change is probed with GNU ld 2.42, and every fixed case or new diagnostic gets a regression test that was seen failing first.
- None of the new warnings may fire on the repo corpus (`crates/syntax/tests/corpus`), the `ld --verbose` default script or the binutils ldscripts.
- Before each commit, `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all --check` must be clean.
- End every commit message with the session trailer lines.
- MIT.

## Review Focus

1. **Real, correct scripts start getting the new warnings.** Expected: silence. Test `new_warnings_silent_on_real_scripts` (Task 3, extended in Tasks 4–6).
2. **Lexer modes break losslessness or formatting while the user is typing in a pattern list** (for example `*(.te`, `KEEP(*(`, `INPUT(a.o`). Expected: no panic, `text() == input`, and one Error at the incomplete spot. Test `lexer_modes_survive_half_typed_lists` (Task 2).
3. **A quick fix that produces a script ld rejects, or leaves its diagnostic in place.** Expected: after the fix the targeted diagnostic is gone and no new Error appears. Test `every_quick_fix_resolves_its_diagnostic` (Task 10).
4. **CRLF files with the new ranges** (warnings, links, highlights, code-action edits). Expected: ranges and edits are correct in CRLF files. Test `crlf_ranges_for_new_features` (Task 11).
5. **Deep nesting on a platform with a small main-thread stack** (Windows has 1 MiB). Expected: no stack overflow, because analysis runs on a thread whose stack size the server sets. Test `deep_nesting_on_the_analysis_thread` (Task 8).

---

## Phase 1: ld fidelity

### Task 1: Two-direction ld-differential test

**Files:**
- Modify: `crates/analysis/tests/ld_differential.rs`
- Rename: every file in `crates/analysis/tests/ld_probes/` to `accept_<old name>`

**Interfaces:**
- Produces: the probe naming convention every later task uses. `accept_*.ld` means ld 2.42 links it and we report no Error. `reject_*.ld` means ld rejects it and we report at least one Error. An optional first line `/* expect: <code> */` means we report at least one diagnostic with that code, of any severity.

- [ ] **Step 1: Write the failing test.** Add probe `reject_missing_semicolon.ld` with the text `x = 1 y = 2;`. Split the test into these functions:
  - `ld_agrees_with_recorded_outcomes`: skipped with an eprintln when there is no GNU ld or `as`. For each probe, assert that ld's exit status matches the prefix, and list every mismatch.
  - `accepted_probes_have_no_errors`: always runs; no Error on `accept_*` probes.
  - `rejected_probes_have_errors`: always runs; at least one Error on `reject_*` probes.
  - `probes_report_their_expected_code`: always runs; checks the `/* expect: code */` header.
- [ ] **Step 2: Run** `cargo test -p analysis --test ld_differential`. Expected: FAIL, because the old probe names have no prefix.
- [ ] **Step 3: Rename the probes and implement the four tests.** Keep `assemble` and `gnu_ld_available`. Assert that a probe without a known prefix fails the test.
- [ ] **Step 4: Run** `cargo test -p analysis --test ld_differential`. Expected: 4 passed.
- [ ] **Step 5: Commit** `test: check ld probes in both directions`

### Task 2: Parser-driven lexer modes (pattern lists and `INPUT`/`GROUP` lists)

**Files:**
- Modify: `crates/syntax/src/lexer.rs`, `crates/syntax/src/parser.rs`, `crates/syntax/src/grammar/sections.rs`, `crates/syntax/src/grammar/mod.rs`, `crates/syntax/src/lib.rs`
- Test: `crates/syntax/tests/parse.rs`, lexer unit tests, `crates/analysis/tests/ld_probes/`
- Modify: `README.md` ("Known limitations")

**Interfaces:**
- Produces:
  - `pub(crate) enum LexMode { Script, Expression, Wild, FileList }` in `lexer.rs`.
  - `Parser::relex(&mut self, mode: LexMode)`: re-lexes the text from the current token onwards in `mode`.
  - `Parser::relex_until_close(&mut self, mode: LexMode)`: does the same up to and including the `)` that closes the list the parser is in. After that, lexing returns to the mode of the enclosing context.
  - The CST keeps the node kinds it has today. A pattern stays one NAME node; in Wild mode its text may contain `/*`, `-`, digits and `,` the way ld reads it.
- Approach B from the spec. The Wild rules come from ld's WILD state (file and section patterns). FileList rules come from ld's state for `INPUT`/`GROUP`/`AS_NEEDED`/`STARTUP`, where `#` is not a comment and `,` and whitespace separate names. The `run_is_path` heuristic in `Before` is removed once Wild mode covers its cases; keep its lexer tests passing, or move them to parse tests that assert the same tokens.

- [ ] **Step 1: Write the failing tests.**
  - `parse.rs::pattern_numbers_before_glob`: `SECTIONS { .text : { 2/*.o(.text) lib-1/*.o(.text) build/2/*.o(.text) } }` gives no errors. Its pattern NAME texts are `["2/*.o", "lib-1/*.o", "build/2/*.o"]`.
  - `parse.rs::input_list_hash_is_a_name`: `INPUT(e.o #)` and `GROUP(a.o # b.o)` give no errors, and the list keeps its `)`.
  - `parse.rs::lexer_modes_survive_half_typed_lists`: for every prefix of `SECTIONS { .t : { KEEP(*(.text .text.*)) lib-1/*.o(.data) } } INPUT(a.o # b.o)`, `parse(prefix).syntax_node().text() == prefix` and nothing panics.
  - Probes `accept_pattern_number_glob.ld` and `accept_input_hash.ld`. Both need an `INPUT` of a file that exists: create it next to the probe, or use the object file through a `SEARCH_DIR`. Note in the probe how it is linked.
- [ ] **Step 2: Run** `cargo test -p syntax` and `cargo test -p analysis --test ld_differential`. Expected: the new tests FAIL.
- [ ] **Step 3: Implement the lexer modes and call `relex`/`relex_until_close`** from the grammar at pattern lists (input section descriptions, `EXCLUDE_FILE`, `KEEP`, `SORT*`) and at `INPUT`/`GROUP`/`AS_NEEDED`/`STARTUP` argument lists.
- [ ] **Step 4: Run** `cargo test --workspace` and `cargo test --release -p analysis --test perf`. Expected: PASS, with `edit_latency_budget` under 10 ms.
- [ ] **Step 5: Fuzz and round-trip.**
  - Rerun `/tmp/claude-0/s/498039533135/scratchpad/frdiag` (the fuzzer `src/bin/fuzzall.rs`) against the repo. Expected: 0 panics, and the formatter invariants hold.
  - Run format-then-`ld` over the probes and the corpus. Expected: identical maps.
  - Record the numbers in the report.
- [ ] **Step 6: Update README "Known limitations".** Remove the `2/*.o` and `INPUT`/`GROUP` `#` entries.
- [ ] **Step 7: Commit** `syntax: lex pattern and file lists in ld's own lexer states`

### Task 3: Names in expressions follow ld (`y/2`, `a~b`) and the glued-operator warning

**Files:**
- Modify: `crates/syntax/src/lexer.rs` (Expression mode), `crates/syntax/src/grammar/expr.rs`, `crates/analysis/src/diagnostics.rs`
- Test: `crates/syntax/tests/parse.rs`, `crates/analysis/src/tests/diagnostics.rs`, `crates/analysis/src/tests/hover.rs`, `crates/analysis/src/tests/model.rs`, probes

**Interfaces:**
- Consumes: `LexMode::Expression` and `Parser::relex` (Task 2).
- Produces: diagnostic code `"glued-operator"` (Warning). Its range is the whole glued name. The diagnostic carries the operator character in its message as `` `/` ``; Task 10 reads the operator from the name text itself.
- The rule, from ld's EXPRESSION state: a name starts with `[_a-zA-Z.\\$]` and continues with `[_a-zA-Z0-9/.\\$~]`. So `y/2`, `./2` and `a~b` are each one name, while `-` and `+` stay operators. Confirm this with probes before relying on it: ld reports `undefined symbol 'y/2'`.
- The warning fires only when the glued name is undefined in the include closure and contains `/` or `~`. It replaces the plain undefined-symbol warning for that name.

- [ ] **Step 1: Write the failing tests.**
  - `parse.rs::expression_names_glue_slash_and_tilde`: in `x = y/2 + a~b - c-1;` the NAME_REF texts are `["y/2", "a~b", "c"]`.
  - `diagnostics.rs::glued_operator_warning`: `y = 8; x = y/2;` gives exactly one Warning, code `glued-operator`, on `y/2`; its message contains "one symbol name" and "spaces".
  - `hover.rs::glued_name_has_no_quotient`: hover on `x` in `y = 8; x = y/2;` shows no value.
  - `diagnostics.rs::new_warnings_silent_on_real_scripts`: across every corpus file and the `ld --verbose` default script, no diagnostic has the code `glued-operator`. Get the default script from `ld --verbose` when ld is available, and skip that part otherwise.
  - Probes: `reject_glued_slash.ld` (`y = 8; x = y/2;`, expect `glued-operator`) and `accept_spaced_slash.ld` (`y = 8; x = y / 2;`).
- [ ] **Step 2: Run** the new tests. Expected: FAIL.
- [ ] **Step 3: Implement Expression mode and the `glued-operator` diagnostic.**
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: PASS. Then update the README limitation about `x = y/2;`.
- [ ] **Step 5: Commit** `syntax, analysis: read glued names in expressions as ld does, and warn`

### Task 4: Glued comma warning

**Files:**
- Modify: `crates/analysis/src/diagnostics.rs` (and the lexer, if a Wild-mode token change is needed)
- Test: `crates/analysis/src/tests/diagnostics.rs`, probes

**Interfaces:**
- Consumes: Wild and FileList modes (Task 2). Under them a glued trailing comma is part of the pattern NAME text, as for ld.
- Produces: diagnostic code `"glued-comma"` (Warning). Its range is the pattern including the comma. The message says that ld reads `<pattern>,` as one pattern, which matches no `<pattern>` sections.
- First probe which contexts glue the comma, comparing ld map files with and without the comma: input section lists, file name patterns, `EXCLUDE_FILE`, `KEEP`, `INPUT`, `GROUP`. Warn only where the map shows that the comma changes placement. Record each context's result in the report.

- [ ] **Step 1: Write the failing tests.**
  - `diagnostics.rs::glued_comma_warning`: `SECTIONS { .foo : { *(.text, .data) } }` gives one Warning, code `glued-comma`, with range text `.text,`.
  - `glued_comma_spaced_is_silent`: `*(.text .data)` gives nothing.
  - Extend `new_warnings_silent_on_real_scripts` with the code `glued-comma`.
  - Probe `accept_glued_comma.ld` with header `/* expect: glued-comma */`.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: PASS. Remove the comma line from README "Known limitations".
- [ ] **Step 5: Commit** `analysis: warn when a comma glued to a pattern changes what ld places`

### Task 5: Glued `=` and `:` names (a warning where ld reads a file name, errors where ld rejects)

**Files:**
- Modify: `crates/syntax/src/grammar/{mod.rs,sections.rs,memory.rs}`, `crates/analysis/src/diagnostics.rs`
- Test: `crates/syntax/tests/parse.rs`, `crates/analysis/src/tests/diagnostics.rs`, probes

**Interfaces:**
- Produces:
  - Diagnostic code `"assignment-as-file"` (Warning) on `_etext=.;` and similar glued assignments inside an output section body, where ld reads an input file name. Its range covers the glued text up to the `;`.
  - New Errors (code `"syntax"`) for the glued forms that ld rejects. Each has its own `reject_` probe; candidates are `x=1;` at top level and in SECTIONS, `.text:` and `R1:`. Where ld's behaviour cannot be told apart by the parser, use a Warning instead (designer's call 3).

- [ ] **Step 1: Write the failing tests.**
  - `diagnostics.rs::assignment_read_as_file_name`: `SECTIONS { .t : { _etext=.; } }` gives a Warning with code `assignment-as-file`.
  - `parse.rs::glued_top_level_assignment_is_an_error`: `x=1;` has errors.
  - Add one `reject_` probe per glued form that ld rejects, and an `accept_` probe for each spaced form.
  - Extend `new_warnings_silent_on_real_scripts` with the code `assignment-as-file`.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: PASS.
- [ ] **Step 5: Commit** `syntax, analysis: report glued assignments as ld reads them`

### Task 6: `DEFINED` polarity and files included twice

**Files:**
- Modify: `crates/analysis/src/diagnostics.rs`, `crates/analysis/src/model.rs` (if the guard logic lives there), `crates/analysis/src/workspace.rs` (read-order walk)
- Test: `crates/analysis/src/tests/diagnostics.rs`, probes

**Interfaces:**
- Produces: diagnostic code `"included-twice"`. It is a Warning when the duplicated content only makes ld warn (duplicate regions), and an Error when ld fails (a `REGION_ALIAS` redefinition). It is reported once, on the second `INCLUDE` statement, and names the file and what it duplicates. Other features stay per file (designer's call 7).
- `DEFINED` guards: `DEFINED(foo) ? foo : 0` still silences the undefined-symbol warning for `foo`. `!DEFINED(foo) ? foo : 0` and `DEFINED(foo) ? 0 : foo` do not.

- [ ] **Step 1: Write the failing tests.**
  - `defined_negated_guard_still_warns`: `x = !DEFINED(foo) ? foo : 0;` gives an `undefined-symbol` Warning on `foo`.
  - `defined_else_branch_still_warns`: `x = DEFINED(foo) ? 0 : foo;` warns too.
  - `defined_guard_silences`: `x = DEFINED(foo) ? foo : 0;` stays silent.
  - `included_twice_duplicate_region`: a fixture with `a.ld` containing `INCLUDE m.ld` twice, and `m.ld` containing `MEMORY { R : o = 0, l = 1 }`, gives exactly one Warning with code `included-twice`, on the second INCLUDE.
  - `included_twice_alias_is_error`: the same, with `m.ld` containing `REGION_ALIAS("A", R)`, gives an Error.
  - Probes: `reject_included_twice_alias.ld` (with its included file in a probe subdirectory) and `accept_included_twice_region.ld`.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: PASS.
- [ ] **Step 5: Commit** `analysis: follow DEFINED polarity and report files included twice`

### Task 7: Evaluation follows ld arithmetic

**Files:**
- Modify: `crates/analysis/src/eval.rs`
- Test: `crates/analysis/src/tests/eval.rs`, `crates/analysis/src/tests/hover.rs`

**Interfaces:**
- `eval` keeps its signature. Values are 64-bit and wrap on `+ - * << ~` and unary `-`. `/` and `%` are signed (division or modulo by zero is still `None`). Comparisons and `>>` are unsigned. Hover and inlay show the wrapped value, as ld would assign it.

- [ ] **Step 1: Write the failing tests** `eval_wraps_like_ld`. Expected values, verified with `nm` on ld 2.42 output; write the values in:
  - `-1 + 5` = `4`
  - `(0-1)/2` = `0`
  - `0 - 1` = `0xffffffffffffffff`
  - `-7/2` = `-3` (as u64: `0xfffffffffffffffd`)
  - `-7 % 3` = `-1`
  - `1 << 64` = the value `nm` shows
  - `0xffffffffffffffff + 1` = `0`
- [ ] **Step 2: Run** `cargo test -p analysis eval_wraps_like_ld`. Expected: FAIL.
- [ ] **Step 3: Implement** with `wrapping_*` operations on `u64` and `i64` casts for `/` and `%`.
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: PASS. Update any existing test that asserted `None` for a wrapping case, citing the `nm` value.
- [ ] **Step 5: Commit** `analysis: evaluate expressions with ld's 64-bit arithmetic`

### Task 8: Nesting without a low cap

**Files:**
- Modify: `crates/syntax/src/grammar/expr.rs` (`?:` iterative), `crates/syntax/src/parser.rs` (`MAX_DEPTH`), `crates/lsp/src/main.rs` (analysis thread), and any analysis pass that recurses per nesting level
- Test: `crates/syntax/tests/parse.rs`, `crates/analysis/src/tests/deep.rs`, `crates/lsp/tests/smoke.rs`
- Modify: `README.md` ("Known limitations": the nesting line)

**Interfaces:**
- `MAX_DEPTH` becomes `5_000`.
- `?:` chains cost no depth per link.
- `pub const ANALYSIS_STACK_SIZE: usize = 256 * 1024 * 1024;` lives in `crates/analysis/src/lib.rs`. The server runs its tokio runtime on a thread built with `std::thread::Builder::new().stack_size(analysis::ANALYSIS_STACK_SIZE)`.

- [ ] **Step 1: Write the failing tests.**
  - `parse.rs::long_ternary_chain`: a 10 000-link `c ? 1 : c ? 1 : … : 0` chain gives no errors.
  - `deep.rs::five_thousand_parens`: 5 000 nested parentheses give no Error, and every analysis pass in `deep.rs` runs. Run it on a thread with `analysis::ANALYSIS_STACK_SIZE`.
  - `deep.rs::past_the_cap_is_one_error`: 5 001 levels give exactly one Error.
  - `smoke.rs::deep_nesting_on_the_analysis_thread`: the debug binary answers diagnostics, hover, semantic tokens and formatting for a 5 000-level file without crashing.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace` (debug). Expected: PASS. Update the README nesting line to say "deeper than 5 000 levels".
- [ ] **Step 5: Commit** `syntax, lsp: accept deep nesting on a large analysis stack`

---

## Phase 2: Editor experience

### Task 9: Code actions, with "did you mean" fixes

**Files:**
- Create: `crates/analysis/src/code_actions.rs`
- Modify: `crates/analysis/src/lib.rs`, `crates/lsp/src/server.rs`, `crates/lsp/src/convert.rs`
- Test: `crates/analysis/src/tests/code_actions.rs` (new; register it in `tests/mod.rs`), `crates/lsp/tests/smoke.rs`

**Interfaces:**
- Produces, in `analysis`:
  - `pub struct FileEdit { pub file: FileId, pub range: TextRange, pub new_text: String }`
  - `pub struct CodeAction { pub title: String, pub diagnostic_code: &'static str, pub diagnostic_range: TextRange, pub edits: Vec<FileEdit> }`
  - `pub fn code_actions(an: &Analysis, file: FileId, range: TextRange) -> Vec<CodeAction>`: the actions for diagnostics of `file` that overlap `range`.
- In `lsp`, `codeActionProvider` offers kind `quickfix`. Each action carries its `diagnostics` (matched by code and range) and a `WorkspaceEdit` with `changes` keyed by URI.
- "Change to `<name>`": for `undefined-region`, `undefined-phdr`, `undefined-symbol` and a section name in `ADDR`/`SIZEOF` etc. that matches no section. Offer at most 3 names of the same kind from the include closure, with Levenshtein distance ≤ max(1, len/3), ordered by distance and then name.

- [ ] **Step 1: Write the failing tests.**
  - `did_you_mean_region`: `MEMORY { RAM : o = 0, l = 1 } SECTIONS { .t : {} >RAN }` gives one action, titled "Change to `RAM`", whose edit replaces `RAN` with `RAM`.
  - `no_suggestion_when_far`: `>XYZQ` gives no "Change to" action.
  - `smoke.rs::code_action_round_trip`: a `textDocument/codeAction` request returns a `quickfix` with a `WorkspaceEdit`.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement** `code_actions.rs` and the LSP wiring.
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: PASS.
- [ ] **Step 5: Commit** `analysis, lsp: quick fixes for misspelled names`

### Task 10: The remaining quick fixes

**Files:**
- Modify: `crates/analysis/src/code_actions.rs`
- Test: `crates/analysis/src/tests/code_actions.rs`

**Interfaces:**
- Consumes: `CodeAction`, `FileEdit` and `code_actions` (Task 9). Diagnostic codes `glued-comma` (Task 4), `glued-operator` (Task 3) and `assignment-as-file` (Task 5).
- Produces these actions:
  - **"Add `<name>` to MEMORY"**, for `undefined-region`. It inserts the line `<name> : ORIGIN = 0, LENGTH = 0` (as built: no `(rwx)`, which would pull unassigned input sections into the region) at the end of the MEMORY body of this file, or of the first file in the include closure that has one, in the formatter's indentation. The target file must be resolved or open, must not be INCLUDEd twice, and must be inside the workspace root when one is known. When no file has a MEMORY block, a `MEMORY\n{\n    <line>\n}\n` block is inserted after any leading comments of this file.
  - **"Remove the comma"**, for `glued-comma`. (As built: "Insert a space after the comma" was dropped, because ld still reads `.a, .b` as the pattern `.a,`.)
  - **"Add spaces around `<op>`"**, for `glued-operator`.
  - **"Add spaces around `=`"**, for `assignment-as-file`.

- [ ] **Step 1: Write the failing tests.**
  - One test per action, asserting its exact edit.
  - `every_quick_fix_resolves_its_diagnostic`: for each fixture, apply each action's edits and re-run `diagnostics`. The diagnostic it targets is gone, no new Error appears, and the result passes `ld -T` when ld is available.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: PASS.
- [ ] **Step 5: Commit** `analysis: quick fixes for MEMORY regions, glued commas, operators and assignments`

### Task 11: Document links and highlights

**Files:**
- Modify: `crates/analysis/src/navigation.rs`, `crates/analysis/src/lib.rs`, `crates/lsp/src/server.rs`, `crates/lsp/src/convert.rs`
- Test: `crates/analysis/src/tests/navigation.rs`, `crates/lsp/tests/smoke.rs`

**Interfaces:**
- Produces:
  - `pub fn document_links(an: &Analysis, file: FileId) -> Vec<(TextRange, FileId)>`: the file name range of each resolved `INCLUDE`, with its target.
  - `pub fn document_highlights(an: &Analysis, file: FileId, offset: TextSize) -> Vec<(TextRange, bool)>`, where `bool` is `true` for a definition (Write) and `false` for a use (Read). Built on `references` (R21), keeping only the ranges in `file`.
- LSP: `documentLinkProvider` (no resolve) and `documentHighlightProvider`.
- Go to definition on an `INCLUDE` path already works (`include_target` in `navigation.rs`). Add a test if none exists.

- [ ] **Step 1: Write the failing tests.**
  - `links_for_resolved_includes`
  - `no_link_for_unresolved_include`
  - `highlight_def_and_uses`: in `RAM` defined in MEMORY and used twice, the ranges are 1 Write and 2 Read.
  - `goto_include_opens_file`, if missing.
  - `crlf_ranges_for_new_features`: the same fixtures with CRLF line endings give the same results. Also check the warnings from Tasks 3–5 and one code-action edit in a CRLF file.
  - `smoke.rs::document_link_and_highlight`.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: PASS.
- [ ] **Step 5: Commit** `analysis, lsp: document links for INCLUDE and highlights of names`

### Task 12: Completion in names with ld's characters

**Files:**
- Modify: `crates/analysis/src/completion.rs`, `crates/lsp/src/server.rs` (`item_range`)
- Test: `crates/analysis/src/tests/completion.rs`, `crates/lsp/tests/smoke.rs`

**Interfaces:**
- The completion context and the replaced range use the same name rules as the lexer mode at that point (Script, Expression or Wild, from Task 2).

- [ ] **Step 1: Write the failing tests.**
  - `completes_region_with_minus`: given `RAM-2` in MEMORY, typing `>RAM-` offers `RAM-2`, and the item's replaced range covers `RAM-`.
  - `completes_after_slash_in_pattern`: in `.t : { build/$0 }` the word is `build/`, and the item does not insert a second `build/`.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: PASS.
- [ ] **Step 5: Commit** `analysis: complete names as ld reads them`

### Task 13: Recovery from half-typed lines

**Files:**
- Modify: `crates/syntax/src/grammar/sections.rs`
- Test: `crates/syntax/tests/parse.rs`, `crates/analysis/src/tests/symbols.rs`

**Interfaces:**
- No API change. An output-section tail that stops at `>`, `AT>`, `:`, `=` or `AT(` followed by a newline does not swallow the next output section, and neither does an unclosed list before `name <addr> :`.
- Recovery rule: at a line break, a token sequence that starts an output section (a name, an optional address, then `:` and `{` on the same line) ends the current incomplete construct.

- [ ] **Step 1: Write the failing tests.**
  - `half_typed_tail_keeps_next_section`: for each tail in `[">", "AT>", ":", "=", "AT("]`, `SECTIONS { .a : { *(.a) } TAIL\n .b : { *(.b) } }` gives exactly one error, on the `.a` line, and `document_symbols` lists both `.a` and `.b`.
  - `unclosed_list_keeps_next_section`: `SECTIONS { .a : { *(.a\n .b 0x100 : { *(.b) } }` lists `.b`.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: PASS.
- [ ] **Step 5: Commit** `syntax: recover from half-typed section lines at the next section`

### Task 14: Formatter polish

**Files:**
- Modify: `crates/analysis/src/format.rs`
- Test: `crates/analysis/src/tests/format.rs`

**Interfaces:**
- No API change. Rules (designer's call 8):
  - The output uses the file's dominant line ending, with ties going to the first ending in the file and `\n` when there is none.
  - Comment text is kept verbatim.
  - Items after an own-line comment that comes before `{` are indented under that `{`.

- [ ] **Step 1: Write the failing tests.**
  - `format_uses_dominant_line_ending`: two CRLF lines and one LF line give all CRLF.
  - `format_keeps_comment_line_endings`
  - `format_mixed_endings_idempotent`
  - `format_indents_after_comment_before_brace`: `.t :\n/* c */\n{\n*(.t)\n}` puts `*(.t)` at the body's indentation.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace`, then format-then-`ld` over the probes and the corpus. Expected: identical maps.
- [ ] **Step 5: Commit** `analysis: format line endings and comments before braces`

### Task 15: Documentation and final verification

**Files:**
- Modify: `README.md`

- [ ] **Step 1: README.**
  - Features list: quick fixes, document links, highlights, and the new warnings, each in one line.
  - "Known limitations": leave only what is still true.
- [ ] **Step 2: Verify.**
  - `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` are clean.
  - `cargo test --release -p analysis --test perf` passes.
  - `cargo bench -p analysis -- --warm-up-time 1 --measurement-time 3` shows no regression over 10% against the numbers in the Task 17 report of the first plan (`cargo bench` medians: diagnostics on 50k lines 35 ms, keystroke on stm32f4.ld 151 µs, keystroke on cortex-m-rt link.x 198 µs).
  - Run diagnostics over every `/usr/lib/x86_64-linux-gnu/ldscripts/*` file and the `ld --verbose` default script, and list every new-code diagnostic. Expected: none.
  - Build the Zed extension for `wasm32-wasip2`.
- [ ] **Step 3: Commit** `docs: describe quick fixes, links, highlights and the new warnings`

## Phase 3: Optimization

### Task 16: Measurement-based optimization

Added at the user's request after Task 15, to run before the final review. The optimization must not change any externally visible behavior.

**Files:**
- Modify: `crates/analysis/benches/analysis.rs` and `crates/syntax/benches/parse.rs` (new benches), plus the hot spots the measurements reveal, in `crates/syntax` and `crates/analysis`, and `crates/lsp` only for server-side caching.
- Create: a test-only differential harness, if one is needed to prove that behavior is unchanged.

**Interfaces:** none. The `syntax`, `analysis` and `lsp` public APIs stay as they are.

**Goal:** win back the keystroke regression that Task 15 measured against a5ae478 (the base before this plan, on this machine):
- `edit/stm32f4` +20% wall clock, +24% instructions;
- `edit/cortex_m_rt_link` +33%, +20%;
- `unrelated_edit/stm32f4_and_50k_lines` +45%, +65%.

Bring each of the three back to within 10% of a5ae478, measured the same way, or explain with a profile why the rest is the cost of reading scripts as ld does. Then take the other wins the profile shows.

Task 15 attribution, from callgrind per commit:
- 2.74M of the 3.16M added instructions in `unrelated_edit` enter at 32c1125. `completions` appears to walk `token_at_offset` twice on a 50k-line file (`Cursor` and `Name::at`); this is unverified.
- About +12% on the two edits enters at 01a5976 (parser-driven lexer modes). The rest is spread over later commits.
- Run benches with `cargo bench -p analysis --bench analysis -- --warm-up-time 1 --measurement-time 3`. The lib test harness rejects criterion flags without `--bench`.

**Known candidates** (from the reviews of Tasks 8–15; measure them first, do not assume):
1. **The formatter is about 45% slower on large files since Task 14.** A 1.18 MB file goes from 52 ms to 80 ms. Suspects:
   - a `String` built per piece in `after_open_glob` (`format.rs` around 523–529);
   - the same in `kept` (around 653);
   - per-piece ancestor walks (around 194).
2. **A code action re-parses the file.** This costs about 82 ms per action on a 1.4 MB file.
3. **Quadratic cases:**
   - long `DEFINED(c) ? c : …` chains in evaluation;
   - rowan node-cache rehashing on deep parentheses;
   - parser lookahead on long `1+1+…+1` chains, about 0.25 s per 10 KB.
4. **Server:** recomputing diagnostics for an unchanged document version. Cache published diagnostics per document version.
5. Anything else the profile shows in diagnostics, keystroke edits, completion, hover, semantic tokens and formatting.

- [ ] **Step 1: Benches and baseline.**
  - Add criterion benches for:
    - formatting of a large file (about 1 MB, built from the binutils ldscripts or the existing generator);
    - code actions on a large file;
    - the pathological inputs above, each sized so that the base takes a measurable time: deep parentheses near the 5 000 limit, a long `?:` chain, a `DEFINED` chain and a long `+` chain.
  - Take the baseline at the Task 15 commit (3112edd) and at a5ae478 on this machine. Run base and head interleaved (base, head, base, head) to control drift, and record the medians of every bench in the report.
- [ ] **Step 2: Profile.**
  - Use `valgrind --tool=callgrind`, or `perf` if it is available, on each bench target.
  - Pick the most expensive spots by measured cost.
- [ ] **Step 3: One commit per optimization.** For each:
  - record before/after medians;
  - keep the change only if its target improves by at least 10%, or a quadratic case becomes linear, and no other bench regresses by more than 5%;
  - after every commit, `cargo test --workspace`, clippy (`-D warnings`) and `cargo fmt --all --check` are clean.
- [ ] **Step 4: Behavior is unchanged.** Compare base and head on:
  - the repo corpus, all ld probes, `ld --verbose`, every `/usr/lib/x86_64-linux-gnu/ldscripts/*` file and the Rust runtime fixtures;
  - at least 50 000 generated or mutated inputs.

  The output must be byte-identical for:
  - the CST;
  - diagnostics (code, severity, range and message);
  - formatter output;
  - code actions and their edits;
  - completion items;
  - hover text;
  - semantic tokens;
  - document symbols;
  - links and highlights.
- [ ] **Step 5: Verify.**
  - `cargo test --release -p analysis --test perf` passes.
  - A final interleaved bench table against the Task 15 base, plus the three headline benches against a5ae478, the base before this plan.
- [ ] **Step 6: README.** Update only text the measurements have made untrue.
- [ ] Commit messages start with `perf:`, one per optimization.
