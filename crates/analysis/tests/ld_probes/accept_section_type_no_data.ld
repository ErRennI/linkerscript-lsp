/* GNU ld 2.42 evaluates `TYPE = expr` only when the output section emits
   explicit data (`BYTE`/`SHORT`/`LONG`/`QUAD`/`SQUAD`/`ASCIZ`); sections
   with only input sections or assignments link without evaluating it. */
SECTIONS {
    .text : { *(.text) }
    .a (TYPE = 1 / ABSOLUTE(0)) : { *(.data) }
    .b (TYPE = CONSTANT(NOPE)) : { x = 1; }
}
