# Front Left touch-pad firmware flasher: the PSoC 4 bootloader dialogue driven
# through the prober's AT console (AT+PADBL*, docs/pad-flasher.md). Front Left
# (I2C 0x09, pad id 0x22) is the one pad that may be risked; no verb takes another
# address except `id` (read-only). Every hardware verb takes the I2C lease
# itself and releases it again, also on error.
#
#   nu toolkit/cli/fw/pad.nu <verb> ...
#
# Offline: plan, selftest, pack-minimal. Hardware: id, enter, verify, flash,
# restore, exit, inthold. Nothing here writes under out/.

use ../../lib/fw.nu
use ../../lib/cyacd.nu

const ROOT = path self ../../..
const FRONT_LEFT = "09"
const FRONT_LEFT_PAD_ID = 0x22
const CONFIRM = "front-left"
const APP_BASE = 0x1280
const SOP = 0x01
const EOP = 0x17
const ROW_SIZE = 64
const SEND_DATA_CHUNK = 53
const FIRST_APP_ROW = 74
const META_ROW = 255
# Three console calls per row, each returning when the device answers.
# An estimate; no row has been flashed yet.
const SECONDS_PER_ROW = 2
# The device has no overall bound on a row write (up to 1 s per stretched
# clock, plus address retries), so the host waits well past the usual case.
const PROG_TIMEOUT = 6sec
const VERIFY_TIMEOUT = 4sec
const LEASE_MS = 600000
const LEASE_RENEW_ROWS = 25
const TP2_SHA256 = "71f1f4a5f24b4659cc10d82287989fd2d8e97ffe7646e2dfcbccf334710fddfe"
const RECOVERY = "do NOT exit and do NOT power-cycle; rerun `pad flash` (use `pad enter --confirm front-left --resume` first if the prober was reset, or if a rerun reports status 0x03: a lost reply can leave half a row in the bootloader buffer)"

# Bootloader command bytes (cybtldr_command.h). Erase Row, Sync and Set Active App
# are deliberately absent.
const CMD_VERIFY_CHECKSUM = 0x31
const CMD_GET_FLASH_SIZE = 0x32
const CMD_SEND_DATA = 0x37
const CMD_ENTER = 0x38
const CMD_PROGRAM_ROW = 0x39
const CMD_VERIFY_ROW = 0x3A
const CMD_EXIT = 0x3B
const CMD_GET_METADATA = 0x3C

# ---------------------------------------------------------------- packets

def u16-le [val: int]: nothing -> binary {
  $val | into binary --endian little | bytes at 0..<2
}

def u8-bin [val: int]: nothing -> binary {
  $val | into binary --endian little | bytes at 0..<1
}

# Wrapping sum of every byte.
def byte-sum [data: binary]: nothing -> int {
  $data | encode hex | split chars | chunks 2
  | each { |c| $"($c.0)($c.1)" | into int --radix 16 }
  | math sum
}

# Packet checksum: two's complement of the 16-bit byte sum, SOP through data.
def checksum16 [data: binary]: nothing -> int {
  (0x10000 - ((byte-sum $data) mod 0x10000)) mod 0x10000
}

# Row checksum the device returns for Verify Row: two's complement 8-bit sum.
def row-checksum8 [data: binary]: nothing -> int {
  (256 - ((byte-sum $data) mod 256)) mod 256
}

# 0x01 | cmd | len16 LE | data | checksum16 LE | 0x17
def packet [cmd: int, data: binary]: nothing -> binary {
  let head = [(u8-bin $SOP) (u8-bin $cmd) (u16-le ($data | bytes length)) $data] | bytes collect
  [$head (u16-le (checksum16 $head)) (u8-bin $EOP)] | bytes collect
}

def row-lo-hi [row: int]: nothing -> binary {
  [(u8-bin 0) (u16-le $row)] | bytes collect # array 0, row LE
}

def send-data-packet [data: binary]: nothing -> binary {
  packet $CMD_SEND_DATA ($data | bytes at 0..<$SEND_DATA_CHUNK)
}

def program-row-packet [row: int, data: binary]: nothing -> binary {
  packet $CMD_PROGRAM_ROW ([(row-lo-hi $row) ($data | bytes at $SEND_DATA_CHUNK..<$ROW_SIZE)] | bytes collect)
}

