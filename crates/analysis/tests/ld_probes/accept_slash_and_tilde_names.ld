/* Where GNU ld 2.42 reads commands, a name starts with `/`, alone too,
   or with `~` and more of the name: these assign the symbols `/`, `/a/b`,
   `~x`, `/x+1` and `/p`, which the addresses below use. */
/ = 0x10000;
/a/b = 0x20000;
~x = 0x30000;
PROVIDE(/p = 0x50000);
SECTIONS {
    /x+1 = 0x40000;
    .text / : { *(.text) }
    .a "/a/b" : { LONG(0) }
    .b "~x" : { LONG(1) }
    .c "/x+1" : { LONG(2) }
    .d "/p" : { LONG(3) }
}
