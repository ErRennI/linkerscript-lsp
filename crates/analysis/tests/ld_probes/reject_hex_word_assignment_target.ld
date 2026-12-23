/* `$AB` is a number for GNU ld in commands: no assignment target, a
   syntax error. */
SECTIONS { .text : { *(.text) } }
$AB = 1;
