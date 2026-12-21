/* GNU ld reads section bodies in its WILD state, where the slash and
   star after a number or a minus go on with the pattern. Lexed as a
   command is, each of these patterns would open a comment, running on to
   the end of the next comment, before a colon or an equals sign, and the
   body would seem to end at the next output section. */
SECTIONS
{
    .a : { build/2/*.o(.text) *(.text) }
    .b : { *(.b) }
    .c /* c */ : { }
    .d : { lib-1/*.o(.text) }
    .e : { *(.e) }
    .f (NOLOAD) /* c */ : { }
    .g : { 2/*.o(.text) }
    .h : { y /* c */ = 1; }
    .i : { *-1/*.o(.text) }
    .j : { *(.j) }
    .k (NOLOAD) /* c */ : { }
    .l : { x-1/*c*/ = 1; *(.l) }
}
