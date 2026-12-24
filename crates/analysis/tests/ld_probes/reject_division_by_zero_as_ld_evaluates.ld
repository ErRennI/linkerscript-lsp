/* GNU ld 2.42 does not work out ABSOLUTE(0) as it reads the script, but
   it is 0 where ld evaluates it, whatever the inputs: "/ by zero". */
x = 1 / ABSOLUTE(0);
SECTIONS { .text : { *(.text) } }
