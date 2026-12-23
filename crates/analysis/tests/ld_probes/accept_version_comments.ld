/* expect: invalid-character */
/* GNU ld's version script names have no `/`: `/*` opens a comment right
   after a name, and `/` alone is skipped with a warning. */
VERSION
{
  V0 { };
  V1/*c*/ { global: _start/*c*/; extern "C++" { ns::f/*c*/; }; local: *; } V0/*c*/;
  V2 { global: foo/; };
}
SECTIONS { .text : { *(.text) } .data : { *(.data) } }
