/* Right after a name, `/*` opens no comment where GNU ld 2.42 reads the
   first word of an output section's address: it reads the `/` on with
   the word, and the `*` after it as a product. `.text` goes at
   `x/` times 2, 0x4000, and `.data` at `x/` times 4; a `:` goes on
   with the word too, and `.c` goes at `x:/` times 2, 0x6000. */
"x/" = 0x2000;
"x:/" = 0x3000;
SECTIONS {
    .text x/* 2 : { *(.text) }
    .data x/*(4) : { *(.data) }
    .c x:/* 2 : { LONG(0) }
}
