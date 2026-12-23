/* A list of patterns left unclosed before an output section on its
   line: ld reads `.data` and `:` as patterns, then stops at the `{`. */
SECTIONS {
  .text : { *(.text .data : { *(.data) } }
}
