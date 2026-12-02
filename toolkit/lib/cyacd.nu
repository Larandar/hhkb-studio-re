# CY8C4014LQI-422 (PSoC 4000) `.cyacd` parser, validator, and `.bin`/`.elf` packer.
#
# Matches the stock Cypress PSoC 4 bootloader contract on HHKB Studio touchpads:
#   - Header: 0A48119A0000 (Silicon ID 0x0A48119A, Rev 0x00, Checksum Type 0x00)
#   - Rows 0..73 (0x0000..0x127F): stock bootloader (untouched; never in .cyacd)
#   - Rows 74..254 (0x1280..0x3FBF): application image (64 B/row, max 11,584 B)
#   - Row 255 (0x3FC0..0x3FFF): 64-byte PSoC 4 bootloader metadata row

export const SILICON_ID = 0x0A48119A
export const SILICON_REV = 0x00
export const CHECKSUM_TYPE = 0x00
export const EXPECTED_HEADER = "0A48119A0000"
export const ROW_SIZE = 64
export const LAST_BL_ROW = 73
export const FIRST_APP_ROW = 74
export const LAST_APP_ROW = 254
export const META_ROW = 255
export const APP_BASE = 0x00001280
export const APP_MAX_LEN = 0x2D40 # (254 - 74 + 1) * 64 = 11584
export const RAM_START = 0x20000000
export const RAM_END = 0x20000800
export const BL_VERSION = 0x0001 # bootloader app version at metadata 0x12..0x13 (kept from stock)
export const PAD_IDS = [0x12 0x22 0x32 0x42] # S-L, F-L, F-R, S-R

const PT_LOAD = 1

def u16-be [buf: binary, off: int]: nothing -> int {
  $buf | bytes at $off..<($off + 2) | into int --endian big --signed=false
}

def u16-le [buf: binary, off: int]: nothing -> int {
  $buf | bytes at $off..<($off + 2) | into int --endian little --signed=false
}

def u32-le [buf: binary, off: int]: nothing -> int {
  $buf | bytes at $off..<($off + 4) | into int --endian little --signed=false
}

def to-u16-be [val: int]: nothing -> binary {
  $val | into binary --endian big | bytes at 6..<8
}

def to-u16-le [val: int]: nothing -> binary {
  $val | into binary --endian little | bytes at 0..<2
}

def to-u32-le [val: int]: nothing -> binary {
  $val | into binary --endian little | bytes at 0..<4
}

def to-u8 [val: int]: nothing -> binary {
  ($val mod 256) | into binary --endian little | bytes at 0..<1
}

def zero-bytes [n: int]: nothing -> binary {
  if $n <= 0 { return 0x[] }
  "" | fill --character "0" --width ($n * 2) | decode hex
}

# 2's complement 8-bit checksum used by PSoC 4 .cyacd rows and row 255 metadata.
export def cy-checksum [data: binary]: nothing -> int {
  if ($data | bytes length) == 0 { return 0 }
  let s = (
    $data
    | encode hex
    | split chars
    | chunks 2
    | each { |c| $"($c.0)($c.1)" | into int --radix 16 }
    | math sum
  )
  (256 - ($s mod 256)) mod 256
}

def hex-u8 [val: int]: nothing -> string {
  $"0x(($val | format number | get lowerhex | str substring 2.. | fill --alignment right --character '0' --width 2))"
}

def hex-u16 [val: int]: nothing -> string {
  $"0x(($val | format number | get lowerhex | str substring 2.. | fill --alignment right --character '0' --width 4))"
}

def hex-u32 [val: int]: nothing -> string {
  $"0x(($val | format number | get lowerhex | str substring 2.. | fill --alignment right --character '0' --width 8))"
}

def format-cyacd-row [array_id: int, row_num: int, data: binary]: nothing -> string {
  let sz = ($data | bytes length)
  let body = ([(to-u8 $array_id) (to-u16-be $row_num) (to-u16-be $sz) $data] | bytes collect)
  let cksum = (cy-checksum $body)
  let full = ([$body (to-u8 $cksum)] | bytes collect)
  $":($full | encode hex | str uppercase)"
}

