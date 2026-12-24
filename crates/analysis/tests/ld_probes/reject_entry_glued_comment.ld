/* GNU ld reads the `/` of a comment written right after a name as part
   of the name, and then the rest of the comment: two names, where
   `ENTRY` takes one. */
ENTRY(_start/* entry */)
SECTIONS { .text : { *(.text) } }
