/* GNU ld 2.42 reads no commands in a VERSION block: the words of commands
   are names of version nodes and symbols there. */
VERSION
{
    FLOAT { global: INSERT; MEMORY; local: *; };
    SECTIONS { global: FORCE_COMMON_ALLOCATION; } FLOAT;
    INCLUDE { local: *; };
}
SECTIONS { .text : { *(.text) } }