# Parse a `.cyacd` file into structured header, rows, app binary, and row 255 metadata.
export def parse [path: path]: nothing -> record {
  let raw_lines = (
    open --raw $path
    | decode utf-8
    | lines
    | each { |l| $l | str trim }
    | where { |l| ($l | str length) > 0 }
  )

  if ($raw_lines | is-empty) {
    error make --unspanned { msg: $"($path): empty .cyacd file" }
  }

  let header = ($raw_lines.0 | str uppercase)
  if ($header | str length) != 12 {
    error make --unspanned { msg: $"($path): invalid header '($header)' \(expected 12 hex chars\)" }
  }
  let hdr_bytes = ($header | decode hex)
  let silicon_id = ($hdr_bytes | bytes at 0..<4 | into int --endian big --signed=false)
  let silicon_rev = ($hdr_bytes | bytes at 4..<5 | into int --endian big --signed=false)
  let checksum_type = ($hdr_bytes | bytes at 5..<6 | into int --endian big --signed=false)
  if $checksum_type != $CHECKSUM_TYPE {
    error make --unspanned { msg: $"($path): checksum type (hex-u8 $checksum_type) not supported \(only basic summation, 0x00\)" }
  }

  mut errors: list<string> = []
  if $header != $EXPECTED_HEADER {
    $errors = ($errors | append $"unexpected header ($header), expected ($EXPECTED_HEADER)")
  }

  let rows = (
    $raw_lines
    | skip 1
    | enumerate
    | each { |item|
      let line_no = ($item.index + 2)
      let line = $item.item
      if not ($line | str starts-with ":") {
        error make --unspanned { msg: $"($path):($line_no): missing leading ':'" }
      }
      let buf = ($line | str substring 1.. | decode hex)
      let blen = ($buf | bytes length)
      if $blen < 6 {
        error make --unspanned { msg: $"($path):($line_no): truncated row" }
      }
      let array_id = ($buf | bytes at 0..<1 | into int --endian big --signed=false)
      let row_num = (u16-be $buf 1)
      let size = (u16-be $buf 3)
      if $blen != ($size + 6) {
        error make --unspanned { msg: $"($path):($line_no): row ($row_num) length mismatch \(got ($blen - 6), header says ($size)\)" }
      }
      let data = ($buf | bytes at 5..<(5 + $size))
      let stored_cksum = ($buf | bytes at (5 + $size)..<(6 + $size) | into int --endian big --signed=false)
      let calc_cksum = (cy-checksum ($buf | bytes at 0..<(5 + $size)))
      {
        line: $line_no
        array_id: $array_id
        row_num: $row_num
        size: $size
        data: $data
        checksum: $stored_cksum
        checksum_ok: ($stored_cksum == $calc_cksum)
        verify_cks: (cy-checksum $data) # what the bootloader's Verify Row returns
      }
    }
  )

  let bad_rows = ($rows | where { |r| not $r.checksum_ok })
  if not ($bad_rows | is-empty) {
    $errors = ($errors | append $"($bad_rows | length) row\(s\) failed checksum")
  }
  let bad_sizes = ($rows | where { |r| $r.size != $ROW_SIZE })
  if not ($bad_sizes | is-empty) {
    $errors = ($errors | append $"($bad_sizes | length) row\(s\) have size != ($ROW_SIZE)")
  }

  let app_rows = ($rows | where { |r| $r.row_num != $META_ROW } | sort-by row_num)
  let meta_rows = ($rows | where { |r| $r.row_num == $META_ROW })

  if ($app_rows | is-empty) {
    $errors = ($errors | append "no application rows found")
  } else {
    let first_r = $app_rows.0.row_num
    let last_r = ($app_rows | last | get row_num)
    if $first_r != $FIRST_APP_ROW {
      $errors = ($errors | append $"first app row is ($first_r), expected ($FIRST_APP_ROW)")
    }
    if $last_r > $LAST_APP_ROW {
      $errors = ($errors | append $"last app row ($last_r) exceeds ($LAST_APP_ROW)")
    }
    # Compare the row numbers themselves: a duplicated row plus a missing one
    # has the right count.
    if ($app_rows | get row_num) != ($first_r..$last_r | each { |n| $n }) {
      $errors = ($errors | append "non-contiguous application rows")
    }
  }

  let app_bytes = ($app_rows | each { |r| $r.data } | bytes collect)
  let calc_app_cksum = (cy-checksum $app_bytes)

  let meta = if ($meta_rows | length) == 1 {
    let m = $meta_rows.0.data
    let stored_app_cksum = ($m | bytes at 0..<1 | into int --endian little --signed=false)
    let app_entry = (u32-le $m 1)
    let last_bl_row = (u16-le $m 5)
    let app_len = (u32-le $m 9)
    let verify_status = ($m | bytes at 17..<18 | into int --endian little --signed=false)
    let bl_ver = (u16-le $m 18)
    let app_ver = (u16-le $m 22)
    let pad_id = ($m | bytes at 23..<24 | into int --endian little --signed=false)
    if $stored_app_cksum != $calc_app_cksum {
      $errors = ($errors | append $"row 255 app_checksum (hex-u8 $stored_app_cksum) != computed (hex-u8 $calc_app_cksum)")
    }
    if $last_bl_row != $LAST_BL_ROW {
      $errors = ($errors | append $"row 255 last_bl_row ($last_bl_row) != ($LAST_BL_ROW)")
    }
    if $app_len != ($app_bytes | bytes length) {
      $errors = ($errors | append $"row 255 app_len ($app_len) != actual ($app_bytes | bytes length)")
    }
    {
      app_checksum: $stored_app_cksum
      calc_checksum: $calc_app_cksum
      checksum_ok: ($stored_app_cksum == $calc_app_cksum)
      app_entry: $app_entry
      last_bl_row: $last_bl_row
      app_len: $app_len
      verify_status: $verify_status
      bl_ver: $bl_ver
      app_ver: $app_ver
      pad_id: $pad_id
    }
  } else {
    $errors = ($errors | append $"expected 1 metadata row \(255\), found ($meta_rows | length)")
    null
  }

  {
    path: $path
    header: $header
    silicon_id: $silicon_id
    silicon_rev: $silicon_rev
    checksum_type: $checksum_type
    rows: ($rows | each { |r| { row_num: $r.row_num, array_id: $r.array_id, data: $r.data, checksum: $r.checksum, verify_cks: $r.verify_cks } })
    app_row_count: ($app_rows | length)
    first_row: (if ($app_rows | is-empty) { null } else { $app_rows.0.row_num })
    last_row: (if ($app_rows | is-empty) { null } else { $app_rows | last | get row_num })
    app_bytes: $app_bytes
    meta: $meta
    errors: $errors
    valid: ($errors | is-empty)
  }
}

