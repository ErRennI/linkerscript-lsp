/* GNU ld reads the segment name of `SEGMENT_START` as names in commands,
   so that `text,` is one name; it then wants a `,`: a syntax error. */
SECTIONS { .text : { *(.text) } }
x = SEGMENT_START(text, 0);
