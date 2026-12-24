/* expect: invalid-character */
/* A file name in an INPUT list does not start with a digit: GNU ld skips
   the 2 and looks for the file .o, which it does not find. ld runs in this
   directory, where inputs/empty.txt is an empty linker script. */
INPUT(inputs/empty.txt 2.o)
