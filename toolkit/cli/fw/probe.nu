use ../../lib/fw.nu

def main [...args: string, --out: path, --timeout: duration = 2sec, --rawlines, --autolease]: nothing -> any {
  fw probe ...$args --out=$out --timeout=$timeout --rawlines=$rawlines --autolease=$autolease
}
