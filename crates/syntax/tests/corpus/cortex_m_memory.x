/* Sample user memory map for the corpus. */
MEMORY
{

  FLASH : ORIGIN = 0x08000000, LENGTH = 256K
  RAM   : ORIGIN = 0x20000000, LENGTH = 64K

  "CC RAM" (rw) : ORIGIN = 0x10000000, LENGTH = 8K
}

_stack_start = ORIGIN("CC RAM") + LENGTH("CC RAM");

_stext = ORIGIN(FLASH) + 0x40c;

SECTIONS
{
  .dma_buffers (NOLOAD) : ALIGN(32)
  {
    *(.dma_buffers .dma_buffers.*);
  } > RAM
} INSERT AFTER .bss;

ASSERT(LENGTH(RAM) >= 0x4000, "RAM region is too small for the runtime");
