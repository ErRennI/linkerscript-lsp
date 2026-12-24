/* GNU ld 2.42 stops with "can not PROVIDE assignment to location
   counter" at a PROVIDE of `.`, wherever it is. */
SECTIONS {
    .text : { *(.text) PROVIDE(. = . + 4); }
}
