/* GNU ld 2.42 reads the name of a segment as it reads names in commands,
   on through `:`, `=` and `,` written right after it: `text:x` is one
   name, which the sections then use. */
PHDRS
{
    text:x PT_LOAD;
    data=x PT_LOAD;
    a,b PT_NULL;
}
SECTIONS
{
    .text : { *(.text) } :text:x
    .data : { *(.data) } :data=x
}
