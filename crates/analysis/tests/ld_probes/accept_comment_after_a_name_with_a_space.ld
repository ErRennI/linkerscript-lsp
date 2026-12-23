/* With a space before it, `/*` after a name starts a comment for GNU ld. */
SECTIONS { .text : { *(.text) } }
_end = .;
x = _end /* c */;
