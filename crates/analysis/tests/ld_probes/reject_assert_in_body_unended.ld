/* In a section body GNU ld wants `;` or `,` after `ASSERT(...)`, as after
   an assignment: a syntax error. */
SECTIONS { .text : { *(.text) ASSERT(1, "m") } }
