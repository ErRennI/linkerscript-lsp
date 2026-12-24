/* GNU ld reads input section descriptions in its WILD state, where a
   slash and a star written right after a number or a minus go on with the
   file name pattern: these are three patterns, not the start of a comment.
   ld runs in this directory, and INPUT names inputs/empty.txt, an empty
   linker script next to the probe, as accept_input_hash.ld does. */
SECTIONS
{
    .text : { 2/*.o(.text) lib-1/*.o(.text) build/2/*.o(.text) *(.text) }
}
INPUT(inputs/empty.txt)
