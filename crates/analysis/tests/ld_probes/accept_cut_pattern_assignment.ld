/* A pattern that a comment would cut where commands are lexed, followed
   by an operator, is the target of an assignment for ld: these assign the
   symbols `lib-1/*.o`, `lib-2/*.o`, `2/*.o` and `lib-3/*.o`, and provide
   `lib-4/*.o`. */
SECTIONS {
  .a : { lib-1/*.o = 1; *(.a) }
  .b : { build/2/*.o(.text)
         lib-2/*.o = 3; }
  .c : { 2/*.o = 1; }
  .d : { lib-3/*.o
         = 1; }
  .text : { PROVIDE(lib-4/*.o = 1); *(.text) }
}
