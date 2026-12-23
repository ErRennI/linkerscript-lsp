/* GNU ld 2.42 reads the name of a segment as in commands, on through the
   slash of a comment written right after it: `text/`, and then a star, a
   syntax error. */
PHDRS { text/**/ PT_LOAD; }
SECTIONS { .t : { *(.text) } :text }
