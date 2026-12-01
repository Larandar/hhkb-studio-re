# Phase A runbook: bootloader entry and read-only flash backup, A1 to A7. Each
# step runs its commands unchanged, writes its outputs to run1/, and stops
# where the runbook says stop.
#
# Never in Phase A: dfu-util -D, :force, :unprotect, :mass-erase, HID 0B 02.
#
# On this unit A5 is refused: the flash is RDP level 1. The bootloader was
# dumped through the prober instead (`toolkit fw probe dump`).

use elevate.nu *

const ROOT = path self ../..

const STUDIO = "04fe:0016"
const ST_DFU = "0483:df11"
const BACKUP = "studio-flash-full.bin"
const FLASH_BYTES = 262144
const CAPTURE = "session.pcapng"
const CAPTURE_JOB = "studio-capture"

const FW = "PD-ID100_B009_US.bin"
const FW_URL = "https://origin.pfultd.com/downloads/hhkbstudio/fw/PD-ID100_B009_US.bin"
# MAIN payload without the DFU suffix; it starts after the 16-byte section header.
const APP_START = 0x10
const APP_BYTES = 0x16a38

# hidraw needs one descriptor for write and read, with a timeout: Python.
# Report number 0, then VIA command 01 padded to a 32-byte report.
const VIA_PROBE = '
import os, sys, select
fd = os.open(sys.argv[1], os.O_RDWR)
os.write(fd, bytes([0x00, 0x01]) + bytes(31))
r, _, _ = select.select([fd], [], [], 2)
print(os.read(fd, 64).hex(" ") if r else "no reply")
'

# Report number 0, then 0B 01 padded to a 32-byte report.
const SEND_0B01 = '
import sys
open(sys.argv[1], "wb", buffering=0).write(bytes([0x00, 0x0b, 0x01]) + bytes(30))
'

# ---------------------------------------------------------------- helpers

# run1/ under the repo root, created on first use.
def run-dir []: nothing -> string {
  let dir = ($ROOT | path join run1)
  mkdir $dir
  $dir
}

# Abort the current step. Every runbook stop condition goes through here.
def stop [msg: string] {
  error make --unspanned { msg: $"STOP: ($msg)" }
}

# Run an external command and fail on a nonzero exit. The command is a list so
# that its flags are never parsed as ours.
def checked [argv: list<string>, --elevate: string = ""]: nothing -> record {
  let full = (elevated $elevate $argv)
  let result = (run-external ...$full | complete)
  if $result.exit_code != 0 {
    stop $"`($full | str join ' ')` exited with ($result.exit_code): ($result.stderr | str trim)"
  }
  $result
}

# Two-button dialog. The first button has the focus, so it is the safe one.
def confirm [question: string, yes: string]: nothing -> bool {
  let answer = (tui label $question | tui button "Cancel" | tui button $yes | tui run --dialog --size [64 8])
  $answer.action == "submit" and $answer.selected == $yes
}

def have [name: string]: nothing -> bool {
  run-dir | path join $name | path exists
}

# Text of an output file, or "" when the step has not produced it.
def artefact [name: string]: nothing -> string {
  if (have $name) { open --raw (run-dir | path join $name) | decode utf-8 } else { "" }
}

def on-bus [id: string]: nothing -> bool {
  (^lsusb "-d" $id | complete).exit_code == 0
}

# Every hidraw node with its HID id and the first three descriptor bytes.
def hidraw-nodes []: nothing -> list<any> {
  glob "/sys/class/hidraw/hidraw*" | sort | each { |sys|
    {
      node: $"/dev/($sys | path basename)"
      id: ($sys | path join device | path expand | path basename)
      descriptor: (
        open --raw ($sys | path join device report_descriptor)
        | into binary
        | bytes at 0..2
        | encode hex --lower
      )
    }
  }
}

def capture-jobs []: nothing -> list<any> {
  job list | where { |j| ($j.description? | default "") == $CAPTURE_JOB }
}