def verify-row-packet [row: int]: nothing -> binary {
  packet $CMD_VERIFY_ROW (row-lo-hi $row)
}

def hex [data: binary]: nothing -> string {
  $data | encode hex --lower
}

# Lowercase hex of an integer, zero padded to `width` digits.
def hx [val: int, width: int = 2]: nothing -> string {
  $val | format number | get lowerhex | str substring 2.. | fill --alignment right --character '0' --width $width
}

# "0x27" or "27" -> int.
def h2i [text: string]: nothing -> int {
  $text | str replace --regex '^0x' '' | into int --radix 16
}

# ------------------------------------------------------------- hardware helpers

# Run AT+<verb>=<params> through the prober; always a list of reply records.
# `fw probe` raises on ERROR.
def at [verb: string, ...params: string, --timeout: duration = 2sec]: nothing -> list<record> {
  # `fw probe` ends a no-reply error with general advice to power-cycle. With
  # a pad in its bootloader that can be the wrong move, so the advice is cut
  # and the caller's own recovery text stands alone.
  let r = try {
    fw probe $verb ...$params --timeout $timeout
  } catch { |e|
    error make --unspanned { msg: ($e.msg | str replace --regex ' Power-cycle the keyboard:.*$' '') }
  }
  match ($r | describe | str starts-with "record") {
    true => [$r]
    false => $r
  }
}

# The `+PADBL: op=<op>` line of a reply, or an error: a missing line is a failure.
def op-line [recs: list<record>, op: string, cmd: string]: nothing -> record {
  let hit = ($recs | where { |r| ($r.tag? == "PADBL") and ($r.op? == $op) } | get 0?)
  if $hit == null {
    error make --unspanned { msg: $"no +PADBL op=($op) line in the reply to ($cmd)" }
  }
  $hit
}

# A judged reply must say result=ok.
def require-ok [line: record, what: string]: nothing -> nothing {
  if ($line.result? | default "?") != "ok" {
    error make --unspanned { msg: $"($what): result=($line.result? | default '?') status=($line.status? | default '?') (($line | to nuon))" }
  }
}

def lease-release []: nothing -> nothing {
  try { fw probe i2clease 0 | ignore }
}

# Hold the I2C lease around `body`, and release it afterwards, also on error.
def with-lease [ms: int, body: closure]: nothing -> any {
  at i2clease ($ms | into string) | ignore
  let result = try {
    do $body
  } catch { |e|
    lease-release
    error make --unspanned { msg: $e.msg }
  }
  lease-release
  $result
}

# Renew the lease in the middle of a pass. A failure here leaves the pad as a
# failed row would, so it carries the same recovery text and never the
# general advice to power-cycle (`at` cuts that).
def renew-lease []: nothing -> nothing {
  try {
    at i2clease ($LEASE_MS | into string) | ignore
  } catch { |e|
    error make --unspanned { msg: $"lease renewal failed: ($e.msg). ($RECOVERY)" }
  }
}

def require-confirm [confirm: any]: nothing -> nothing {
  if $confirm != $CONFIRM {
    error make --unspanned { msg: $"this writes to Front Left. Pass --confirm ($CONFIRM)." }
  }
}

# Read-only register read of a pad, decoded. Lease must be held by the caller.
def read-id [addr: string]: nothing -> record {
  let recs = (at padid $addr)
  let regs = ($recs | where tag == "PADID" | get 0? | get regs? | default "" | decode hex)
  if ($regs | bytes length) != 32 {
    error make --unspanned { msg: "AT+PADID returned no 32-byte register block" }
  }
  let b = { |i| $regs | bytes at $i..<($i + 1) | into int }
  let ver = ($regs | bytes at 0x0A..<0x0C | into int --endian little)
  let magic = ($regs | bytes at 0x0C..<0x0E | encode hex --lower)
  let tail = ($regs | bytes at 0x0C..<0x10 | into int)
  let kind = match true {
    _ if $tail == 0 => "stock"
    _ if $magic == "4359" and (do $b 0x0E) == 1 => "custom-minimal"
    _ => "other"
  }
  {
    addr: $"0x($addr)"
    pad_id: $"0x(hx (do $b 6))"
    app_minor: $"0x(hx (do $b 5))"
    power: $"0x(hx (do $b 7))"
    bl_ver: $"0x(hx $ver 4)"
    magic: $magic
    kind: $"0x(hx (do $b 0x0E))"
    rev: $"0x(hx (do $b 0x0F))"
    class: $kind
    regs: (hex $regs)
  }
}

