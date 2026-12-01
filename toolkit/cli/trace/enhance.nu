use ../../lib/trace.nu

def main [dng: path, --channel: string = "R", --crop: string = "", --width: int = 2400, --color, --outdir: path]: nothing -> nothing {
  trace enhance $dng --channel=$channel --crop=$crop --width=$width --color=$color --outdir=$outdir
}
