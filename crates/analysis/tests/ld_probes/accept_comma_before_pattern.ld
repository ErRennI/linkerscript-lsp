/* expect: glued-comma */
/* GNU ld reads a comma written right before a name as part of it: `,.data`
   is one pattern, which matches no `.data` section, so `.data` is placed
   as an orphan, not in `.t`. */
SECTIONS
{
  .t : { *(.text ,.data) }
}
