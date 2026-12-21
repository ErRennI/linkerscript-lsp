/* In INPUT and GROUP lists GNU ld reads no comment after a hash: it skips
   the hash (printing it) and reads the names after it as files. ld runs in
   this directory, so these name inputs/empty.txt, an empty linker script
   next to the probe. */
INPUT(inputs/empty.txt #)
GROUP(inputs/empty.txt # inputs/empty.txt)
INPUT(AS_NEEDED(inputs/empty.txt #) inputs/empty.txt#)
