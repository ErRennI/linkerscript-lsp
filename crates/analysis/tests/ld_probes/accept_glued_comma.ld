/* expect: glued-comma */
/* GNU ld links this: it reads `.text,` as one pattern, which matches no
   section, so `.text` is left to the orphan rules and only `.data` is
   placed here. */
SECTIONS
{
    .foo : { *(.text, .data) }
}
