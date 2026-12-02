# Firmware flashing through PFU's HID firmup path: the STM32 app region is
# replaced through PFU's own bootloader, reversibly. `hhkb-studio-re-flasher` (crates/hhkb-studio-re-flasher/) does
# the HID I/O; this module owns device state, the image inventory, and the
# prober's AT console. Nothing writes without an explicit `flash`/`restore`, and
# `restore` always brings the keyboard back to stock through the same path.

use elevate.nu *
use pack.nu pack-elf

const ROOT = path self ../..
const LOCAL_BIN = path self ../../target/release/hhkb-studio-re-flasher
const APP_ID = "04FE:0016"   # as sysfs spells it (uppercase hex)
const BOOT_ID = "04FE:0015"
const RUNTIME_UDEV_RULE = "/run/udev/rules.d/70-hhkb-studio-re-tmp.rules"
const UDEV_RULES = '# HHKB Studio application mode: VIA raw HID + firmup entry (0B 02)
SUBSYSTEM=="hidraw", ATTRS{idVendor}=="04fe", ATTRS{idProduct}=="0016", MODE="0660", TAG+="uaccess"
# PFU HID bootloader (firmup target): FirmupStart/Send/End
SUBSYSTEM=="hidraw", ATTRS{idVendor}=="04fe", ATTRS{idProduct}=="0015", MODE="0660", TAG+="uaccess"
# STM32 ROM DFU bootloader
SUBSYSTEM=="usb", ATTRS{idVendor}=="0483", ATTRS{idProduct}=="df11", MODE="0660", TAG+="uaccess"
# hhkb-studio-re-prober / hhkb-studio-re-rmk USB CDC AT console
SUBSYSTEM=="tty", ATTRS{idVendor}=="1209", ATTRS{idProduct}=="0001", MODE="0660", TAG+="uaccess"
'

# Known images: name -> (path under the repo root, one-line note).
const IMAGES = [
  [name path note];
  [stock    "out/mcu-stock.bin"          "stock MCU app, reflash restores the keyboard"]
  [zerotail "out/mcu-stock-zerotail.bin" "stock code with 4 trailer bytes zeroed, trailer-check probe"]
  [prober   "out/hhkb-studio-re-prober.bin"      "diagnostic firmware on a USB serial port"]
  [rmk      "out/hhkb-studio-re-rmk.bin"         "wired-only RMK keyboard"]
  [rmk-next "out/hhkb-studio-re-rmk.next.bin"    "RMK + AT console (not yet flashed)"]
]

# ---------------------------------------------------------------- helpers

# Resolve an image name or .bin path to an absolute path.
def resolve-image [name: string]: nothing -> string {
  let hit = ($IMAGES | where name == $name)
  let rel = if ($hit | is-not-empty) { $hit | first | get path } else { $name }
  let abs = if ($rel | path type) == "file" { $rel | path expand } else { [$ROOT $rel] | path join }
  if not ($abs | path exists) {
    error make --unspanned { msg: $"image not found: ($name) \(($abs)\). Run `toolkit fw build`, or pass a .bin path." }
  }
  $abs
}

# Resolve hhkb-studio-re-flasher: local workspace release build first, then PATH.
def flasher-bin []: nothing -> string {
  if ($LOCAL_BIN | path exists) { return ($LOCAL_BIN | into string) }
  let on_path = (which hhkb-studio-re-flasher | get path.0?)
  if $on_path != null { return ($on_path | into string) }
  error make --unspanned { msg: "hhkb-studio-re-flasher not found. Build with `cargo build --release` or install via the flake." }
  ""
}

# Every 04fe hidraw interface, read from sysfs (no privilege needed).
def hid-interfaces []: nothing -> table {
  glob "/sys/class/hidraw/hidraw*" | sort | each { |sys|
    let id = ($sys | path join device | path expand | path basename) # 0003:04FE:0016.000E
    let parts = ($id | split row ":")
    let vidpid = if ($parts | length) >= 3 { $"($parts.1):($parts.2 | split row '.' | first)" } else { "" }
    let desc = (open --raw ($sys | path join device report_descriptor) | into binary | bytes at 0..2 | encode hex --lower)
    ({ node: $"/dev/($sys | path basename)", id: $vidpid, desc: $desc })
  } | where id =~ "04FE"
}

