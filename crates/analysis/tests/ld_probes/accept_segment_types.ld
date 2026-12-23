/* The segment types GNU ld knows by name, quoted or in parentheses, and
   type expressions it works out as it reads the script. */
PHDRS
{
  a PT_LOAD; b PT_NULL; c PT_INTERP; d PT_NOTE; e PT_SHLIB; f PT_TLS;
  g PT_GNU_EH_FRAME; h PT_GNU_STACK; i PT_GNU_RELRO; j PT_GNU_PROPERTY;
  k "PT_NOTE"; k2 (PT_NOTE); m 0x6474e550; n 1 + 3; o2 (4); p 1 ? 4 : x;
  q MAX(4, 1); r ABSOLUTE(4); s DEFINED(x) + 4; t CONSTANT(MAXPAGESIZE) - 0x1000 + 4;
}
SECTIONS { .text : { *(.text) } :a }