# Parse the file and refuse anything that is not a valid Front Left image.
def front-left-image [path: path]: nothing -> record {
  let p = (cyacd parse $path)
  if not $p.valid {
    error make --unspanned { msg: $"($path) is not a valid image: ($p.errors | str join '; ')" }
  }
  let m = $p.meta
  let entry_ok = ($m.app_entry mod 2) == 1 and $m.app_entry >= $APP_BASE and $m.app_entry < ($APP_BASE + $m.app_len)
  let problems = [
    (if $p.header != "0A48119A0000" { "header is not 0A48119A0000" })
    (if $m.pad_id != $FRONT_LEFT_PAD_ID { $"meta pad id is 0x(hx $m.pad_id), not 0x22 \(Front Left\)" })
    (if $p.first_row != $FIRST_APP_ROW { $"first row is ($p.first_row), not ($FIRST_APP_ROW)" })
    (if not $m.checksum_ok { "app checksum in row 255 is wrong" })
    (if not $entry_ok { $"entry 0x(hx $m.app_entry 8) is not an odd address inside the image" })
    (if ($p.rows | last | get row_num) != $META_ROW { "row 255 is not the last row" })
    (if ($p.rows | where array_id != 0 | is-not-empty) { "a row is not in array 0" })
  ] | compact
  if ($problems | is-not-empty) {
    error make --unspanned { msg: $"refusing ($path): ($problems | str join '; ')" }
  }
  $p
}

# ---------------------------------------------------------------- verify pass

# Re-confirm that Front Left is still in its bootloader before a pass: send
# Verify Checksum and require a valid reply. The prober trusts one Enter reply
# for a whole session; if the pad left its bootloader without our Exit (reset,
# brown-out), later packets would land on the stock application as register
# writes, some of them dangerous. Verify Checksum is used, not a second Enter:
# every Enter after the first has been refused with status 0x04 on hardware.
# Like Enter it is 7 bytes, so on the stock application it writes only regs
# 0x01..0x06 (Get Flash Size is 8 bytes and would reach reg 0x07).
def reconfirm []: nothing -> nothing {
  let recs = try {
    at padblcsum $FRONT_LEFT --timeout 4sec
  } catch { |e|
    error make --unspanned { msg: $"Front Left did not confirm it is in its bootloader: ($e.msg)\nIf the prober was reset, run `pad enter --confirm front-left --resume`. Otherwise run `pad id` with a finger on the pad to see what it is running." }
  }
  # Accepted: success, or status 0x05 (a bootloader that lacks the command is
  # still a bootloader answering). Any other status is refused, 0x04 above
  # all: that is what a misframed session answers to everything, and a pass
  # must not start on one.
  let line = (op-line $recs csum "AT+PADBLCSUM=09")
  let ok = ($line.result? == "ok") or ($line.result? == "status" and $line.status? == "0x05")
  if not $ok {
    error make --unspanned { msg: $"Verify Checksum \(re-confirm\): result=($line.result?) status=($line.status?). Front Left did not answer as expected; nothing further was sent. `pad exit --confirm front-left` is still allowed." }
  }
}

