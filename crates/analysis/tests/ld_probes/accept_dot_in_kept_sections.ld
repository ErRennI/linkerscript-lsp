/* Sections that GNU ld 2.42 keeps whatever the inputs, so that an
   assignment to `.` in them is fine: an ONLY_IF_RO one with no input
   section description, a SPECIAL one, one with no constraint. */
SECTIONS {
    .text : { *(.text) }
    .x1 : ONLY_IF_RO { . = . + 4; }
    .x2 : SPECIAL { . = . + 4; *(.none) }
    .x3 : { . = . + 4; *(.none) }
}