# Start dumpcap on the Studio's bus as a background job of this nu process.
export def capture-start [tool: string] {
  let dir = (run-dir)
  if (capture-jobs | is-not-empty) {
    stop "the capture is already running."
  }
  let buses = (artefact lsusb.txt | parse --regex 'Bus (?<bus>\d+) Device' | get bus | uniq)
  if ($buses | length) != 1 {
    stop "no single bus number in lsusb.txt, run the observe step first."
  }
  let bus = ($buses | first | into int)
  if (have $CAPTURE) {
    stop $"($CAPTURE) exists, move it aside first."
  }

  if not ("/sys/module/usbmon" | path exists) {
    if $tool == "" {
      stop "usbmon is not loaded and loading it needs root: set `toolkit --elevate <tool>`."
    }
    checked ["modprobe" "usbmon"] --elevate $tool | ignore
  }

  # A job has no clean way to ask for a password. sudo can be authenticated
  # here in the foreground; for the others, answer the prompt if one appears.
  match $tool {
    "" => {}
    "sudo" => { checked ["sudo" "-v"] | ignore }
    _ => { print $"Starting dumpcap through ($tool); authenticate if asked." }
  }
  let log = ($dir | path join dumpcap.log)
  let file = ($dir | path join $CAPTURE)
  # dumpcap drops every capability once the interface is open, so even as root
  # it opens the output file as "other". Create it here, ours and writable to
  # it; capture-stop makes it private again.
  touch $file
  ^chmod "0666" $file
  let cmd = (elevated $tool ["dumpcap" "-q" "-i" $"usbmon($bus)" "-w" $file])
  job spawn --description $CAPTURE_JOB {
    let result = (run-external ...$cmd | complete)
    $"($result.stdout)($result.stderr)" | save --force $log
  } | ignore

  # Wait for dumpcap to write the file header, or for the job to end.
  let written = { (ls $file | first | get size) > 0b }
  for attempt in 1..120 {
    if (do $written) or (capture-jobs | is-empty) {
      break
    }
    sleep 500ms
  }
  if (capture-jobs | is-empty) {
    if not (do $written) { rm $file }
    stop $"dumpcap exited: (artefact dumpcap.log | str trim)"
  }
  if not (do $written) {
    stop $"dumpcap has not written to ($CAPTURE) after 60 s."
  }
  print $"Capturing usbmon($bus) to run1/($CAPTURE)."
}

# Stop the capture. SIGINT lets dumpcap close the file cleanly; killing the
# job alone would not.
export def capture-stop [tool: string] {
  if (capture-jobs | is-empty) {
    return
  }
  let pkill = (elevated $tool ["pkill" "-INT" "-f" $"dumpcap .*($CAPTURE)"])
  run-external ...$pkill | complete | ignore
  sleep 1sec
  capture-jobs | each { |j| job kill $j.id } | ignore
  ^chmod "0600" (run-dir | path join $CAPTURE)
  print $"Capture stopped: run1/($CAPTURE)."
}

# ------------------------------------------------------------------ steps

# A1. Observe. Expected: one 04fe:0016, bcdDevice 2.24, five HID interfaces.
export def observe [] {
  let tool = (elevator)
  cd (run-dir)

  let found = (^lsusb "-d" $STUDIO | complete)
  if $found.exit_code != 0 or ($found.stdout | str trim | is-empty) {
    stop $"($STUDIO) not on the bus. Check cable \(data\), power switch, J4, latches."
  }
  $found.stdout | save --force lsusb.txt
  print ($found.stdout | str trim)

  # Some descriptors only read as root. A failure here is recorded, not fatal.
  let verbose = (run-external ...(elevated $tool ["lsusb" "-v" "-d" $STUDIO]) | complete)
  $"($verbose.stdout)($verbose.stderr)" | save --force lsusb-v.txt

  let summary = (
    $verbose.stdout
    | lines
    | where $it =~ 'bcdDevice|bNumInterfaces|bInterfaceNumber|bInterfaceClass|bInterfaceProtocol'
    | str trim
  )
  print ($summary | str join "\n")
  print ""
  print "Expected: bcdDevice 2.24, bNumInterfaces 5."
  print "Now check by hand: a few keys, the stick, one gesture pad, the mouse buttons."
}