# Validate a `.cyacd` file and return a concise summary record (errors if invalid).
export def validate [path: path]: nothing -> record {
  let parsed = (parse $path)
  if not $parsed.valid {
    error make --unspanned { msg: $"($path) validation failed: ($parsed.errors | str join '; ')" }
  }
  {
    path: $parsed.path
    header: $parsed.header
    rows: $"($parsed.first_row)..($parsed.last_row) \(($parsed.app_row_count) + meta 255\)"
    app_len: $parsed.meta.app_len
    app_entry: (hex-u32 $parsed.meta.app_entry)
    app_checksum: (hex-u8 $parsed.meta.app_checksum)
    bl_ver: (hex-u16 $parsed.meta.bl_ver)
    app_ver: (hex-u16 $parsed.meta.app_ver)
    pad_id: (hex-u8 $parsed.meta.pad_id)
    verify_status: (hex-u8 $parsed.meta.verify_status)
    valid: true
  }
}

# Build the 64-byte row 255 metadata block matching PSoC 4 Bootloader_MD_BTLDB layout
# (docs/pad-flasher.md, every stock convention kept; offsets from the Bootloadable datasheet).
export def build-metadata [
  app_bytes: binary
  --entry: int            # Thumb entry point (u32 LE at offset 0x01)
  --pad-id: int           # Pad ID byte at offset 0x17 (0x12/0x22/0x32/0x42)
  --app-minor: int = 0x00 # Bootloadable app version minor byte at offset 0x16
]: nothing -> binary {
  let app_len = ($app_bytes | bytes length)
  if ($app_len mod $ROW_SIZE) != 0 {
    error make --unspanned { msg: $"app_bytes length ($app_len) must be a multiple of ($ROW_SIZE)" }
  }
  let cksum = (cy-checksum $app_bytes)
  [
    (to-u8 $cksum)             # 0x00: app_checksum
    (to-u32-le $entry)         # 0x01..0x04: app_entry
    (to-u16-le $LAST_BL_ROW)   # 0x05..0x06: last_bl_row (73)
    (zero-bytes 2)             # 0x07..0x08: reserved
    (to-u32-le $app_len)       # 0x09..0x0C: app_len
    (zero-bytes 5)             # 0x0D..0x11: reserved, active app, verification status
    (to-u16-le $BL_VERSION)    # 0x12..0x13: bootloader app version
    (zero-bytes 2)             # 0x14..0x15: app id
    (to-u8 $app_minor)         # 0x16: bootloadable app version minor
    (to-u8 $pad_id)            # 0x17: pad id (major)
    (zero-bytes 40)            # 0x18..0x3F: custom id and padding to 64 B
  ] | bytes collect
}

# Pad id must be given and be one of the four stock ids.
def check-pad-id [pad_id: any]: nothing -> nothing {
  match true {
    _ if $pad_id == null => { error make --unspanned { msg: "--pad-id is required (0x12 S-L, 0x22 F-L, 0x32 F-R, 0x42 S-R)" } }
    _ if $pad_id not-in $PAD_IDS => { error make --unspanned { msg: $"--pad-id (hex-u8 $pad_id) is not one of 0x12 0x22 0x32 0x42" } }
    _ => {}
  }
}

