/* expect: constant-division */
/* GNU ld 2.42 evaluates `TYPE = expr` when the output section emits explicit
   data such as `LONG(0)`. */
SECTIONS {
    .text : { *(.text) }
    .a (TYPE = 1 / ABSOLUTE(0)) : { LONG(0) }
}