# A2. USB capture, standalone form: holds the terminal until Enter. The console
# starts and stops the same capture in the background instead.
export def capture [] {
  let tool = (elevator)
  capture-start $tool
  input "Leave this running through A3 to A6. Press Enter to stop: " | ignore
  capture-stop $tool
}

# A3. Find the raw HID interface (descriptor starts 06 60 ff) and send the
# harmless VIA command 01. Expected reply: 01 00 09 ...
export def probe [] {
  let tool = (elevator)
  cd (run-dir)

  let nodes = (hidraw-nodes)
  $nodes
  | each { |n| $"($n.node)  ($n.id)  ($n.descriptor)" }
  | str join "\n"
  | save --force hidraw.txt
  print $nodes

  # 06 31 ff on the same device is the QMK console: not that one.
  let raw = ($nodes | where id =~ $"\(?i\)($STUDIO)" and descriptor == "0660ff")
  if ($raw | length) != 1 {
    stop $"expected exactly one ($STUDIO) node starting 06 60 ff, found ($raw | length)."
  }
  let node = $raw.0.node
  $node | save --force hidraw-node.txt
  print $"Raw HID node: ($node)"

  let reply = (checked ["python3" "-c" $VIA_PROBE $node] --elevate $tool | get stdout | str trim)
  $reply | save --force via-reply.txt
  print $reply

  if not ($reply | str starts-with "01 00 09") {
    stop "reply is not '01 00 09 ...'. Record it; do not go on to A4."
  }
  print "OK: VIA protocol 9. Ready for A4."
}

# A4. Send VIA 0B 01 (reboot to ST ROM DFU).
# Expected: 04fe:0016 disappears, 0483:df11 appears. Never sends 0B 02.
export def bootloader [] {
  let tool = (elevator)
  cd (run-dir)

  if not (artefact via-reply.txt | str starts-with "01 00 09") {
    stop "A3 has not passed."
  }
  let node = (artefact hidraw-node.txt | str trim)
  if not ($node | path exists) {
    stop $"($node) is gone, run the probe step again."
  }

  if not (confirm $"Send 0B 01 to ($node)? Batteries out, capture running." "Send 0B 01") {
    stop "not sent."
  }

  checked ["python3" "-c" $SEND_0B01 $node] --elevate $tool | ignore
  sleep 2sec

  let after = (checked ["lsusb"] | get stdout)
  $after | save --force lsusb-after.txt
  print ($after | lines | where $it =~ $"($STUDIO)|($ST_DFU)" | str join "\n")

  match true {
    _ if ($after | str contains $ST_DFU) => { print "OK: in ST ROM DFU. Go on to A5." }
    _ if ($after | str contains $STUDIO) => {
      stop $"still \(or again\) ($STUDIO), not accepted as a bootloader request. Keep the capture."
    }
    _ => { stop "device gone and nothing returned. Unplug, wait 5 s, replug. Record it." }
  }
}

