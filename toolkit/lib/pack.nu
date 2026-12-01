# Turn a 32-bit ARM Cortex-M ELF into the raw image PFU's bootloader expects at
# 0x08008400 (application bytes + 22-byte stock trailer).

const APP_BASE = 0x08008400   # FirmupStart address; PFU's bootloader sits below
const APP_LIMIT = 0x0802F000  # stock firmware settings region starts here
const RAM_START = 0x20000000
const RAM_END = 0x20010000
const PT_LOAD = 1
const DFU_HEAD = 0x[ffff11df8304000155464410]  # ff ff | 11 df | 83 04 | 00 01 | "UFD" | 10
const VERSION = 0x[0224]

def u16-le [buf: binary, off: int]: nothing -> int {
  $buf | bytes at $off..<($off + 2) | into int --endian little --signed=false
}

def u32-le [buf: binary, off: int]: nothing -> int {
  $buf | bytes at $off..<($off + 4) | into int --endian little --signed=false
}

def to-u32-le [val: int]: nothing -> binary {
  $val | into binary --endian little | bytes at 0..<4
}

def hex32 [val: int]: nothing -> string {
  $"0x(($val | format number | get lowerhex | str substring 2.. | fill --alignment right --character '0' --width 8))"
}

def ff-bytes [n: int]: nothing -> binary {
  if $n <= 0 { return 0x[] }
  "" | fill --character "f" --width ($n * 2) | decode hex
}

# Standard IEEE CRC-32 inverted (DFU suffix stores ~crc32).
def dfu-crc32 [data: binary]: nothing -> int {
  let gz = ($data | ^gzip -1 -c | collect)
  let gn = ($gz | bytes length)
  let crc = ($gz | bytes at ($gn - 8)..<($gn - 4) | into int --endian little --signed=false)
  $crc | bits xor 0xffffffff
}

def additive-cksum [data: binary]: nothing -> int {
  ($data | encode hex | split chars | chunks 2 | each { |c| $"($c.0)($c.1)" | into int --radix 16 } | math sum) mod 256
}

# Pack an ELF binary into a PFU firmup image.
export def pack-elf [
  elf: path
  output: path
  --no-trailer           # emit application bytes only
  --tail: string = "00000000"  # 4 trailing bytes (hex, default zeros)
]: nothing -> nothing {
  let data = (open --raw $elf | collect)
  if not ($data | bytes starts-with 0x[7f454c460101]) {
    error make --unspanned { msg: $"($elf): not a 32-bit little-endian ELF" }
  }

  let phoff = (u32-le $data 0x1c)
  let phentsize = (u16-le $data 0x2a)
  let phnum = (u16-le $data 0x2c)

  let segments = (
    0..<$phnum | each { |i|
      let off = ($phoff + $i * $phentsize)
      let p_type = (u32-le $data $off)
      let p_offset = (u32-le $data ($off + 4))
      let p_paddr = (u32-le $data ($off + 12))
      let p_filesz = (u32-le $data ($off + 16))
      if $p_type == $PT_LOAD and $p_filesz > 0 {
        { addr: $p_paddr, blob: ($data | bytes at $p_offset..<($p_offset + $p_filesz)) }
      }
    } | compact | sort-by addr
  )

  if ($segments | is-empty) {
    error make --unspanned { msg: $"($elf): no loadable segments" }
  }
  if $segments.0.addr != $APP_BASE {
    error make --unspanned { msg: $"image starts at (hex32 $segments.0.addr), expected (hex32 $APP_BASE): wrong memory.x?" }
  }

  mut chunks: list<binary> = []
  mut cursor = $APP_BASE
  for seg in $segments {
    let gap = ($seg.addr - $cursor)
    if $gap < 0 {
      error make --unspanned { msg: $"overlapping segment at (hex32 $seg.addr)" }
    }
    if $gap > 0 {
      $chunks = ($chunks | append (ff-bytes $gap))
    }
    $chunks = ($chunks | append $seg.blob)
    $cursor = ($seg.addr + ($seg.blob | bytes length))
  }

  let raw_len = ($cursor - $APP_BASE)
  let pad = ((4 - ($raw_len mod 4)) mod 4)
  if $pad > 0 {
    $chunks = ($chunks | append (ff-bytes $pad))
  }
  let app = ($chunks | bytes collect)
  let app_len = ($app | bytes length)
  let app_end = ($APP_BASE + $app_len)

  let sp = (u32-le $app 0)
  let reset = (u32-le $app 4)
  if $sp < $RAM_START or $sp > $RAM_END or ($sp mod 4) != 0 {
    error make --unspanned { msg: $"initial stack pointer (hex32 $sp) is not in RAM" }
  }
  if ($reset mod 2) == 0 or $reset < $APP_BASE or $reset >= $app_end {
    error make --unspanned { msg: $"reset vector (hex32 $reset) is not a Thumb address inside the image" }
  }

  let image = if $no_trailer {
    $app
  } else {
    let tail_bytes = ($tail | decode hex)
    if ($tail_bytes | bytes length) != 4 {
      error make --unspanned { msg: "--tail must be 4 bytes (8 hex chars)" }
    }
    let crc = (dfu-crc32 ($app | bytes add --end $DFU_HEAD))
    [$app $DFU_HEAD (to-u32-le $crc) $VERSION $tail_bytes] | bytes collect
  }

  let img_len = ($image | bytes length)
  let end = ($APP_BASE + $img_len)
  if $end > $APP_LIMIT {
    error make --unspanned { msg: $"image ends at (hex32 $end), past (hex32 $APP_LIMIT)" }
  }

  $image | save --raw --force $output
  let cksum = (additive-cksum $image)
  let cksum_hex = $"0x(($cksum | format number | get lowerhex | str substring 2.. | fill --alignment right --character '0' --width 2))"
  let packets = (($img_len + 55) // 56)
  print $"($output): ($img_len) bytes \(($app_len) application\), (hex32 $APP_BASE)..(hex32 $end)"
  print $"  stack (hex32 $sp)  reset (hex32 $reset)  additive checksum ($cksum_hex)"
  print $"  packets of 56: ($packets)"
}