# Read-only: Verify Row for every row in file order, then Verify Checksum and
# Get Metadata. Lease must be held, session must be open. Prints the table and
# returns { rows, csum, meta_diffs, ok }.
def verify-pass [p: record]: nothing -> record {
  reconfirm
  let rows = (
    $p.rows | enumerate | each { |it|
      let r = $it.item
      if $it.index > 0 and ($it.index mod $LEASE_RENEW_ROWS) == 0 { renew-lease }
      let recs = try {
        at padblverify $FRONT_LEFT (hx $r.row_num) --timeout $VERIFY_TIMEOUT
      } catch { |e|
        match ($e.msg | str contains "bootloader session") {
          true => { error make --unspanned { msg: "no bootloader session: run `pad enter --confirm front-left` first" } }
          false => { error make --unspanned { msg: $"row ($r.row_num): ($e.msg)" } }
        }
      }
      let line = (op-line $recs verify $"AT+PADBLVERIFY=09,(hx $r.row_num)")
      let got = if ($line.result? == "ok") { h2i $line.cks } else { -1 }
      let want = $r.verify_cks
      let ok = ($got == $want)
      let note = match true {
        _ if $ok => ""
        _ if $r.row_num == $META_ROW and $got == (($want - 1 + 256) mod 256) => "meta differs by +1 (verification-status byte set?)"
        _ => $"result=($line.result? | default '?') status=($line.status? | default '?')"
      }
      { row: $"0x(hx $r.row_num)", want: $"0x(hx $want)", got: (if $got < 0 { "-" } else { $"0x(hx $got)" }), ok: $ok, note: $note }
    }
  )
  let bad = ($rows | where ok == false)
  $rows | where ok == false | print
  print $"rows: ($rows | length), matching: (($rows | length) - ($bad | length)), differing: ($bad | length)"

  let cs = (op-line (at padblcsum $FRONT_LEFT --timeout $VERIFY_TIMEOUT) csum "AT+PADBLCSUM=09")
  let csum = match $cs.result? {
    "ok" => $"valid=($cs.valid)"
    _ => $"status=($cs.status? | default '?') \(0x05 = command not compiled in\)"
  }
  print $"verify checksum: ($csum)"

  let md = (op-line (at padblmeta $FRONT_LEFT --timeout $VERIFY_TIMEOUT) meta "AT+PADBLMETA=09")
  let meta_row = ($p.rows | where row_num == $META_ROW | first | get data | bytes at 0..<56)
  let got_meta = ($md.data? | default "" | decode hex)
  let diffs = if ($got_meta | bytes length) != 56 {
    ["metadata reply is not 56 bytes"]
  } else {
    0..<56 | where { |i| ($got_meta | bytes at $i..<($i + 1)) != ($meta_row | bytes at $i..<($i + 1)) } | each { |i| $"0x(hx $i)" }
  }
  print $"metadata differs from row 255 at: (if ($diffs | is-empty) { 'nothing' } else { $diffs | str join ' ' })"
  {
    rows: $rows
    csum: $cs
    meta_diffs: $diffs
    ok: ($bad | is-empty)
  }
}

# ---------------------------------------------------------------- flash

# Flash every row of a Front Left image in file order, 255 last, then verify.
# Lease must be held. Never sends Exit.
def flash-run [path: path]: nothing -> nothing {
  let p = (front-left-image $path)
  reconfirm
  let size = (op-line (at padblsize $FRONT_LEFT) size "AT+PADBLSIZE=09")
  require-ok $size "Get Flash Size"
  let last = (h2i $size.last)
  print $"bootloader flash rows: first=($size.first) last=($size.last)"
  let too_high = ($p.rows | where row_num > $last)
  if ($too_high | is-not-empty) {
    error make --unspanned { msg: $"rows above the device's last row 0x(hx $last): ($too_high | get row_num | str join ' ')" }
  }

  let total = ($p.rows | length)
  for it in ($p.rows | enumerate) {
    let r = $it.item
    let tag = $"row 0x(hx $r.row_num) \(($it.index + 1)/($total)\)"
    if $it.index > 0 and ($it.index mod $LEASE_RENEW_ROWS) == 0 { renew-lease }
    let lo = ($r.data | bytes at 0..<32)
    let hi = ($r.data | bytes at 32..<64)
    let cmd = $"AT+PADBLPROG=09,(hx $r.row_num),(hx $r.verify_cks)"
    let recs = try {
      at padbldata 00 (hex $lo) | ignore
      at padbldata 20 (hex $hi) | ignore
      at padblprog $FRONT_LEFT (hx $r.row_num) (hx $r.verify_cks) --timeout $PROG_TIMEOUT
    } catch { |e|
      error make --unspanned { msg: $"($tag) failed: ($e.msg)\n($RECOVERY)" }
    }
    try {
      for op in [send prog verify] {
        require-ok (op-line $recs $op $cmd) $"op=($op)"
      }
    } catch { |e|
      error make --unspanned { msg: $"($tag) failed: ($e.msg)\n($recs | each { |l| $l | to nuon } | str join (char nl))\n($RECOVERY)" }
    }
    print $"($tag) ok"
  }

  let cs = (op-line (at padblcsum $FRONT_LEFT --timeout $VERIFY_TIMEOUT) csum "AT+PADBLCSUM=09")
  match true {
    _ if ($cs.result? == "ok") and (h2i $cs.valid) != 0 => { print "device checksum valid" }
    _ if ($cs.status? == "0x05") => { print "warning: Verify Checksum is not compiled into this bootloader (status 0x05); continuing" }
    _ => { error make --unspanned { msg: $"device reports the image checksum invalid: ($cs | to nuon)\n($RECOVERY)" } }
  }

  let v = (verify-pass $p)
  let bad = ($v.rows | where ok == false | where { |r| not ($r.note | str starts-with "meta differs") })
  if ($bad | is-not-empty) or ($v.meta_diffs | where { |o| $o != "0x11" } | is-not-empty) {
    error make --unspanned { msg: $"verification failed after flashing\n($RECOVERY)" }
  }
  print "verified; run `pad exit` to start the application"
}

