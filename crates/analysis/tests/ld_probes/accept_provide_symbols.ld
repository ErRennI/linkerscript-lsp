/* PROVIDE and PROVIDE_HIDDEN of symbols at the location counter, and
   HIDDEN of `.`, which is an assignment to it for GNU ld 2.42. */
SECTIONS {
    .text : { *(.text) PROVIDE(here = .); PROVIDE_HIDDEN(there = .); HIDDEN(. = . + 4); }
}
