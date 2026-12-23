/* GNU ld reads `/DISCARD/` as a name of its own in expressions too, so
   that it is a message of ASSERT. */
SECTIONS { .text : { *(.text) ASSERT(1, /DISCARD/); } }
ASSERT(1, /DISCARD/);