# ST's ROM bootloader on USB (0483:df11). SW1, under the space bar, drives
# NRST and BOOT0: a tap resets into the installed firmware; held for ~5 s it
# boots the ROM, because the reset ends on its own after ~3 s while BOOT0 is
# still held high.
def rom-dfu []: nothing -> bool {
  # Not `glob`: it does not follow the symlinks under /sys/bus/usb/devices.
  ls /sys/bus/usb/devices | get name | any { |dir|
    let vid = ($dir | path join idVendor)
    ($vid | path exists) and (open --raw $vid | str trim) == "0483" and (open --raw ($dir | path join idProduct) | str trim) == "df11"
  }
}

# The AT console's serial port(s) of our images, by their stable by-id names:
# the prober ("HHKB Studio prober") or RMK with the console ("HHKB Studio (RMK)").
def console-ports [image: string]: nothing -> list<string> {
  let pattern = match $image {
    "prober" => "/dev/serial/by-id/*HHKB_Studio_prober*"
    "rmk" => "/dev/serial/by-id/*HHKB_Studio__RMK_*"
  }
  glob $pattern
}

# "application" | "bootloader" | "prober" | "rmk" | "rom-dfu" | "absent".
def device-mode []: nothing -> string {
  let ifs = (hid-interfaces)
  match true {
    _ if ($ifs | where id == $APP_ID and desc == "0660ff" | is-not-empty) => "application"
    _ if ($ifs | where id == $BOOT_ID and desc == "0600ff" | is-not-empty) => "bootloader"
    _ if (console-ports "prober" | is-not-empty) => "prober"
    _ if (console-ports "rmk" | is-not-empty) => "rmk"
    _ if (rom-dfu) => "rom-dfu"
    _ => "absent"
  }
}

# Size, packet count and additive checksum, from `hhkb-studio-re-flasher dry-run`.
def image-stats [abs: string]: nothing -> record {
  let bin = (try { flasher-bin } catch { return { bytes: null, packets: null, cksum: null } })
  let out = (^$bin dry-run $abs | complete)
  if $out.exit_code != 0 { return { bytes: null, packets: null, cksum: null } }
  let lines = ($out.stdout | lines)
  {
    bytes: ($lines | parse --regex 'image size\s*:\s*(?<n>\d+)' | get n.0? | into int)
    packets: ($lines | parse --regex 'packets\s*:\s*(?<n>\d+)' | get n.0? | into int)
    cksum: ($lines | parse --regex 'total checksum\s*:\s*(?<c>0x[0-9A-Fa-f]+)' | get c.0?)
  }
}

# The AT console's serial port: the prober's, or RMK's console interface.
def console-port []: nothing -> string {
  let p = (console-ports "prober" | append (console-ports "rmk"))
  if ($p | is-empty) {
    error make --unspanned { msg: "no AT console port. Flash the prober or RMK; `toolkit fw status` should show device: prober or rmk." }
  }
  $p | first
}

# Parse one "+TAG: key=value ..." AT reply line into a record.
def parse-at [line: string]: nothing -> record {
  let m = ($line | parse --regex '^\+(?<tag>[A-Za-z0-9]+): (?<body>.*)$')
  if ($m | is-empty) { return { tag: "?" raw: $line } }
  $m.body.0 | split row ' ' | where ($it | str contains '=')
  | reduce --fold { tag: $m.tag.0 } { |tok, acc|
      let kv = ($tok | split row '='); $acc | upsert $kv.0 ($kv | skip 1 | str join '=')
    }
}

# ------------------------------------------------------------------ verbs

# Device HID interfaces and the current mode.
export def info []: nothing -> nothing {
  hid-interfaces | each { |i|
    let tag = match true {
      _ if $i.id == $APP_ID and $i.desc == "0660ff" => "app raw-HID (firmup entry)"
      _ if $i.id == $BOOT_ID and $i.desc == "0600ff" => "PFU HID bootloader"
      _ => ""
    }
    ({ node: $i.node, id: $i.id, desc: $i.desc, role: $tag })
  } | print
  print $"mode: (device-mode)"
}

# The flashable images with their size, packet count and additive checksum.
export def images []: nothing -> table {
  $IMAGES | insert present { |r| ([$ROOT $r.path] | path join | path exists) }
  | insert stats { |r|
      let abs = ([$ROOT $r.path] | path join)
      if ($abs | path exists) { image-stats $abs } else { { bytes: null, packets: null, cksum: null } }
    }
  | each { |r| { name: $r.name, present: $r.present, bytes: $r.stats.bytes, packets: $r.stats.packets, cksum: $r.stats.cksum, note: $r.note } }
}

# Dry-run a flash: the exact report plan, no device I/O.
export def plan [image: string]: nothing -> nothing {
  let bin = (flasher-bin)
  ^$bin dry-run (resolve-image $image)
}

