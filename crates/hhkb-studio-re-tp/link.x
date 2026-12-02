INCLUDE memory.x

ENTRY(Reset)

SECTIONS
{
  .vector_table ORIGIN(FLASH) :
  {
    LONG(_stack_start);
    KEEP(*(.vector_table.reset_vector));
    KEEP(*(.vector_table.exceptions));
    KEEP(*(.vector_table.interrupts));
  } > FLASH

  .text : ALIGN(4)
  {
    *(.text .text.*)
    *(.rodata .rodata.*)
    . = ALIGN(4);
  } > FLASH

  .ram_vectors (NOLOAD) : ALIGN(4)
  {
    _sram_vectors = .;
    KEEP(*(.ram_vectors))
    . = ORIGIN(RAM_VECTORS) + LENGTH(RAM_VECTORS);
    _eram_vectors = .;
  } > RAM_VECTORS

  .bootload_flag (NOLOAD) : ALIGN(4)
  {
    KEEP(*(.bootload_flag))
  } > BOOTLOAD_FLAG

  _sidata = LOADADDR(.data);

  .data : ALIGN(4)
  {
    _sdata = .;
    *(.data .data.*)
    . = ALIGN(4);
    _edata = .;
  } > RAM AT > FLASH

  .bss (NOLOAD) : ALIGN(4)
  {
    _sbss = .;
    *(.bss .bss.*)
    *(COMMON)
    . = ALIGN(4);
    _ebss = .;
  } > RAM

  /DISCARD/ :
  {
    *(.ARM.exidx .ARM.exidx.*)
    *(.ARM.extab .ARM.extab.*)
  }
}
