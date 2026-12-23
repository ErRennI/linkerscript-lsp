/* Assignments with spaces around `=` before input section descriptions,
   ended by `;` or `,`. */
SECTIONS { .text : { x = .; *(.text) y = 1, z = 2; } }