# Unpack a PFU firmware container (PD-ID100_*.bin) into out/ (or --out-dir):
# mcu-stock.bin, bt.bin, and tp1.cyacd..tp4.cyacd.
export def unpack [
  container: path
  --out-dir: path
]: nothing -> nothing {
  let bin = (flasher-bin)
  let dest = ($out_dir | default ($ROOT | path join out))
  ^$bin unpack $container $dest
}

# Build and package both STM32 firmware images into out/.
export def build []: nothing -> nothing {
  let target = "thumbv7em-none-eabihf"
  let manifest = ($ROOT | path join Cargo.toml)
  let out_dir = ($ROOT | path join out)
  ^cargo build --manifest-path $manifest --release --target $target -p hhkb-studio-re-prober -p hhkb-studio-re-rmk
  mkdir $out_dir
  for image in [hhkb-studio-re-prober hhkb-studio-re-rmk] {
    let elf = ($ROOT | path join target $target release $image)
    let bin = ($out_dir | path join $"($image).bin")
    pack-elf $elf $bin
    # Same checksum file the Nix build writes, so a tracked one never goes stale.
    $"(open --raw $bin | hash sha256)  ($image).bin\n" | save --force $"($bin).sha256"
  }
  print ""
  images | print
}

# Flash an image (name or path). WRITES to the keyboard.
export def flash [image: string]: nothing -> nothing {
  let bin = (flasher-bin)
  let tool = (elevator)
  let abs = (resolve-image $image)
  let before = (device-mode)
  if $before == "absent" {
    error make --unspanned { msg: "keyboard not found on USB. Check the cable (data), power switch, latches." }
  }
  print $"Flashing ($image) from ($before) mode. This writes to the keyboard."
  run-external ...(elevated $tool [$bin flash-mcu $abs "--execute"])
  print "Then: toolkit fw status"
}

# Reflash stock to restore the keyboard.
export def restore []: nothing -> nothing {
  flash stock
}

# Device mode, the image inventory, and the suggested next step.
export def status []: nothing -> nothing {
  let mode = (device-mode)
  print $"device: (ansi attr_bold)($mode)(ansi reset)"
  images | print
  let next = match $mode {
    "application" => "ready to flash; run `toolkit fw flash <name>` or `toolkit fw plan <name>` first"
    "bootloader" => "in PFU bootloader; `toolkit fw flash <name>` writes from here, `toolkit fw restore` for stock"
    "rom-dfu" => "in ST's ROM DFU bootloader; tap SW1 under the space bar (< 1 s) to reset into the installed firmware"
    "rmk" => "RMK running, AT console on its serial port; run `toolkit fw probe info|dump ...` or `toolkit fw probe boot`"
    "prober" => "hhkb-studio-re-prober running; run `toolkit fw probe info|matrix|dump ...` or `toolkit fw probe boot`"
    _ => "keyboard absent; check data cable, power switch, and latches"
  }
  print $"next: ($next)"
}

