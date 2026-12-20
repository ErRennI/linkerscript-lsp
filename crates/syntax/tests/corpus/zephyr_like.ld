/*
 * Kernel linker script in the style of an RTOS: memory regions are named
 * through aliases so that one script serves several boards.
 */

OUTPUT_FORMAT("elf32-littlearm", "elf32-bigarm", "elf32-littlearm")
OUTPUT_ARCH(arm)
ENTRY(__start)

MEMORY
{
    FLASH    (rx)  : ORIGIN = 0x08000000, LENGTH = 512K
    SRAM     (wx)  : ORIGIN = 0x20000000, LENGTH = 96K
    IDT_LIST (wx)  : ORIGIN = 0xFFFF8000, LENGTH = 32K
}

REGION_ALIAS("REGION_TEXT", FLASH);
REGION_ALIAS("REGION_RODATA", FLASH);
REGION_ALIAS("REGION_DATA_VMA", SRAM);
REGION_ALIAS("REGION_DATA_LMA", FLASH);
REGION_ALIAS("REGION_BSS", SRAM);

__kernel_ram_start = ORIGIN(SRAM);
__kernel_ram_size = LENGTH(SRAM);
__rom_region_start = ORIGIN(FLASH);

SECTIONS
{
    /DISCARD/ : {
        *(.note.GNU-stack)
        *(.got.plt)
        *(.igot.plt)
        *(.got)
        *(.igot)
    }

    .rom_start : {
        _image_rom_start = .;
        KEEP(*(.vector_table))
        KEEP(*(".vector_table.*"))
        KEEP(*(.gnu.linkonce.irq_vector_table*))
        *(.text.__aeabi*)
        . = ALIGN(4);
    } > REGION_TEXT

    .text : {
        _image_text_start = .;
        *(.text)
        *(".text.*")
        *(.gnu.linkonce.t.*)
        . = ALIGN(4);
    } > REGION_TEXT

    _image_text_end = .;

    .init_array : {
        __zephyr_init_start = .;
        KEEP(*(SORT_BY_NAME(".z_init_PRE_KERNEL_1?_*")))
        KEEP(*(SORT_BY_NAME(".z_init_POST_KERNEL?_*")))
        KEEP(*(SORT_BY_NAME(".z_init_APPLICATION?_*")))
        __zephyr_init_end = .;
    } > REGION_RODATA

    .device_states (NOLOAD) : {
        __device_states_start = .;
        KEEP(*(".z_devstate"));
        KEEP(*(".z_devstate.*"));
        __device_states_end = .;
    } > REGION_DATA_VMA

    .rodata : ALIGN(4) {
        __rodata_region_start = .;
        *(.rodata)
        *(".rodata.*")
        *(.gnu.linkonce.r.*)
        KEEP(*(.shell_cmd_*))
        __rodata_region_end = .;
    } > REGION_RODATA

    .ramfunc : ALIGN(4) {
        __ramfunc_region_start = .;
        *(.ramfunc)
        *(".ramfunc.*")
        __ramfunc_region_end = .;
    } > REGION_DATA_VMA AT > REGION_DATA_LMA

    __ramfunc_load_start = LOADADDR(.ramfunc);

    .data : ALIGN(4) {
        __data_region_start = .;
        *(.data)
        *(".data.*")
        __data_region_end = .;
    } > REGION_DATA_VMA AT > REGION_DATA_LMA

    __data_region_load_start = LOADADDR(.data);

    .bss (NOLOAD) : ALIGN(4) {
        __bss_start = .;
        *(.bss)
        *(".bss.*")
        *(COMMON)
        *(".kernel_bss.*")
        __bss_end = ALIGN(4);
    } > REGION_BSS

    .noinit (NOLOAD) : {
        *(.noinit)
        *(".noinit.*")
    } > REGION_BSS

    _end = .;
    __kernel_ram_end = ORIGIN(SRAM) + LENGTH(SRAM);
    __kernel_ram_used = __kernel_ram_end - __kernel_ram_start;

    .stab 0 : { *(.stab) }
    .comment 0 : { *(.comment) }
    .debug_info 0 : { *(.debug_info) }
}

ASSERT(__data_region_end <= __kernel_ram_end, "RAM overflow: data does not fit")
