/* In EXTERN, GNU ld 2.42 skips `[` and `]` with a warning ("ignoring
   invalid character"), and a name ends before them: a, b and c. */
EXTERN(a[b] a] [c)
SECTIONS { .text : { *(.text) } }
