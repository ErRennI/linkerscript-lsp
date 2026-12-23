/* Region aliases defined before their uses, of regions and aliases defined
   before them; ORIGIN and LENGTH are evaluated later. */
MEMORY { RAM : ORIGIN = 0, LENGTH = 1M }
x = ORIGIN(C) + LENGTH(C);
REGION_ALIAS("A", RAM);
REGION_ALIAS("B", A);
REGION_ALIAS("C", B);
SECTIONS { .text : { *(.text) } > B AT> A }
