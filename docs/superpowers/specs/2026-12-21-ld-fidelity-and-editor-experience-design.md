# linkerscript-lsp: ld fidelity and editor experience (phases 1 and 2)

Date: 2026-12-21

## Intent

The server already does everything the original design asked for
(`2026-12-19-linkerscript-lsp-design.md`). The maintainer is using it in Zed
now and plans to share it later. Before sharing, it should be trustworthy on
real scripts and comfortable to work with. This round has two phases, done in
order:

1. **ld fidelity:** read scripts the way GNU ld does. Close the remaining
   false errors, warn where ld silently does something other than what the
   text suggests, and report the errors we currently miss.
2. **Editor experience:** quick fixes, navigation from `INCLUDE` paths,
   highlighting where a name occurs, the remaining completion gaps, better
   recovery from half-typed lines, and formatter polish.

## Goals

### Phase 1: ld fidelity

1. **No false errors.** These cases still get an Error although ld 2.42 links
   them. They are listed in README "Known limitations".
   - `/*` after a number in a file name pattern, as in `2/*.o(.text)` and
     `lib-1/*.o(.text)`. ld reads one pattern there.
   - `#` inside `INPUT(...)`, `GROUP(...)` and `AS_NEEDED(...)`. ld does not
     treat `#` as a comment there; `INPUT(e.o #)` currently loses its `)`.
   - Nesting deeper than 256 levels, and `?:` chains of about 128 links
     (each link costs two levels). Measure where ld 2.42 itself gives up
     (the final review saw "memory exhausted" at about 10 000 parentheses)
     and accept everything below that. Analysis must not overflow its stack
     on the thread the server runs it on, in a debug build.

     **Designer's call (the maintainer can override):** `?:` links must stop costing depth
     levels. Chains become iterative, like `+` chains, so any chain length
     ld accepts parses. Unbounded parentheses accept at least 5 000 levels
     in a debug build. Past that a single "nesting too deep" Error stays,
     even where ld would accept a deeper input. This is the one allowed
     exception to the no-false-Error rule; the README states the limit.
2. **New Warnings where ld silently does something unexpected.** ld accepts
   each of these, so they are Warnings, and each message says what ld will
   do.
   - **Glued comma in a list:** `*(.text, .data)`. ld reads `.text,` as one
     pattern, so `.text` is never placed. This applies wherever ld lexes
     names with commas: input section lists, file lists, `EXCLUDE_FILE`, and
     the lists in `INPUT`/`GROUP` and `KEEP(...)`.
   - **Glued operator in an expression:** `x = y/2;` is the symbol `y/2` for
     ld, not a division. The same goes for names ld extends with `-`, `~` or
     `+` (verify each against ld). The model must follow ld here: treat
     `y/2` as one symbol name, so the usual undefined-symbol Warning applies
     and hover no longer shows a quotient. The warning adds that spaces
     around the operator make it a division.
   - **An assignment ld reads as a file name:** `_etext=.;` without spaces
     inside an output section body is an input file name for ld. Warn, and
     say that spaces make it an assignment.
   - **`DEFINED` polarity:** `!DEFINED(foo) ? foo : 0` uses `foo` exactly
     when it is undefined. Keep the undefined-symbol warning there; today
     any `DEFINED(foo)` silences it.
   - **A file included twice:** definitions in a file that is `INCLUDE`d
     twice count twice, as they do for ld. Duplicate definitions therefore
     get the usual duplicate warnings.
3. **Report the errors we miss (Errors only where ld rejects).**
   - Top-level and SECTIONS-level `x=1;` without spaces, which ld reads as
     one name and rejects.
   - `.text:` and `R1:` written without a space in contexts where ld rejects
     them.
   - Every new Error gets an "ld rejects" probe. Extend the ld-differential
     test so it checks both directions: ld accepts ⇒ we report no Error, and
     for the probes marked as rejected, ld rejects ⇒ we report an Error.
4. **Values match ld.** Expression evaluation follows ld's arithmetic: 64-bit
   wrapping, signed division and modulo, unsigned comparison and shifts.
   Then `-1 + 5` and `(0-1)/2` evaluate the way ld does instead of being
   unknown. Hover and inlay hints show these values. Verify against `nm`.

### Phase 2: editor experience

