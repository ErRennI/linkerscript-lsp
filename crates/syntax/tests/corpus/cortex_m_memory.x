/* User-provided memory map for a Cortex-M device, consumed by link.x. */
MEMORY
{
  /* FLASH and RAM are mandatory memory regions */
  FLASH : ORIGIN = 0x08000000, LENGTH = 256K
  RAM   : ORIGIN = 0x20000000, LENGTH = 64K

  /* More memory regions can be declared, for example a second RAM region */
  CCRAM : ORIGIN = 0x10000000, LENGTH = 8K
}

/* The location of the stack can be overridden using the `_stack_start` symbol.
   By default it will be placed at the end of the RAM region */
_stack_start = ORIGIN(CCRAM) + LENGTH(CCRAM);

/* The location of the .text section can be overridden using the `_stext` symbol.
   By default it will be placed after .vector_table */
_stext = ORIGIN(FLASH) + 0x40c;

/* Extra section injected after .bss, placed by the runtime's own script */
SECTIONS
{
  .dma_buffers (NOLOAD) : ALIGN(32)
  {
    *(.dma_buffers .dma_buffers.*);
  } > RAM
} INSERT AFTER .bss;

/* Sanity checks that do not depend on link.x */
ASSERT(LENGTH(RAM) >= 0x4000, "RAM region is too small for the runtime");
