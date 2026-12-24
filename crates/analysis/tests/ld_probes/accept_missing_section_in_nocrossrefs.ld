/* ld only checks the cross references between the sections there are. */
NOCROSSREFS(.text .nosuch)
NOCROSSREFS_TO(.nosuch .text)
SECTIONS
{
    .text : { *(.text) }
}
