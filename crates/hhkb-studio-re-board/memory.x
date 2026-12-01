/* HHKB Studio (PD-ID100), STM32L433RCT6: 256 KiB flash, 64 KiB RAM.
 *
 * 0x08000000..0x08008400  PFU's HID bootloader. Never ours. It exists nowhere
 *                         but in the chip, and it is the only way back.
 * 0x08008400..            Application. The vendor tool's FirmupStart address,
 *                         and where the stock image's vector table sits
 *                         (stock reset vector 0x080086c1).
 * 0x0802F000..            The stock firmware holds literals pointing here
 *                         (0x0802F000, 0x0802F108): most likely its settings /
 *                         keymap storage. Left untouched so stock comes back
 *                         with its settings after a reflash. Not confirmed.
 *
 * RAM: the last 16 bytes are kept out of the layout. 0x2000FFF8 and 0x2000FFFC
 * are the words the stock firmware uses to talk to the bootloader across a
 * reset (see board/src/boot.rs).
 */
MEMORY
{
  FLASH : ORIGIN = 0x08008400, LENGTH = 0x26C00
  RAM   : ORIGIN = 0x20000000, LENGTH = 0xFFF0
}
