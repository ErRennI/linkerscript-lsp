/* expect: invalid-character */
/* A double quote that no other one follows starts no string: GNU ld
   skips it with "ignoring invalid character" and reads on, so that
   x = abc and the SECTIONS after it are read. */
abc = 0x1000;
x = "abc;
SECTIONS { .text : { *(.text) } .data : { *(.data) } }
