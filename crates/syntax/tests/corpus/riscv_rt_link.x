/* # Developer notes

- Symbols that start with a double underscore (__) are considered "private"
- Symbols that start with a single underscore (_) are considered "semi-public"
- `PROVIDE` is used to provide default values that can be overridden by a user linker script
- Template placeholders of the original are shown here already substituted (4-byte alignment).
*/

/* Default abort entry point. If no abort symbol is provided, then abort maps to _default_abort. */
EXTERN(_default_abort);
PROVIDE(abort = _default_abort);

/* Trap for exceptions triggered during initialization. */
PROVIDE(_pre_init_trap = _default_abort);

/* Multi-processor hook function (for multi-core targets only). */
PROVIDE(_default_mp_hook = abort);
PROVIDE(_mp_hook = _default_mp_hook);

/* Default trap entry point. */
EXTERN(_default_start_trap);
PROVIDE(_start_trap = _default_start_trap);

/* Default main routine. */
PROVIDE(hal_main = main);

/* Default exception and interrupt handlers. */
PROVIDE(ExceptionHandler = abort);
PROVIDE(DefaultHandler = abort);
PROVIDE(_start_DefaultHandler_trap = _start_trap);

INCLUDE exceptions.x
INCLUDE interrupts.x
INCLUDE memory.x
INCLUDE device.x

PROVIDE(_stext = ORIGIN(REGION_TEXT));
PROVIDE(_stack_start = ORIGIN(REGION_STACK) + LENGTH(REGION_STACK));
PROVIDE(_max_hart_id = 0);
PROVIDE(_hart_stack_size = SIZEOF(.stack) / (_max_hart_id + 1));
PROVIDE(_heap_size = 0);

SECTIONS
{
  .text.dummy (NOLOAD) :
  {
    /* This section is intended to make _stext address work */
    . = ABSOLUTE(_stext);
  } > REGION_TEXT

  .text _stext :
  {
    __stext = .;

    /* Put reset handler first in .text section so it ends up as the entry */
    KEEP(*(.init));

    . = ALIGN(4);
    KEEP(*(.trap.vector));   /* for _trap_vector (vectored mode only) */
    KEEP(*(.trap.start));    /* for _start_trap routine */
    KEEP(*(.trap.start.*));  /* for _start_INTERRUPT_trap routines (vectored mode only) */
    KEEP(*(.trap.continue)); /* for _continue_trap routine (vectored mode only) */
    KEEP(*(.trap.rust));     /* for _start_trap_rust Rust function */
    KEEP(*(.trap .trap.*));  /* Other .trap symbols at the end */

    *(.text.abort);
    *(.text .text.*);

    . = ALIGN(4);
    __etext = .;
  } > REGION_TEXT

  .rodata : ALIGN(4)
  {
    . = ALIGN(4);
    __srodata = .;

    *(.srodata .srodata.*);
    *(.rodata .rodata.*);

    . = ALIGN(4);
    __erodata = .;
  } > REGION_RODATA

  .data : ALIGN(4)
  {
    . = ALIGN(4);
    __sdata = .;

    /* Must be called __global_pointer$ for linker relaxations to work. */
    PROVIDE(__global_pointer$ = . + 0x800);
    *(.sdata .sdata.* .sdata2 .sdata2.*);
    *(.data .data.*);

  } > REGION_DATA AT > REGION_RODATA

  . = ALIGN(4);
  __edata = .;

  /* LMA of .data */
  __sidata = LOADADDR(.data);

  .bss (NOLOAD) : ALIGN(4)
  {
    . = ALIGN(4);
    __sbss = .;

    *(.sbss .sbss.* .bss .bss.*);
  } > REGION_BSS

  . = ALIGN(4);
  __ebss = .;

  .uninit (NOLOAD) : ALIGN(4)
  {
    . = ALIGN(4);
    __suninit = .;
    *(.uninit .uninit.*);
    . = ALIGN(4);
    __euninit = .;
  } > REGION_BSS

  /* fictitious region that represents the memory available for the heap */
  .heap (NOLOAD) : ALIGN(4)
  {
    __sheap = .;
    . += _heap_size;
    . = ALIGN(4);
    __eheap = .;
  } > REGION_HEAP

  /* fictitious region that represents the memory available for the stack */
  .stack (NOLOAD) :
  {
    __estack = .;
    . = ABSOLUTE(_stack_start);
    __sstack = .;
  } > REGION_STACK

  /* fake output .got section */
  .got (INFO) :
  {
    KEEP(*(.got .got.*));
  }
}

ASSERT(ORIGIN(REGION_TEXT) % 4 == 0, "
ERROR(riscv-rt): the start of the REGION_TEXT must be 4-byte aligned");

ASSERT(ORIGIN(REGION_STACK) % 4 == 0, "
ERROR(riscv-rt): the start of the REGION_STACK must be 4-byte aligned");

ASSERT(_stext % 4 == 0, "
ERROR(riscv-rt): `_stext` must be 4-byte aligned");

ASSERT(__sdata % 4 == 0 && __edata % 4 == 0, "
BUG(riscv-rt): .data is not 4-byte aligned");

ASSERT(__sbss % 4 == 0 && __ebss % 4 == 0, "
BUG(riscv-rt): .bss is not 4-byte aligned");

ASSERT(_pre_init_trap % 4 == 0, "
BUG(riscv-rt): _pre_init_trap is not 4-byte aligned");

ASSERT(_stext + SIZEOF(.text) < ORIGIN(REGION_TEXT) + LENGTH(REGION_TEXT), "
ERROR(riscv-rt): The .text section must be placed inside the REGION_TEXT region.");

ASSERT(SIZEOF(.stack) >= (_max_hart_id + 1) * _hart_stack_size, "
ERROR(riscv-rt): .stack section is too small for allocating stacks for all the harts.");

/* # Other checks */
ASSERT(SIZEOF(.got) == 0, "
ERROR(riscv-rt): .got section detected in the input files.");
