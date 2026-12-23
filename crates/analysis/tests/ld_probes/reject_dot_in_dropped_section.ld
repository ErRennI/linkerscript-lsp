/* An ONLY_IF_RW section with no input section description is dropped
   whatever the inputs: GNU ld 2.42 stops with "invalid assignment to
   location counter" at the assignment to `.` in it. */
SECTIONS {
    .text : { *(.text) }
    .x : ONLY_IF_RW { . = . + 4; }
}
