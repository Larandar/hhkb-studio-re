use ../../lib/dump.nu
use ../../lib/elevate.nu [elevator]

const OBSERVE = path self | path dirname | path join observe.nu
const PROBE = path self | path dirname | path join probe.nu
const BOOTLOADER = path self | path dirname | path join bootloader.nu
const BACKUP = path self | path dirname | path join backup.nu
const RESUME = path self | path dirname | path join resume.nu
const VERIFY = path self | path dirname | path join verify.nu

# Show the steps with their live state; the id picked, or null on quit.
def pick-step [tool: string]: nothing -> any {
  let shown = if $tool == "" { "none" } else { $tool }
  let picked = (
    dump status
    | tui label --titlebar $"HHKB Studio, Phase A   elevate: ($shown)"
    | tui table --columns [id step state next]
    | tui label --status "Enter: run step   q: quit   Never: dfu-util -D, :force, :unprotect, :mass-erase, HID 0B 02"
    | tui run --refresh 1sec { dump status }
  )
  if $picked.action == "submit" { $picked.selected.id } else { null }
}

# Each step is reparsed from disk when it runs, so an edit takes effect on the
# next step without leaving the console. The capture is a job of this process:
# started and stopped here, never by a step.
def main []: nothing -> nothing {
  let tool = (elevator)
  loop {
    let id = (pick-step $tool)
    if $id == null { break }
    print $"(ansi attr_bold)($id)(ansi reset)"
    try {
      match $id {
        "A1" => { run --full-reparse $OBSERVE }
        "A2" => { dump capture-start $tool }
        "A3" => { run --full-reparse $PROBE }
        "A4" => { run --full-reparse $BOOTLOADER }
        "A5" => { run --full-reparse $BACKUP }
        "A6" => { run --full-reparse $RESUME }
        "A7" => { run --full-reparse $VERIFY }
      }
    } catch { |err| print $"(ansi red_bold)($err.msg)(ansi reset)" }
    input "Enter to return to the steps: " | ignore
  }
  dump capture-stop $tool
}
