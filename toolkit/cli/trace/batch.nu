use ../../lib/trace.nu

def main [...dngs: path, --channel: string = "R", --width: int = 2400, --color]: nothing -> nothing {
  trace batch ...$dngs --channel=$channel --width=$width --color=$color
}