# Talk to the AT console (the prober, or RMK's console) over USB serial: verb,
# then params. Returns parsed records; raises on the prober's ERROR line.
export def probe [
  ...args: string
  --out: path
  --timeout: duration = 2sec
  --rawlines
  --autolease
]: nothing -> any {
  if ($args | is-empty) {
    error make --unspanned { msg: "usage: toolkit fw probe <verb> [params...]  e.g. info, i2clease 10000, scan PB7 PB6, boot" }
  }
  let tl = (elevator)
  let port = (console-port)
  # The serial I/O below discards stty's errors, so a port we cannot open would
  # read as an empty reply: check access first.
  if $tl == "" and (^test -r $port -a -w $port | complete).exit_code != 0 {
    error make --unspanned { msg: $"no read/write access to ($port | path expand). Run `toolkit --elevate <tool> fw access` \(until reboot\), add a udev uaccess rule, join dialout, or set: toolkit --elevate <tool>" }
  }
  let verb = ($args.0 | str uppercase)
  let params = ($args | skip 1)
  let cmd = if ($params | is-empty) { $"AT+($verb)" } else { $"AT+($verb)=($params | str join ',')" }

  let secs = ([(($timeout / 1sec) | into int) 1] | math max | into string)
  # One fd opened read-write for the whole exchange, so no reply bytes are lost
  # between the write and the read. `awk` reads the port itself, so the call
  # returns as soon as OK/ERROR arrives; `timeout` is the backstop (matrix/watch
  # never send OK), and a command it had to cut is stopped with a newline.
  # Under run0 the shell is a session leader with no terminal, so opening the
  # port makes it the controlling terminal: `--foreground` keeps the reader in
  # the foreground group, or the kernel stops it on its first read (SIGTTIN)
  # and the reply is lost.
  let io = 'stty -F "$1" raw -echo clocal 115200 2>/dev/null; exec 3<>"$1"; printf "%s\r" "$2" >&3; timeout --foreground "$3" awk "BEGIN{done=0} {sub(/\r\$/,\"\")} /^OK\$/{print; done=1; exit 0} /^ERROR/{print; done=1; exit 0} {print; fflush()} END{if(!done) exit 42}" <&3; if [ $? -ne 0 ]; then printf "\n" >&3; timeout --foreground 0.2 cat <&3 >/dev/null 2>&1; fi'

  if $autolease {
    # The lease call is given `lease_call_s` at most. The lease covers the main
    # command plus that call, 2 s of margin and the device's stretch budget
    # (a watch stops once less than its own T_op, about 1.3 s, is left), so a
    # watch ends by the host newline (exit 42), not by lease_expired.
    let lease_call_s = 1
    let lease_ms = (($secs | into int) * 1000) + ($lease_call_s * 1000) + 2000 + 1300
    let lease_resp = (run-external ...(elevated $tl [sh -c $io sh $port $"AT+I2CLEASE=($lease_ms)" ($lease_call_s | into string)]) | complete | get stdout | lines)
    let lease_err = ($lease_resp | where ($it | str starts-with 'ERROR') | get 0?)
    if $lease_err != null {
      error make --unspanned { msg: $"prober autolease failed: ($lease_err)" }
    }
  }

  let resp = (try {
    let r = (run-external ...(elevated $tl [sh -c $io sh $port $cmd $secs]) | complete | get stdout | lines)
    if $autolease {
      run-external ...(elevated $tl [sh -c $io sh $port "AT+I2CLEASE=0" "1"]) | complete | ignore
    }
    $r
  } catch { |e|
    if $autolease {
      run-external ...(elevated $tl [sh -c $io sh $port "AT+I2CLEASE=0" "1"]) | complete | ignore
    }
    error make --unspanned { msg: $e.msg }
  })

  if ($resp | is-empty) {
    error make --unspanned { msg: $"no reply from the prober to ($cmd) within ($secs) s. Power-cycle the keyboard: unplug, batteries out, 5 s, replug." }
  }
  let term = ($resp | enumerate | where { |r| $r.item == 'OK' or ($r.item | str starts-with 'ERROR') } | get 0?)
  let data = if ($term | is-empty) { $resp } else { $resp | first $term.index }
  let is_err = (if ($term | is-empty) { false } else { $term.item | str starts-with 'ERROR' })
  if $is_err { error make --unspanned { msg: $"prober (($cmd)): ($term.item)" } }
  # A command that always ends with OK or ERROR and did not: the reply was cut
  # by the timeout and must not pass for a complete one. Stream commands
  # (matrix, the watches, LED tests) end by timeout and are exempt.
  let always_ends = ($verb in [INFO HELP DUMP I2CLEASE SCAN READ WRRD PADSTAT PADZONE BTSTAT PADID PADINTHOLD BTQ BTSEND BTLISTEN]) or ($verb | str starts-with 'PADBL')
  if ($term | is-empty) and $always_ends {
    error make --unspanned { msg: $"($cmd): the reply did not end within ($secs) s \(got ($resp | length) lines\). Raise --timeout." }
  }

  if $out != null {
    let hex = ($data | where ($it | str starts-with '+DUMP:')
      | each { |l| $l | parse --regex '\+DUMP: \w+ (?<h>[0-9a-f]+)' | get h.0? | default '' } | str join)
    let bytes = ($hex | decode hex)
    # The device ends a dump with its own length and CRC-32. A dump that does
    # not match them is not saved: a short or corrupt image must never pass
    # for a backup.
    let crc_line = ($data | where ($it | str starts-with '+CRC:') | get 0?)
    if $crc_line == null {
      error make --unspanned { msg: $"($cmd): no +CRC line; the dump is incomplete and was not saved" }
    }
    let want = ($crc_line | parse --regex 'crc32=(?<crc>[0-9a-f]{8}) len=(?<len>[0-9a-f]+)' | get 0)
    let want_len = ($want.len | into int --radix 16)
    if ($bytes | bytes length) != $want_len {
      error make --unspanned { msg: $"($cmd): got (($bytes | bytes length)) bytes, the device sent ($want_len); not saved" }
    }
    # gzip's trailer carries the same CRC-32, little-endian, 8 bytes from the end.
    let gz = ($bytes | ^gzip -c | into binary | collect)
    let n = ($gz | bytes length)
    let got = ($gz | bytes at ($n - 8)..($n - 5) | bytes reverse | encode hex --lower)
    if $got != $want.crc {
      error make --unspanned { msg: $"($cmd): CRC-32 is ($got), the device computed ($want.crc); not saved" }
    }
    $bytes | save --raw --force $out
    print $"wrote ($want_len) bytes to ($out)  \(crc32 ($got) verified\)"
    return
  }
  if $rawlines { return $data }

  let records = ($data | where ($it | str starts-with '+') | each { |l| parse-at $l })
  let tags = ($records | get tag | uniq)
  if ($tags | length) == 1 {
    let keys = ($records | each { |r| $r | columns | where $it != 'tag' } | flatten)
    if ($keys | length) == ($keys | uniq | length) {
      return ($records | reduce --fold { tag: $tags.0 } { |r, acc| $acc | merge ($r | reject tag) })
    }
  }
  $records
}

