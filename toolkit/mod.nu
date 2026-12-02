# HHKB Studio RE toolkit. Overlay: `overlay use --prefix toolkit`, then
# `toolkit <group> <verb>`. CLI: `nu toolkit/mod.nu [--elevate <tool>] <group>
# <verb>`. Verb bodies live in cli/<group>/<verb>.nu and are reparsed on every
# call: edits there and in lib/ need no overlay reload.

use lib/elevate.nu [elevators check-elevator]

const SELF = path self

# Completions for image names; any .bin path works too.
def image-names []: nothing -> list<string> { [stock zerotail prober rmk rmk-next] }

@category fw
export def "fw status" []: nothing -> nothing {
    const script = path self | path dirname | path join cli fw status.nu
    run --full-reparse $script
}

@category fw
export def "fw info" []: nothing -> nothing {
    const script = path self | path dirname | path join cli fw info.nu
    run --full-reparse $script
}

@category fw
export def "fw images" []: nothing -> table {
    const script = path self | path dirname | path join cli fw images.nu
    run --full-reparse $script
}

@category fw
export def "fw plan" [
    image: string  # stock | zerotail | prober | rmk | <path.bin>
]: nothing -> nothing {
    const script = path self | path dirname | path join cli fw plan.nu
    run --full-reparse $script $image
}

@category fw
export def "fw unpack" [
    container: path      # PD-ID100_*.bin container from PFU
    --out-dir: path      # destination directory (default: out/)
]: nothing -> nothing {
    const script = path self | path dirname | path join cli fw unpack.nu
    if $out_dir != null {
        run --full-reparse $script $container --out-dir $out_dir
    } else {
        run --full-reparse $script $container
    }
}

@category fw
export def "fw build" []: nothing -> nothing {
    const script = path self | path dirname | path join cli fw build.nu
    run --full-reparse $script
}

@category fw
export def "fw flash" [
    image: string@image-names  # stock | zerotail | prober | rmk | <path.bin>
]: nothing -> nothing {
    const script = path self | path dirname | path join cli fw flash.nu
    run --full-reparse $script $image
}

@category fw
export def "fw restore" []: nothing -> nothing {
    const script = path self | path dirname | path join cli fw restore.nu
    run --full-reparse $script
}

@category fw
export def "fw probe" [
    ...args: string  # AT verb then params: info, i2clease 10000, scan PB7 PB6, boot
    --out: path  # dump: write the reassembled bytes here
    --timeout: duration = 2sec  # reply wait (raise for dump/matrix)
    --rawlines  # return the raw reply lines, unparsed
    --autolease  # acquire I2C lease for --timeout + 4.3 s and release afterward
]: nothing -> any {
    const script = path self | path dirname | path join cli fw probe.nu
    run --full-reparse $script ...$args --out=$out --timeout=$timeout --rawlines=$rawlines --autolease=$autolease
}

@category fw
@search-terms "udev uaccess permissions ttyACM hidraw dfu"
export def "fw access" [
    --remove  # Remove the temporary runtime udev rule
]: nothing -> nothing {
    const script = path self | path dirname | path join cli fw access.nu
    run --full-reparse $script --remove=$remove
}

@category fw
export def "fw console" []: nothing -> nothing {
    const script = path self | path dirname | path join cli fw console.nu
    run --full-reparse $script
}

@category trace
export def "trace enhance" [
    dng: path
    --channel: string = "R"  # R | G | B (red is best under green mask)
    --crop: string = ""  # imagemagick geometry WxH+X+Y
    --width: int = 2400  # output width in px; 0 = native resolution
    --color  # also emit a cleaned colour PNG
    --outdir: path  # default: <dng-dir>/traces
]: nothing -> nothing {
    const script = path self | path dirname | path join cli trace enhance.nu
    run --full-reparse $script $dng --channel=$channel --crop=$crop --width=$width --color=$color --outdir=$outdir
}

@category trace
export def "trace batch" [
    ...dngs: path
    --channel: string = "R"
    --width: int = 2400
    --color
]: nothing -> nothing {
    const script = path self | path dirname | path join cli trace batch.nu
    run --full-reparse $script ...$dngs --channel=$channel --width=$width --color=$color
}

@category trace
export def "trace tiff" [
    dng: path
]: nothing -> nothing {
    const script = path self | path dirname | path join cli trace tiff.nu
    run --full-reparse $script $dng
}

@category trace
export def "trace clean" [
    dir: path = "."
]: nothing -> nothing {
    const script = path self | path dirname | path join cli trace clean.nu
    run --full-reparse $script $dir
}

@category dump
export def "dump status" []: nothing -> table {
    const script = path self | path dirname | path join cli dump status.nu
    run --full-reparse $script
}

@category dump
export def "dump observe" []: nothing -> any {
    const script = path self | path dirname | path join cli dump observe.nu
    run --full-reparse $script
}

@category dump
export def "dump capture" []: nothing -> any {
    const script = path self | path dirname | path join cli dump capture.nu
    run --full-reparse $script
}

@category dump
export def "dump probe" []: nothing -> any {
    const script = path self | path dirname | path join cli dump probe.nu
    run --full-reparse $script
}

@category dump
export def "dump bootloader" []: nothing -> any {
    const script = path self | path dirname | path join cli dump bootloader.nu
    run --full-reparse $script
}

@category dump
export def "dump backup" []: nothing -> any {
    const script = path self | path dirname | path join cli dump backup.nu
    run --full-reparse $script
}

@category dump
export def "dump inspect" []: nothing -> any {
    const script = path self | path dirname | path join cli dump inspect.nu
    run --full-reparse $script
}