# A5. Inventory and read-only backup of the whole flash (256 KiB from
# 0x08000000). Upload (-U) only.
export def backup [] {
  let tool = (elevator)
  cd (run-dir)

  if ($BACKUP | path exists) {
    stop $"($BACKUP) already exists; move it aside, do not overwrite a backup."
  }
  if not (on-bus $ST_DFU) {
    stop $"($ST_DFU) not present, A4 has not succeeded."
  }

  let listing = (checked ["dfu-util" "-l"] --elevate $tool | get stdout)
  $listing | save --force dfu-list.txt
  print $listing
  if not ($listing | str contains "Internal Flash") {
    stop "no 'Internal Flash' alt listed."
  }

  # Not through `checked`: the log is kept whether or not the read succeeds.
  let target = (pwd | path join $BACKUP)
  let cmd = (elevated $tool ["dfu-util" "-d" $ST_DFU "-a" "0" "-s" "0x08000000:0x40000" "-U" $target])
  let read = (run-external ...$cmd | complete)
  $"($read.stdout)($read.stderr)" | save --force dfu-read.log
  print $"($read.stdout)($read.stderr)"
  if $read.exit_code != 0 {
    stop $"dfu-util exited with ($read.exit_code). Protection? Keep the list and the log."
  }

  let dump = (open --raw $BACKUP | into binary)
  let size = ($dump | bytes length)
  if $size != $FLASH_BYTES {
    stop $"($BACKUP) is ($size) bytes, expected ($FLASH_BYTES). Keep the list and the log."
  }
  let non_ff = ($dump | bytes remove --all 0x[ff] | bytes length)
  let non_00 = ($dump | bytes remove --all 0x[00] | bytes length)
  if $non_ff == 0 or $non_00 == 0 {
    stop "dump is all 00 or all ff: read-protected. Keep the list and the log, do nothing else."
  }
  print $"non-ff bytes: ($non_ff)"

  checked ["chmod" "0444" $target] --elevate $tool | ignore
  let line = $"($dump | hash sha256)  ($BACKUP)"
  $"($line)\n" | save --force sha256.txt
  print $line
  print "OK. Next is A6: leave the bootloader."
}

# Read-only alternatives to A5, for when its read is refused. A diagnostic, not
# a runbook step: every call is an upload (-U) or a listing; it never writes to
# the device and never touches the A5 backup.
#
#   plain-upload   DFU_UPLOAD with no SET_ADDRESS, from the bootloader's own
#                  address pointer. SET_ADDRESS is what A5 fails on.
#   option-bytes   alt 1, 64 bytes at 0x1FFF7800. Its RDP byte says whether
#                  this is read protection: aa = level 0, cc = level 2,
#                  anything else = level 1.
#   otp            alt 2, 1 KiB at 0x1FFF7000.
#   device-feature alt 3.
export def inspect [] {
  let tool = (elevator)
  let dir = (run-dir | path join alt-reads)
  mkdir $dir
  cd $dir

  if not (on-bus $ST_DFU) {
    stop $"($ST_DFU) not present: the keyboard is not in the bootloader."
  }

  let attempts = [
    { name: "plain-upload"   argv: ["-a" "0" "-U"] }
    { name: "option-bytes"   argv: ["-a" "1" "-U"] }
    { name: "otp"            argv: ["-a" "2" "-U"] }
    { name: "device-feature" argv: ["-a" "3" "-U"] }
  ]

  let results = ($attempts | each { |a|
    let out = $"($a.name).bin"
    rm --force $out
    let cmd = (elevated $tool (["dfu-util" "-d" $ST_DFU] ++ $a.argv ++ [(pwd | path join $out)]))
    let res = (run-external ...$cmd | complete)
    $"($res.stdout)($res.stderr)" | save --force $"($a.name).log"

    let bytes = if ($out | path exists) { open --raw $out | into binary } else { 0x[] }
    let size = ($bytes | bytes length)
    if $size > 0 {
      ^chmod "0444" $out
    } else {
      rm --force $out
    }
    {
      read: $a.name
      exit: $res.exit_code
      bytes: $size
      head: (if $size > 0 { $bytes | bytes at 0..<([16 $size] | math min) | encode hex --lower } else { "" })
      note: (
        $"($res.stdout)($res.stderr)"
        | lines
        | where $it =~ 'dfu-util: |dfuERROR|Download|Upload'
        | last 1
        | str join
        | str trim
      )
    }
  })
  print $results

  # On this part FLASH_OPTR is the first word at 0x1FFF7800, little-endian, and
  # RDP is its low byte.
  let rdp = if ("option-bytes.bin" | path exists) {
    let b = (open --raw option-bytes.bin | into binary | bytes at 0..<1 | encode hex --lower)
    match $b {
      "aa" => $"RDP ($b): level 0, not read-protected."
      "cc" => $"RDP ($b): level 2, permanently locked."
      _ => $"RDP ($b): level 1, read-protected."
    }
  } else {
    "option bytes not read: RDP level unknown."
  }
  print $rdp
  $"($rdp)\n" | save --force rdp.txt
  print $"Logs and any data in run1/alt-reads/. Nothing was written to the device."
}

