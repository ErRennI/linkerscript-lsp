/* `KEEP` alone is a keyword of the WILD state of GNU ld, no pattern: a
   syntax error. */
SECTIONS { .text : { *(.text KEEP) } }