# ---------------------------------------------------------------- verbs

def main []: nothing -> nothing {
  print "usage: nu toolkit/cli/fw/pad.nu <plan|selftest|id|enter|verify|flash|restore|exit|inthold|pack-minimal> ...  (see docs/pad-flasher.md)"
}

# OFFLINE: print the packets and console lines a flash of <cyacd> would use.
def "main plan" [
  image: path # image to plan, e.g. out/tp2.cyacd
]: nothing -> nothing {
  let p = (cyacd parse $image)
  if not $p.valid {
    error make --unspanned { msg: $"($image) is not a valid image: ($p.errors | str join '; ')" }
  }
  print "session packets:"
  [
    [name hex];
    [enter (hex (packet $CMD_ENTER 0x[]))]
    [size (hex (packet $CMD_GET_FLASH_SIZE 0x[00]))]
    [csum (hex (packet $CMD_VERIFY_CHECKSUM 0x[]))]
    [meta (hex (packet $CMD_GET_METADATA 0x[00]))]
    [exit (hex (packet $CMD_EXIT 0x[00]))]
  ] | print
  for r in $p.rows {
    print $"row 0x(hx $r.row_num)  verify cks 0x(hx $r.verify_cks)"
    print $"  AT+PADBLDATA=00,(hex ($r.data | bytes at 0..<32))"
    print $"  AT+PADBLDATA=20,(hex ($r.data | bytes at 32..<64))"
    print $"  AT+PADBLPROG=09,(hx $r.row_num),(hx $r.verify_cks)"
    print $"  send   (hex (send-data-packet $r.data))"
    print $"  prog   (hex (program-row-packet $r.row_num $r.data))"
    print $"  verify (hex (verify-row-packet $r.row_num))"
  }
  let n = ($p.rows | length)
  print $"($n) rows, ($n * $ROW_SIZE) bytes, estimated flash time ~(($n * $SECONDS_PER_ROW) / 60 | math round --precision 1) min \(($SECONDS_PER_ROW) s per row\), plus ~(($n * 1) / 60 | math round --precision 1) min for the verify pass"
}

