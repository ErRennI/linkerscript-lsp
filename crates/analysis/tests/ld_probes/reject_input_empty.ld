/* `INPUT` takes at least one file: `INPUT()` is a syntax error. */
INPUT()
SECTIONS { .text : { *(.text) } }
