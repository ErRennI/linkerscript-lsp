/* ASSERTs that GNU ld 2.42 passes: constant conditions other than 0, one
   in a branch of ?: that it never takes, one in a PROVIDE of a symbol
   that nothing uses, and conditions on the layout that hold. */
ASSERT(1, "constant")
x = 0 ? ASSERT(0, "never") : 1;
SECTIONS {
    .text : { *(.text) ASSERT(1 + 1, "in a section"); }
    PROVIDE(unused = ASSERT(0, "unused"));
    ASSERT(SIZEOF(.text) > 0, "the layout")
}