# OFFLINE: check the packet encoder and the metadata builder against known vectors.
def "main selftest" []: nothing -> nothing {
  let tp2 = (cyacd parse ($ROOT | path join out tp2.cyacd))
  let row = { |n| $tp2.rows | where row_num == $n | first }
  let r74 = (do $row 74)
  let r251 = (do $row 251)
  let r255 = (do $row 255)
  let zeros = (0..<11 | each { "00" } | str join)
  let ends = { |b: binary, tail: string| (hex $b | str ends-with $tail) }

  mut checks: list<record<name: string, ok: bool>> = [
    { name: "vector enter", ok: ((hex (packet $CMD_ENTER 0x[])) == "01380000c7ff17") }
    { name: "vector exit", ok: ((hex (packet $CMD_EXIT 0x[00])) == "013b010000c3ff17") }
    { name: "vector size", ok: ((hex (packet $CMD_GET_FLASH_SIZE 0x[00])) == "0132010000ccff17") }
    { name: "vector csum", ok: ((hex (packet $CMD_VERIFY_CHECKSUM 0x[])) == "01310000ceff17") }
    { name: "vector meta", ok: ((hex (packet $CMD_GET_METADATA 0x[00])) == "013c010000c2ff17") }
    { name: "vector verify 74", ok: ((hex (verify-row-packet 74)) == "013a0300004a0078ff17") }
    { name: "vector verify 255", ok: ((hex (verify-row-packet 255)) == "013a030000ff00c3fe17") }
    { name: "vector error reply", ok: ((hex (packet 0x0A 0x[])) == "010a0000f5ff17") }
    { name: "tp2 row 74 send packet is 60 B ending e2f217", ok: (((send-data-packet $r74.data | bytes length) == 60) and (do $ends (send-data-packet $r74.data) "e2f217")) }
    { name: "tp2 row 74 program packet", ok: ((hex (program-row-packet 74 $r74.data)) == "01390e00004a004807210160ff212531816046fc17" ) }
    { name: "tp2 row 251 program packet", ok: ((hex (program-row-packet 251 $r251.data)) == $"01390e0000fb00($zeros)bdfe17") }
    { name: "tp2 row 255 program packet", ok: ((hex (program-row-packet 255 $r255.data)) == $"01390e0000ff00($zeros)b9fe17") }
    { name: "tp2 row 74 verify cks 0x27", ok: ($r74.verify_cks == 0x27) }
    { name: "tp2 row 251 verify cks 0x27", ok: ($r251.verify_cks == 0x27) }
    { name: "tp2 row 255 verify cks 0x86", ok: ($r255.verify_cks == 0x86) }
    { name: "out/tp2.cyacd sha256", ok: ((open --raw ($ROOT | path join out tp2.cyacd) | hash sha256) == $TP2_SHA256) }
  ]

  # Row 255 of every stock image, rebuilt from its application rows.
  for t in [[n entry pad]; [1 0x1351 0x12] [2 0x134D 0x22] [3 0x134D 0x32] [4 0x134D 0x42]] {
    let p = (cyacd parse ($ROOT | path join out $"tp($t.n).cyacd"))
    let built = (cyacd build-metadata $p.app_bytes --entry $t.entry --pad-id $t.pad --app-minor 0x00)
    let stock = ($p.rows | where row_num == $META_ROW | first | get data)
    $checks = ($checks | append { name: $"tp($t.n) row 255 rebuilt byte-identical", ok: ($built == $stock) })
  }

  for c in $checks {
    print $"(if $c.ok { 'PASS' } else { 'FAIL' })  ($c.name)"
  }
  let failed = ($checks | where ok == false | length)
  if $failed > 0 {
    error make --unspanned { msg: $"selftest: ($failed) check\(s\) FAILED" }
  }
  print $"selftest: all ($checks | length) checks passed"
}

# Read a pad's registers 0x00..0x1f (read-only; any address 08..0b) and classify its firmware.
def "main id" [
  addr: string = "09" # 7-bit address in hex: 08 S-L, 09 F-L, 0a F-R, 0b S-R
]: nothing -> record {
  # Each console call costs one to two seconds, and the read needs 1.5 s of lease left.
  with-lease 10000 { read-id $addr }
}

# Front Left: write the 0xAA bootloader entry (unless --resume), send Enter, print identity and flash size.
def "main enter" [
  --confirm: string # must be "front-left"
  --resume          # the pad is already in its bootloader: only send Enter
]: nothing -> nothing {
  require-confirm $confirm
  with-lease $LEASE_MS {
    let params = if $resume { [$FRONT_LEFT resume] } else { [$FRONT_LEFT] }
    let recs = (at padblenter ...$params --timeout 4sec)
    let line = (op-line $recs enter "AT+PADBLENTER=09")
    # The stock bootloader has refused every Enter after its first with an
    # error status. On a resume that reply still shows a bootloader at the
    # address, and the prober then lets Get Flash Size confirm the session by
    # the Front Left row range.
    let refused = ($resume and $line.result? == "status")
    if not $refused { require-ok $line "Enter Bootloader" }
    let size = (op-line (at padblsize $FRONT_LEFT) size "AT+PADBLSIZE=09")
    require-ok $size "Get Flash Size"
    if $refused {
      if $size.first != "0x004a" or $size.last != "0x00ff" {
        error make --unspanned { msg: $"Enter was refused \(status ($line.status?)\) and the flash rows are ($size.first)..($size.last), not Front Left's 0x004a..0x00ff. Session not opened; `pad exit --confirm front-left` is still allowed." }
      }
      print $"Enter refused \(status ($line.status?)\); session confirmed by the flash row range ($size.first)..($size.last), not by the silicon id."
    } else {
      print ($line | select status silicon rev blver | merge ($size | select first last))
    }
    print "bootloader session open. Do not power-cycle or exit with a partial image."
  }
}

