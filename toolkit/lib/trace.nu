# PCB trace mapper: a board photo (DNG) -> a high-contrast copper trace PNG.
#
# Pulls the top-layer copper out from under the green soldermask: convert the
# RAW to 16-bit, take the red channel (green mask passes green, so copper
# contrast is highest in red), flat-field it (divide by a heavy blur to kill
# the lighting gradient), then CLAHE + auto-level for local contrast.
#
# Needs imagemagick (`magick`) and libraw's `dcraw_emu`, pulled via nix-shell:
# dcraw itself is flagged insecure in nixpkgs; dcraw_emu is the same engine.

# ---------------------------------------------------------------- helpers

# DNG -> 16-bit TIFF via libraw's dcraw_emu, cached next to the DNG. Reused on
# later runs (the TIFF is large; `clean` removes them).
def dng-to-tiff [dng: path]: nothing -> path {
  if not ($dng | path exists) { error make --unspanned { msg: $"no such file: ($dng)" } }
  let tiff = $"($dng).tiff"
  if not ($tiff | path exists) {
    print $"dcraw_emu ($dng | path basename) ..."
    ^nix-shell -p libraw --run $"dcraw_emu -T -6 -q 3 -o 1 -W -g 2.4 12.92 '($dng | path expand)'" | ignore
    if not ($tiff | path exists) {
      error make --unspanned { msg: $"dcraw_emu produced no TIFF for ($dng)" }
    }
  }
  $tiff
}

# Strip the camera suffix for a clean output stem.
def stem [dng: path]: nothing -> string {
  $dng | path basename
  | str replace --regex '\.dng$' ''
  | str replace --regex '\.RAW-0[0-9]\.ORIGINAL$' ''
  | str replace --regex '\.RAW-0[0-9]$' ''
}

# Resize args: width 0 keeps the native sensor resolution.
def size-args [width: int]: nothing -> list<string> {
  match $width { 0 => [], _ => ["-resize" $"($width)x"] }
}

# Build the imagemagick trace pipeline as an argv list (the "(" ")" are literal
# args forming a clone group; everything is quoted so nushell passes it through).
def trace-args [tiff: path, out: path, channel: string, crop: string, width: int]: nothing -> list<string> {
  mut a = [$tiff]
  if ($crop | is-not-empty) { $a = ($a | append ["-crop" $crop "+repage"]) }
  $a | append [
    "-colorspace" "sRGB"
    "-channel" $channel "-separate"
    "(" "+clone" "-blur" "0x40" ")"
    "-compose" "divide" "-composite"
    "-clahe" "8x8%+128+4"
    "-auto-level"
    "-depth" "8"
  ] | append (size-args $width) | append $out
}

def color-args [tiff: path, out: path, crop: string, width: int]: nothing -> list<string> {
  mut a = [$tiff]
  if ($crop | is-not-empty) { $a = ($a | append ["-crop" $crop "+repage"]) }
  $a | append ["-colorspace" "sRGB" "-auto-level" "-modulate" "112,135" "-unsharp" "0x1"] | append (size-args $width) | append $out
}

# ------------------------------------------------------------------ steps

# Enhance one DNG into a trace map. Red channel by default; add --color for a
# cleaned true-colour PNG alongside it.
export def enhance [
  dng: path
  --channel: string = "R"    # R | G | B  (red usually best under green mask)
  --crop: string = ""        # imagemagick geometry WxH+X+Y, optional
  --width: int = 2400        # output width in px; 0 = native resolution
  --color                    # also emit a cleaned colour PNG
  --outdir: path             # default: <dng-dir>/traces
]: nothing -> nothing {
  if $channel not-in ["R" "G" "B"] {
    error make --unspanned { msg: $"--channel is R, G or B, not '($channel)'" }
  }
  let dir = ($outdir | default (($dng | path dirname) | path join traces))
  mkdir $dir
  let tiff = (dng-to-tiff $dng)
  let base = (stem $dng)
  let tag = if ($crop | is-empty) { $channel } else { $"($channel).crop" }
  let out = ([$dir $"($base).($tag).png"] | path join)
  ^magick ...(trace-args $tiff $out $channel $crop $width)
  print $"  ($out)"
  if $color {
    let cout = ([$dir $"($base).color.png"] | path join)
    ^magick ...(color-args $tiff $cout $crop $width)
    print $"  ($cout)"
  }
}

# Enhance many DNGs (e.g. a full-board tiling).
export def batch [
  ...dngs: path
  --channel: string = "R"
  --width: int = 2400
  --color
]: nothing -> nothing {
  if ($dngs | is-empty) { error make --unspanned { msg: "usage: toolkit trace batch <dng>...  (try ...(glob pins-raw/*.dng))" } }
  for d in $dngs {
    print $"($d | path basename):"
    enhance $d --channel $channel --width $width --color=$color
  }
}

# Just produce (and cache) the 16-bit TIFF, for your own imagemagick work.
export def tiff [dng: path]: nothing -> nothing {
  print (dng-to-tiff $dng)
}

# Remove the big cached *.dng.tiff files under a directory.
export def clean [dir: path = "."]: nothing -> nothing {
  let tiffs = (glob ([$dir "**" "*.dng.tiff"] | path join))
  if ($tiffs | is-empty) { print "no cached TIFFs"; return }
  $tiffs | each { |t| rm --force $t; print $"removed ($t)" } | ignore
}
