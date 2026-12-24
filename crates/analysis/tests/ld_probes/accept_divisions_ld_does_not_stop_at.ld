/* Divisions that GNU ld 2.42 does not stop at here: one in a branch of
   ?: never taken, one in a PROVIDE of a symbol never used, one by a page
   size divided by 0x1000 (0 only with -z max-page-size below 0x1000), and
   those in the AT and FLAGS of a segment, which ld works out without
   stopping at them. */
PHDRS { p PT_LOAD FLAGS(1 / ABSOLUTE(0)) AT(y / 0); }
x = 0 ? 1 / ABSOLUTE(0) : 1;
PROVIDE(z = 1 / ABSOLUTE(0));
w = 1 / (CONSTANT(MAXPAGESIZE) / 0x1000);
SECTIONS { .text : { *(.text) } :p }