1. **Quick fixes (code actions).** Each one attaches to an existing
   diagnostic.
   - Undefined region, phdr, section or symbol: "Change to `<name>`" for the
     closest existing names of the same kind (at most 3, by edit distance,
     only when they are reasonably close).
   - Undefined region: "Add `<name>` to MEMORY". It inserts
     `<name> : ORIGIN = 0, LENGTH = 0` (as built: no `(rwx)`, which would pull
     unassigned input sections into the new region) into the MEMORY block of the
     file, or of the first file in the include closure that has one. If no
     such block exists, it creates one.
   - Glued comma (phase 1): "Remove the comma". (As built: "Insert a space
     after the comma" was dropped, because ld still reads `.a, .b` as the
     pattern `.a,`; and the fix removes every glued comma of the list.)
   - Glued operator (phase 1): "Add spaces around `/`" (or the operator in
     question).
   - Assignment read as a file name (phase 1): "Add spaces around `=`".
2. **Navigation from `INCLUDE`.** Go to definition on the file name of an
   `INCLUDE` (or `INCLUDE_OPTIONAL`, if supported) opens the resolved file.
   Zed supports this today. Also provide `textDocument/documentLink` for the
   resolved paths, for clients that use links.
3. **Highlight occurrences** (`textDocument/documentHighlight`). Highlight
   every occurrence in the current file of the name under the cursor:
   definitions as Write, uses as Read. The name rules (and the R21 scope
   logic, restricted to the current file) are the same as for references.
4. **Completion gaps.** Completion works in names that contain the
   characters ld allows in that context. Typing `>RAM-` offers `RAM-2`, and
   typing after `/` in a file pattern does not end the word early. The
   replaced range covers the whole name as ld reads it.
5. **Recovery from half-typed lines.** A half-typed tail such as `>`, `AT>`,
   `:`, `=` or `AT(` followed by a newline and the next output section gets
   one Error on that line. The next output section still parses: it shows
   in the outline, hover and goto work in it, and it gets no extra Errors.
   The same holds for an unclosed list before `name <addr> :`.
6. **Formatter polish.**
   - Comments with mixed line endings keep their own endings, and the
     output uses the file's dominant ending.
   - Items after an own-line comment that comes before `{` are indented
     under that `{`.

## Non-goals

- Distribution: prebuilt binaries, release CI, the Zed extension
  downloading the server, publishing to the Zed extension store, or moving
  the repository to SHA-1. These come later, and only if the maintainer
  asks.
- Command-line options and multi-`-T` setups (unchanged anti-goal of the
  original design).
- New editors or editor configs.
- Selection range, call hierarchy, rename of files.

## Anti-goals (a failure even if it works)

- Any Error on a script GNU ld 2.42 accepts, apart from the settled nesting
  limit above.
- A warning that fires on common, correct scripts. Run the whole corpus,
  binutils' ldscripts, the `ld --verbose` default and the Rust runtime
  scripts: none of the new warnings may fire there unless ld really
  misreads the text. Say so in the report for each warning.
- A quick fix that changes meaning in a way the title does not say, or that
  produces a script ld rejects.
- Formatter output that links differently or is not idempotent.
- Keystroke latency over the 10 ms budget (`edit_latency_budget`), or a
  measurable regression in the existing benches.

## Constraints

- Global constraints of the original design still hold:
  - uncertain checks are Warnings;
  - a lossless parser that never panics;
  - the formatter keeps comments and semantics, with 4-space indentation;
  - undefined symbols are only Warnings;
  - all repository text is in English;
  - MIT.
- GNU ld 2.42 is the oracle. Every behaviour change is probed with
  `ld -T probe.ld t.o`. Map files are compared where placement matters (for
  the comma warning), and values with `nm` (for eval).
- Each fixed case and each new diagnostic gets a regression test, seen
  failing before the change.
- Zed is the primary client. Prefer LSP features Zed supports; where it
  doesn't (document links), the feature must not get in its way.

## Approaches

The main choice is how to make the lexer follow ld's context-dependent name
rules (ld switches its lexer between SCRIPT, EXPRESSION and WILD states).

- **A. Keep the context-free lexer and extend the targeted heuristics.**
  Cheapest, but every new case is another heuristic. The `build/2/*.o`
  regression in the last round shows how easily these interact.
- **B. Parser-driven lexer modes (chosen).** The parser tells the lexer
  which ld state applies (pattern list, `INPUT`/`GROUP` arguments,
  expression), and the lexer re-lexes the upcoming text in that mode. This
  mirrors ld, so the remaining pattern and `#` cases fall out of one
  mechanism, and it removes the need for the path heuristic. It costs a
  change to the lexer/parser interface. The existing "glued tokens form one
  name" merging can stay where it already works.
