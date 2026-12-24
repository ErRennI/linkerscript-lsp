/* Bare segment types that GNU ld 2.42 reads as numbers: it reads the type
   in its EXPRESSION state, where `ABh` is 0xab, `ffx` 0xff and `cafeh`
   0xcafe (readelf shows those types); `ab` and `AB` end in the base
   letter `b` and read as 0. */
PHDRS
{
  a ABh; b cafeh; c ffx; d DEADh; e ab; f AB FILEHDR; g ABh FLAGS(5);
}
SECTIONS { .text : { *(.text) } :a }
