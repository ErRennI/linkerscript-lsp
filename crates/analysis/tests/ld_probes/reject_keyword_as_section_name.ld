/* `AT` is a keyword of the SCRIPT state of GNU ld: after a section, as
   an assignment or as the name of another, a syntax error. */
SECTIONS { .text : { *(.text) } AT = 4; }
