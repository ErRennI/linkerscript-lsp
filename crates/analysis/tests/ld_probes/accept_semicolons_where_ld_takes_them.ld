/* Where GNU ld 2.42 takes a `;`: at the top level, at the end of an
   assignment in SECTIONS, and anywhere in a section body; a `,` after an
   output section in SECTIONS. */
ENTRY(_start); ;
SECTIONS
{
    x = 1; PROVIDE(y = 2); HIDDEN(z = 3),
    .text : { ; *(.text) ; ; } ,
    . = ALIGN(4);
}
;