# ---------------------------------------------------------------- access

# Grant (or --remove) temporary udev uaccess rules under /run/udev/rules.d/ so
# the current session can talk to the Studio's HID, DFU, and CDC-ACM interfaces
# without elevation until the next reboot. Uses the global --elevate tool.
export def access [--remove]: nothing -> nothing {
  let tl = (elevator)
  if $tl == "" and (^id -u | str trim) != "0" {
    error make --unspanned { msg: $"writing ($RUNTIME_UDEV_RULE) requires root. Pass --elevate <(elevators | str join '|')>, e.g.: toolkit --elevate sudo fw access" }
  }

  let udevadm = (which udevadm | where type == "external" | get path.0?)
  if $udevadm == null {
    error make --unspanned { msg: "udevadm is not on PATH." }
  }

  if $remove {
    # `rm` is found by the elevated shell: `which rm` here answers with
    # Nushell's built-in only, and /bin/rm does not exist on NixOS.
    let rm_bin = "rm"
    let script = '"$1" -f "$2" && "$3" control --reload-rules && "$3" trigger --subsystem-match=tty --subsystem-match=hidraw --subsystem-match=usb'
    run-external ...(elevated $tl [sh -c $script sh $rm_bin $RUNTIME_UDEV_RULE $udevadm])
    print $"removed ($RUNTIME_UDEV_RULE) and reloaded udev"
    return
  }

  let install_bin = (which install | where type == "external" | get path.0?)
  if $install_bin == null {
    error make --unspanned { msg: "install is not on PATH." }
  }

  let tmp = (^mktemp --suffix .rules | str trim)
  $UDEV_RULES | save --raw --force $tmp
  let script = '"$1" -D -m 0644 "$2" "$3" && "$4" control --reload-rules && "$4" trigger --subsystem-match=tty --subsystem-match=hidraw --subsystem-match=usb'
  try {
    run-external ...(elevated $tl [sh -c $script sh $install_bin $tmp $RUNTIME_UDEV_RULE $udevadm])
    rm -f $tmp
  } catch { |e|
    rm -f $tmp
    error make --unspanned { msg: $e.msg }
  }
  print $"installed ($RUNTIME_UDEV_RULE) \(active until next reboot\)"
}

# ---------------------------------------------------------------- console

def pick-image [tool: string]: nothing -> any {
  let shown = if $tool == "" { "none" } else { $tool }
  let picked = (
    images | insert flash { "Enter to flash" }
    | tui label --titlebar $"HHKB Studio firmware   device: (device-mode)   elevate: ($shown)"
    | tui table --columns [name present bytes packets cksum note]
    | tui label --status "Enter: flash highlighted image   q: quit   (stock = restore)"
    | tui run --refresh 1sec { images }
  )
  if $picked.action == "submit" { $picked.selected.name } else { null }
}

# Pick an image from the live inventory and flash it; loops until quit.
export def console []: nothing -> nothing {
  flasher-bin | ignore
  let tool = (elevator)
  loop {
    let name = (pick-image $tool)
    if $name == null { break }
    print $"(ansi attr_bold)flash ($name)(ansi reset)"
    let outcome = try { flash $name; "ok" } catch { |e| $e.msg }
    if $outcome != "ok" { print $"(ansi red_bold)($outcome)(ansi reset)" }
    input "Enter to return to the images: " | ignore
  }
}
