/* Corpus sample shaped like a RISC-V runtime script; text is original. */
EXTERN(_default_abort);
PROVIDE(abort = _default_abort);

PROVIDE(_pre_init_trap = _default_abort);

PROVIDE(_default_mp_hook = abort);
PROVIDE(_mp_hook = _default_mp_hook);

EXTERN(_default_start_trap);
PROVIDE(_start_trap = _default_start_trap);

PROVIDE(hal_main = main);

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

/* output sections */
SECTIONS
{
  .text.dummy (NOLOAD) :
  {

    . = ABSOLUTE(_stext);
  } > REGION_TEXT

  .text _stext :
  {
    __stext = .;

    KEEP(*(.init));

    . = ALIGN(4);
    KEEP(*(.trap.vector));
    KEEP(*(.trap.start));
    KEEP(*(.trap.start.*));
    KEEP(*(.trap.continue));
    KEEP(*(.trap.rust));
    KEEP(*(.trap .trap.*));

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

    PROVIDE(__global_pointer$ = . + 0x800);
    *(.sdata .sdata.* .sdata2 .sdata2.*);
    *(.data .data.*);

  } > REGION_DATA AT > REGION_RODATA

  . = ALIGN(4);
  __edata = .;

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

  .heap (NOLOAD) : ALIGN(4)
  {
    __sheap = .;
    . += _heap_size;
    . = ALIGN(4);
    __eheap = .;
  } > REGION_HEAP

  .stack (NOLOAD) :
  {
    __estack = .;
    . = ABSOLUTE(_stack_start);
    __sstack = .;
  } > REGION_STACK

  .got (INFO) :
  {
    KEEP(*(.got .got.*));
  }
}

/* Layout sanity checks, written for this test corpus. */
ASSERT(ORIGIN(REGION_TEXT) % 4 == 0, "
rt check: REGION_TEXT base is misaligned");
ASSERT(ORIGIN(REGION_STACK) % 4 == 0, "
rt check: REGION_STACK base is misaligned");
ASSERT(_stext % 4 == 0, "
rt check: _stext is misaligned");
ASSERT((__sdata | __edata | __sbss | __ebss) % 4 == 0, "
rt check: data or bss bounds are misaligned");
ASSERT(_pre_init_trap % 4 == 0, "
rt check: _pre_init_trap is misaligned");
ASSERT(_stext + SIZEOF(.text) < ORIGIN(REGION_TEXT) + LENGTH(REGION_TEXT), "
rt check: code does not fit in REGION_TEXT");
ASSERT(SIZEOF(.stack) >= (_max_hart_id + 1) * _hart_stack_size, "
rt check: not enough stack space for every hart");
ASSERT(SIZEOF(.got) == 0, "
rt check: unexpected relocations (.got is not empty)");