# Pack a flat `.bin` image (linked at 0x00001280) into a valid `.cyacd` file.
export def pack-bin [
  bin: path
  output: path
  --pad-id: int           # REQUIRED: 0x12=S-L, 0x22=F-L, 0x32=F-R, 0x42=S-R
  --app-minor: int = 0x00 # App version minor byte stored in row 255 (0x3FD6)
  --entry: int            # Optional Thumb entry address (defaults to reset vector at +0x04)
]: nothing -> record {
  check-pad-id $pad_id
  let raw = (open --raw $bin | collect)
  let raw_len = ($raw | bytes length)
  if $raw_len < 8 {
    error make --unspanned { msg: $"($bin): too small \(($raw_len) bytes\)" }
  }
  if $raw_len > $APP_MAX_LEN {
    error make --unspanned { msg: $"($bin): ($raw_len) bytes exceeds max application size ($APP_MAX_LEN)" }
  }

  let pad_len = (($ROW_SIZE - ($raw_len mod $ROW_SIZE)) mod $ROW_SIZE)
  let app_bytes = if $pad_len > 0 {
    [$raw (zero-bytes $pad_len)] | bytes collect
  } else {
    $raw
  }
  let app_len = ($app_bytes | bytes length)
  let sp = (u32-le $app_bytes 0)
  let reset = (u32-le $app_bytes 4)
  let entry_addr = if ($entry != null) { $entry } else { $reset }

  if $sp != $RAM_END {
    error make --unspanned { msg: $"initial SP (hex-u32 $sp) != (hex-u32 $RAM_END) \(word 0 of the image must be the top of SRAM\)" }
  }
  if $sp < $RAM_START or $sp > $RAM_END or ($sp mod 4) != 0 {
    error make --unspanned { msg: $"initial SP (hex-u32 $sp) is outside CY8C4014 SRAM \((hex-u32 $RAM_START)..(hex-u32 $RAM_END)\)" }
  }
  if ($entry_addr mod 2) == 0 or $entry_addr < $APP_BASE or $entry_addr >= ($APP_BASE + $app_len) {
    error make --unspanned { msg: $"entry (hex-u32 $entry_addr) is not a Thumb address inside app image" }
  }

  let num_rows = ($app_len // $ROW_SIZE)
  mut lines: list<string> = [$EXPECTED_HEADER]
  for i in 0..<$num_rows {
    let off = ($i * $ROW_SIZE)
    let chunk = ($app_bytes | bytes at $off..<($off + $ROW_SIZE))
    $lines = ($lines | append (format-cyacd-row 0 ($FIRST_APP_ROW + $i) $chunk))
  }

  let meta_data = (build-metadata $app_bytes --entry $entry_addr --pad-id $pad_id --app-minor $app_minor)
  $lines = ($lines | append (format-cyacd-row 0 $META_ROW $meta_data))

  let content = (($lines | str join "\r\n") + "\r\n")
  $content | save --raw --force $output

  validate $output
}

# Pack a 32-bit ARM Cortex-M0 ELF (linked at 0x00001280) directly into `.cyacd`.
export def pack-elf [
  elf: path
  output: path
  --pad-id: int           # REQUIRED: 0x12, 0x22, 0x32 or 0x42
  --app-minor: int = 0x00
  --entry: int
]: nothing -> record {
  check-pad-id $pad_id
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
      if $p_type == $PT_LOAD and $p_filesz > 0 and $p_paddr >= $APP_BASE and $p_paddr < ($APP_BASE + $APP_MAX_LEN) {
        { addr: $p_paddr, blob: ($data | bytes at $p_offset..<($p_offset + $p_filesz)) }
      }
    } | compact | sort-by addr
  )

  if ($segments | is-empty) {
    error make --unspanned { msg: $"($elf): no loadable segments" }
  }
  if $segments.0.addr != $APP_BASE {
    error make --unspanned { msg: $"ELF starts at (hex-u32 $segments.0.addr), expected (hex-u32 $APP_BASE)" }
  }

  mut chunks: list<binary> = []
  mut cursor = $APP_BASE
  for seg in $segments {
    let gap = ($seg.addr - $cursor)
    if $gap < 0 {
      error make --unspanned { msg: $"overlapping segment at (hex-u32 $seg.addr)" }
    }
    if $gap > 0 {
      $chunks = ($chunks | append (zero-bytes $gap))
    }
    $chunks = ($chunks | append $seg.blob)
    $cursor = ($seg.addr + ($seg.blob | bytes length))
  }

  let tmp_bin = (mktemp --suffix .bin)
  ($chunks | bytes collect) | save --raw --force $tmp_bin
  let res = if ($entry != null) {
    pack-bin $tmp_bin $output --pad-id $pad_id --app-minor $app_minor --entry $entry
  } else {
    pack-bin $tmp_bin $output --pad-id $pad_id --app-minor $app_minor
  }
  rm -f $tmp_bin
  $res
}
