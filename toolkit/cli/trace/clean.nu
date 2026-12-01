use ../../lib/trace.nu

def main [dir: path = "."]: nothing -> nothing {
  trace clean $dir
}