# Read-only: compare every row of <cyacd> on the pad with the file (needs an open session).
def "main verify" [
  image: path # image to compare, e.g. out/tp2.cyacd
]: nothing -> nothing {
  let p = (cyacd parse $image)
  if not $p.valid {
    error make --unspanned { msg: $"($image) is not a valid image: ($p.errors | str join '; ')" }
  }
  let v = (with-lease $LEASE_MS { verify-pass $p })
  if not $v.ok { error make --unspanned { msg: "verify: rows differ (see table above); do not write, exit or power-cycle until understood" } }
}

# WRITES Front Left's flash: program every row of <cyacd>, then verify. Never exits.
def "main flash" [
  image: path       # Front Left image (pad id 0x22)
  --confirm: string # must be "front-left"
]: nothing -> nothing {
  require-confirm $confirm
  with-lease $LEASE_MS { flash-run $image }
}

# WRITES Front Left's flash: reflash the stock out/tp2.cyacd (checked by sha256).
def "main restore" [
  --confirm: string # must be "front-left"
]: nothing -> nothing {
  require-confirm $confirm
  let path = ($ROOT | path join out tp2.cyacd)
  let sha = (open --raw $path | hash sha256)
  if $sha != $TP2_SHA256 {
    error make --unspanned { msg: $"($path) sha256 is ($sha), expected ($TP2_SHA256). Refusing to restore from it." }
  }
  with-lease $LEASE_MS { flash-run $path }
}

# Leave the bootloader (it validates, then runs the application) and read the pad's identity back.
def "main exit" [
  --confirm: string # must be "front-left"
]: nothing -> record {
  require-confirm $confirm
  print "Rest a finger on Front Left so the application can be seen to run."
  with-lease 30000 {
    let line = (op-line (at padblexit $FRONT_LEFT) exit "AT+PADBLEXIT=09")
    require-ok $line "Exit Bootloader"
    sleep 2sec
    read-id $FRONT_LEFT
  }
}

# Hold Front Left's INT line (PB3) low: the custom image's second escape into the bootloader.
def "main inthold" [
  --ms: int = 10000 # 1000..10000; the pin escape needs about 1 s, its real timing is unmeasured
]: nothing -> any {
  if $ms < 1000 or $ms > 10000 {
    error make --unspanned { msg: "--ms must be 1000..10000" }
  }
  fw probe padinthold $FRONT_LEFT ($ms | into string) --timeout (($ms * 1ms) + 2sec)
}

# OFFLINE: build the minimal Front Left image and pack it as target/padfw/tp2-minimal.cyacd.
def "main pack-minimal" [
  --out: path = "target/padfw/tp2-minimal.cyacd" # relative paths are under the repo root; never under out/
]: nothing -> record {
  let dest = ($ROOT | path join $out | path expand)
  if ($dest | str starts-with $"($ROOT | path join out)(char path_sep)") {
    error make --unspanned { msg: "pack-minimal never writes under out/" }
  }
  mkdir ($dest | path dirname)
  let crate = ($ROOT | path join crates hhkb-studio-re-tp)
  cd $crate
  hide-env --ignore-errors CARGO_PROFILE_DEV_CODEGEN_BACKEND CARGO_PROFILE_TEST_CODEGEN_BACKEND
  # The target directory is named, so the ELF packed is the one just built
  # whatever CARGO_TARGET_DIR or the user's cargo config says.
  let target = ($crate | path join target)
  ^cargo build --release --target thumbv6m-none-eabi --target-dir $target --no-default-features --features f-l,minimal
  let elf = ($target | path join thumbv6m-none-eabi release hhkb-studio-re-tp)
  let res = (cyacd pack-elf $elf $dest --pad-id 0x22 --app-minor 0xE1)
  print $res
  $res
}
