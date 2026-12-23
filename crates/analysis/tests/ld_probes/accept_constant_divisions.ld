/* Divisions that GNU ld does not work out as it reads the script, in a
   branch never taken, or whose divisor is not zero. */
SECTIONS { .text : { *(.text) } }
y = 1;
x = 1 ? 1 : y * 1 / 0;
z = 1 ? 1 : 1 / (0 ? y : 0) + 1 / ABSOLUTE(0) + 1 / ALIGN(0, 4) + 1 / DEFINED(w);
v = 1 / (1 << 64) + 1 / (-1 > 1) + 0x8000000000000000 / 1 + 7 % 2;