# A6. Leave the bootloader by a real power cycle, then stop the capture.
export def resume [] {
  let tool = (elevator)
  cd (run-dir)

  print "Unplug USB, wait five seconds, replug."
  input "Press Enter once it is plugged back in: " | ignore
  sleep 2sec

  let back = (on-bus $STUDIO)
  let dfu = (on-bus $ST_DFU)
  capture-stop $tool
  $"studio=($back) dfu=($dfu)\n" | save --force resume.txt

  if not $back {
    stop $"($STUDIO) did not come back \(DFU device present: ($dfu)\). Record it."
  }
  print $"OK: ($STUDIO) is back. Check that it types normally."
}

# A7. Compare the backup with PFU's B0.09 image. Expected: app at 0x8400,
# identical, and a non-empty region below it (PFU's bootloader).
export def verify [] {
  cd (run-dir)

  if not ($BACKUP | path exists) {
    stop $"no ($BACKUP), A5 has not succeeded."
  }
  if not ($FW | path exists) {
    checked ["curl" "--fail" "-L" "-o" $FW $FW_URL] | ignore
  }

  let fw = (open --raw $FW | into binary)
  let bak = (open --raw $BACKUP | into binary)

  let app_end = $APP_START + $APP_BYTES
  let app = ($fw | bytes at $APP_START..<$app_end)
  let at = ($bak | bytes index-of ($app | bytes at 0..<64))

  let identical = if $at >= 0 {
    let end = $at + ($app | bytes length)
    ($bak | bytes at $at..<$end) == $app
  } else {
    false
  }
  let where_found = if $at >= 0 {
    $"app found at flash offset ($at | format number | get lowerhex)"
  } else {
    "app not found in the backup"
  }
  let below = if $at > 0 {
    $bak | bytes at 0..<$at | bytes remove --all 0x[ff] | bytes length | into string
  } else {
    "n/a"
  }

  let report = [
    $where_found
    (if $identical { "identical" } else { "DIFFERENT (other version, or not B0.09)" })
    $"bytes below the app that are not ff: ($below)"
  ]
  $report | str join "\n" | save --force verify.txt
  print ($report | str join "\n")
  print $"Keep a second copy of ($BACKUP) somewhere private \(not Drive, not the repo\)."
}

# Where Phase A stands, read from the files in run1/.
export def status []: nothing -> table {
  let mark = { |done: bool| if $done { "done" } else { "pending" } }
  let reply = (artefact via-reply.txt)
  let verified = (artefact verify.txt | lines | any { |l| $l == "identical" })
  let rows = [
    [id step state];
    [A1 "Observe" (do $mark (have lsusb.txt))]
    [A2 "USB capture" (match true {
      _ if (capture-jobs | is-not-empty) => "running"
      _ if (have $CAPTURE) => "saved"
      _ => "pending"
    })]
    [A3 "VIA probe" (match true {
      _ if ($reply | str starts-with "01 00 09") => "done"
      _ if ($reply | is-empty) => "pending"
      _ => "failed"
    })]
    [A4 "Enter bootloader" (do $mark (artefact lsusb-after.txt | str contains $ST_DFU))]
    [A5 "Flash backup" (do $mark (have sha256.txt))]
    [A6 "Leave bootloader" (do $mark (artefact resume.txt | str contains "studio=true"))]
    [A7 "Verify backup" (match true {
      _ if $verified => "done"
      _ if (have verify.txt) => "failed"
      _ => "pending"
    })]
  ]
  let pending = ($rows | where state == "pending" | get id)
  let next = if ($pending | is-empty) { "" } else { $pending | first }
  $rows | insert next { |r| if $r.id == $next { "<-" } else { "" } }
}