- **C. A full ld-state-machine rewrite of the lexer.** The most faithful,
  but it rewrites working code and risks the formatter and CST invariants
  for little gain over B.

The maintainer handed over the how; B is the implementer's call. If B turns
out much larger than expected, fall back to A for the remaining cases and
say so in the report.

## Left to the builder

- Data structures, module layout and the exact lexer/parser interface for B.
- Exact diagnostic message wording, in the style of the existing messages.
- The distance threshold and tie-breaking for "did you mean".
- Whether the code actions are computed together with diagnostics or on
  request.
- How the ld-differential test marks "ld rejects" probes (for example a
  directory or a file-name prefix).

## Designer's calls on the builder's questions

These answer the questions a builder raised while reading this document. They
are the designer's calls, not the maintainer's, and the maintainer can
override any of them.

1. **ld availability.** Probes are checked in with their expected outcome in
   the file name: an `accept_` or `reject_` prefix (the existing probes are
   all accept). When `ld` is on PATH, the test first checks that ld agrees
   with the recorded outcome, and fails loudly if it does not. That catches
   a probe that is wrong for this ld version. It then checks our side:
   accept means no Error, reject means at least one Error. Without `ld`,
   the test still checks our side against the recorded outcome. Eval
   values verified with `nm` become ordinary unit tests with the values
   written in.
2. **Glued operators: ld's rule wins.**
   - In ld's EXPRESSION state, a symbol name starts with `[_a-zA-Z.\\$]` and
     continues with `[_a-zA-Z0-9/.\\$~]`. So only `/` and `~` glue into a
     name. `-` and `+` are always operators in expressions, so `.-start` and
     `a+b` stay as they are.
   - A correct script cannot contain a glued `name/2`: ld would read the
     symbol `name/2` and fail to link. So the warning cannot fire on a
     script that links correctly. The exception is a script that really
     defines a symbol with that name; then there is no warning, because the
     name is defined.
   - Re-check the rule with ld probes before relying on it.
3. **New Errors fire only in contexts where an ld probe confirms rejection.**
   Each new Error has a `reject_` probe for that exact context. If ld's
   behaviour depends on the surrounding tokens in a way the parser can't
   tell apart, the check is a Warning instead, worded "ld will likely read
   this as …".
4. **R21** is the original project's rule for which occurrences count as the
   same name for references and rename: a fixpoint over the definitions and
   same-kind, same-name references across the files linked by INCLUDE.
   Highlight uses the existing references implementation unchanged and
   keeps only the results in the current file.
5. **Nesting and stack.**
   - The builder may run analysis on a dedicated thread with a large stack
     (for example 256 MiB, which only reserves address space). The builder
     may also make passes iterative where that is simpler.
   - `?:` chains must be iterative, like `+` chains.
   - Every pass that recurses per nesting level must survive 5 000 levels
     of parentheses in a debug build on the thread it really runs on. Test
     that.
6. **"Add `<name>` to MEMORY" across files.**
   - The edit may target another file, using a WorkspaceEdit with that
     file's URI.
   - Offer it only when the target file resolved on disk or is open, is not
     `INCLUDE`d more than once, and is inside the workspace root when one
     is known.
   - If no file in the closure has a MEMORY block, insert a new
     `MEMORY { … }` block at the top of the current file, after any leading
     comments.
7. **A file included twice.**
   - Every feature keeps working per file, as today: references, rename,
     outline, "first file with MEMORY".
   - Only the diagnostics that depend on ld's read order see the second
     inclusion: duplicate regions (a Warning, as ld warns) and `REGION_ALIAS`
     redefinitions (an Error, as ld fails).
   - They are reported once, on the second `INCLUDE` statement, naming the
     file and what it duplicates. They are not repeated at the definitions.
8. **Line endings in formatter output.**
   - The whole output uses the file's dominant line ending, for code lines
     and the separators between items.
   - Comment text is kept verbatim, including its own line endings.
   - A tie goes to the first line ending in the file. A file with no line
     endings gets `\n`.
   - Idempotence is tested on files with mixed endings.
   - **As built:**
     - The dominant ending counts only the line breaks between tokens, not
       those inside comments or strings. Counting those cannot be
       idempotent: in `/*\r\n\r\n\r\n*/\n\n\n\n\nENTRY(a)\n`, the
       formatter keeps the comment's breaks but drops blank lines, which
       would flip the majority.
     - A tie goes to the first such break, and a file with none gets `\n`.
     - A lone `\r` is not a line ending.
