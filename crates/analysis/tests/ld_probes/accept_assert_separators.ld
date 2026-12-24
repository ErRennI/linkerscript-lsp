/* After `ASSERT(...)` GNU ld takes `;` or `,` in a section body, and no
   separator elsewhere. */
ASSERT(1, "top")
SECTIONS
{
  ASSERT(1, "sections")
  .text : { *(.text) ASSERT(1, "body"); ASSERT(1, "comma"), }
}