@category dump
export def "dump resume" []: nothing -> any {
    const script = path self | path dirname | path join cli dump resume.nu
    run --full-reparse $script
}

@category dump
export def "dump verify" []: nothing -> any {
    const script = path self | path dirname | path join cli dump verify.nu
    run --full-reparse $script
}

@category dump
export def "dump console" []: nothing -> nothing {
    const script = path self | path dirname | path join cli dump console.nu
    run --full-reparse $script
}

# The command table. --elevate <sudo|doas|run0|pkexec> sets the tool privileged
# commands run through: for the session in the overlay ("" clears it), or for
# one call before a CLI verb.
export def --env --wrapped main [
    --elevate: string@elevators  # sudo, doas, run0 or pkexec
    ...verb: string              # CLI: <group> <verb> [args]
]: nothing -> any {
    if $elevate != null { $env.TOOLKIT_ELEVATE = (check-elevator $elevate) }
    if ($verb | is-not-empty) {
        # A known verb never reaches here: nu dispatches it to its `main <verb>`.
        # So in the re-exec below, a verb here is unknown; without this guard
        # the re-exec would spawn itself forever.
        if ($env.TOOLKIT_REEXEC? | default "") == "1" {
            error make --unspanned { msg: $"unknown verb: toolkit ($verb | str join ' '). Run `toolkit` for the command table." }
        }
        return (with-env { TOOLKIT_ELEVATE: ($env.TOOLKIT_ELEVATE? | default ""), TOOLKIT_REEXEC: "1" } {
            run-external $nu.current-exe $SELF ...$verb
        })
    }
    [
        {command: "fw status", purpose: "Device mode, image inventory, suggested next step"}
        {command: "fw info", purpose: "04fe HID interfaces and their roles"}
        {command: "fw images", purpose: "Flashable images: size, packets, additive checksum"}
        {command: "fw plan", purpose: "Dry-run a flash: the report plan, no device I/O"}
        {command: "fw unpack", purpose: "Unpack a PFU PD-ID100_*.bin container into mcu-stock.bin, bt.bin, tp1..4.cyacd"}
        {command: "fw build", purpose: "Build and package the firmware images"}
        {command: "fw flash", purpose: "Flash an image through PFU's bootloader (writes)"}
        {command: "fw restore", purpose: "Reflash stock: always the way back"}
        {command: "fw probe", purpose: "Talk to the prober over its AT serial console"}
        {command: "fw access", purpose: "Install temporary udev uaccess rules until next reboot"}
        {command: "fw console", purpose: "TUI: live image inventory, flash on Enter"}
        {command: "trace enhance", purpose: "DNG to copper trace map"}
        {command: "trace batch", purpose: "Trace-map many DNGs"}
        {command: "trace tiff", purpose: "Produce and cache the 16-bit TIFF of a DNG"}
        {command: "trace clean", purpose: "Delete cached *.dng.tiff files under a directory"}
        {command: "dump status", purpose: "Phase A progress, read from run1/"}
        {command: "dump observe", purpose: "A1: lsusb inventory of the Studio"}
        {command: "dump capture", purpose: "A2: usbmon capture until Enter"}
        {command: "dump probe", purpose: "A3: VIA command 01 on the raw-HID node"}
        {command: "dump bootloader", purpose: "A4: VIA 0B 01, reboot to ST ROM DFU"}
        {command: "dump backup", purpose: "A5: read-only DFU backup of the whole flash"}
        {command: "dump inspect", purpose: "Read-only DFU alt reads (option bytes, OTP)"}
        {command: "dump resume", purpose: "A6: power-cycle out of the bootloader"}
        {command: "dump verify", purpose: "A7: compare the backup with PFU B0.09"}
        {command: "dump console", purpose: "TUI: drive A1 to A7 in order"}
    ]
}

def "main fw status" [] { fw status }
def "main fw info" [] { fw info }
def "main fw images" [] { fw images }
def "main fw plan" [image: string] { fw plan $image }
def "main fw unpack" [container: path, --out-dir: path] { fw unpack $container --out-dir=$out_dir }
def "main fw build" [] { fw build }
def "main fw flash" [image: string@image-names] { fw flash $image }
def "main fw restore" [] { fw restore }
def "main fw probe" [...args: string, --out: path, --timeout: duration = 2sec, --rawlines, --autolease] { fw probe ...$args --out=$out --timeout=$timeout --rawlines=$rawlines --autolease=$autolease }
def "main fw access" [--remove] { fw access --remove=$remove }
def "main fw console" [] { fw console }
def "main trace enhance" [dng: path, --channel: string = "R", --crop: string = "", --width: int = 2400, --color, --outdir: path] { trace enhance $dng --channel=$channel --crop=$crop --width=$width --color=$color --outdir=$outdir }
def "main trace batch" [...dngs: path, --channel: string = "R", --width: int = 2400, --color] { trace batch ...$dngs --channel=$channel --width=$width --color=$color }
def "main trace tiff" [dng: path] { trace tiff $dng }
def "main trace clean" [dir: path = "."] { trace clean $dir }
def "main dump status" [] { dump status }
def "main dump observe" [] { dump observe }
def "main dump capture" [] { dump capture }
def "main dump probe" [] { dump probe }
def "main dump bootloader" [] { dump bootloader }
def "main dump backup" [] { dump backup }
def "main dump inspect" [] { dump inspect }
def "main dump resume" [] { dump resume }
def "main dump verify" [] { dump verify }
def "main dump console" [] { dump console }
