; Highlights for Linker Script (Zed).
; Adapted from tree-sitter-linkerscript by amaanq (MIT), with captures mapped
; to Zed's names. Semantic highlighting comes from the language server.

; Keywords

[
  "ENTRY"
  "SECTIONS"
  "AT"
  "OVERLAY"
  "NOCROSSREFS"
  "MEMORY"
  "PHDRS"
  "FILEHDR"
  "ASSERT"
] @keyword

; Variables

(symbol) @variable

(filename) @string.special

; Constants

((symbol) @constant
  (#match? @constant "^[A-Z_][A-Z0-9_]+$"))

; Functions

(call_expression
  function: (symbol) @function)

((call_expression
  function: (symbol) @function.builtin)
  (#any-of? @function.builtin
   "DEFINED" "ABSOLUTE" "ALIAS" "ADDR" "ALIGN" "ALIGNOF" "BASE" "BLOCK" "CHIP"
   "DATA_SEGMENT_ALIGN" "DATA_SEGMENT_END" "DATA_SEGMENT_RELRO_END" "END" "LENGTH"
   "LOADADDR" "LOG2CEIL" "MAX" "MIN" "NEXT" "ORIGIN" "SEGMENT_START" "SIZEOF"
   "BYTE" "FILL" "LONG" "SHORT" "QUAD" "SQUAD" "WORD"))

[
  "KEEP"
  "PROVIDE"
  "PROVIDE_HIDDEN"
] @function.builtin

; Types

(section_type "(" [ "NOLOAD" "DSECT" "COPY" "INFO" "OVERLAY" ] @type ")")

; Fields

[
  "ORIGIN" "org" "o"
  "LENGTH" "len" "l"
] @property

; Labels

(entry_command name: (symbol) @label)

(output_section name: (symbol) @label)

(memory_command name: (symbol) @label)

(phdrs_command name: (symbol) @label)

(region ">" (symbol) @label)

(lma_region ">" (symbol) @label)

(phdr ":" (symbol) @label)

([(symbol) (filename)] @label
  (#match? @label "^\\."))

[
  "/DISCARD/"
  "."
] @variable.special

; Operators

[
  "+"
  "-"
  "*"
  "/"
  "%"
  "||"
  "&&"
  "|"
  "&"
  "=="
  "!="
  ">"
  ">="
  "<="
  "<"
  "<<"
  ">>"
  "!"
  "~"
  "="
  "+="
  "-="
  "*="
  "/="
  "<<="
  ">>="
  "&="
  "|="
  "?"
] @operator

; Literals

(number) @number

(quoted_symbol) @string

(wildcard_pattern [ "*" "[" "]" ] @string.special)

(attributes) @string.special

; Punctuation

[ "{" "}" "(" ")" ] @punctuation.bracket

[
  ":"
  ";"
] @punctuation.delimiter

(region ">" @punctuation.special)
(lma_region ">" @punctuation.special)

; Comments

(comment) @comment
