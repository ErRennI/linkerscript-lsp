/* Corpus sample shaped like a Cortex-M runtime script; text is original. */
/* user memory map */
INCLUDE memory.x

EXTERN(__RESET_VECTOR);
EXTERN(Reset);
ENTRY(Reset);

EXTERN(__EXCEPTIONS);

EXTERN(DefaultHandler);

EXTERN(HardFaultTrampoline);
PROVIDE(SysTick = DefaultHandler);
PROVIDE(PendSV = DefaultHandler);
PROVIDE(DebugMonitor = DefaultHandler);
PROVIDE(SVCall = DefaultHandler);
PROVIDE(SecureFault = DefaultHandler);
PROVIDE(UsageFault = DefaultHandler);
PROVIDE(BusFault = DefaultHandler);
PROVIDE(MemoryManagement = DefaultHandler);
PROVIDE(NonMaskableInt = DefaultHandler);

PROVIDE(DefaultHandler = DefaultHandler_);
PROVIDE(HardFault = HardFault_);

EXTERN(__INTERRUPTS);

PROVIDE(__pre_init = DefaultPreInit);

INCLUDE device.x

/* output sections */
SECTIONS
{
  PROVIDE(_ram_start = ORIGIN(RAM));
  PROVIDE(_ram_end = ORIGIN(RAM) + LENGTH(RAM));
  PROVIDE(_stack_start = _ram_end);

  .vector_table ORIGIN(FLASH) :
  {
    __vector_table = .;

    LONG(_stack_start & 0xFFFFFFF8);

    KEEP(*(.vector_table.reset_vector));

    __exceptions = .;
    KEEP(*(.vector_table.exceptions));
    __eexceptions = .;

    KEEP(*(.vector_table.interrupts));
  } > FLASH

  PROVIDE(_stext = ALIGN(ADDR(.vector_table) + SIZEOF(.vector_table), ALIGNOF(.text)));

  .text _stext :
  {
    __stext = .;
    *(.Reset);

    *(.text .text.*);

    *(.HardFaultTrampoline);
    *(.HardFault.*);

    . = ALIGN(4);
    __etext = .;
  } > FLASH

  .rodata : ALIGN(4)
  {
    . = ALIGN(4);
    __srodata = .;
    *(.rodata .rodata.*);
    . = ALIGN(4);
    __erodata = .;
  } > FLASH

  .data : ALIGN(4)
  {
    . = ALIGN(4);
    __sdata = .;
    *(.data .data.*);
    . = ALIGN(4);
  } > RAM AT>FLASH
  . = ALIGN(4);
  __edata = .;

  __sidata = LOADADDR(.data);

  .bss (NOLOAD) : ALIGN(4)
  {
    . = ALIGN(4);
    __sbss = .;
    *(.bss .bss.*);
    *(COMMON);
    . = ALIGN(4);
  } > RAM
  . = ALIGN(4);
  __ebss = .;

  .uninit (NOLOAD) : ALIGN(4)
  {
    . = ALIGN(4);
    __suninit = .;
    *(.uninit .uninit.*);
    . = ALIGN(4);
    __euninit = .;
  } > RAM

  . = ALIGN(4);
  PROVIDE(__sheap = .);
  PROVIDE(_stack_end = .);

  .got (NOLOAD) :
  {
    KEEP(*(.got .got.*));
  }

  /DISCARD/ :
  {

    *(.ARM.exidx);
    *(.ARM.exidx.*);
    *(.ARM.extab.*);
  }
}

/* Layout sanity checks, written for this test corpus. */
ASSERT(ORIGIN(FLASH) % 4 == 0, "
rt check: FLASH must start on a word boundary");
ASSERT(ORIGIN(RAM) % 4 == 0, "
rt check: RAM must start on a word boundary");
ASSERT((__sdata | __edata) % 4 == 0, "
rt check: initialised data bounds are misaligned");
ASSERT(_stack_start % 8 == 0, "
rt check: the initial stack pointer needs 8-byte alignment");
ASSERT(__exceptions == ADDR(.vector_table) + 8, "
rt check: reset vector slot not where expected");
ASSERT(ADDR(.vector_table) % MAX(128, 1 << LOG2CEIL(SIZEOF(.vector_table))) == 0, "
rt check: vector table base alignment is too small");
ASSERT(_stext >= ORIGIN(FLASH) && _stext < ORIGIN(FLASH) + LENGTH(FLASH), "
rt check: _stext lies outside FLASH");
ASSERT(SIZEOF(.got) == 0, "
rt check: unexpected relocations (.got is not empty)");
