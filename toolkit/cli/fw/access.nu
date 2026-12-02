use ../../lib/fw.nu

def main [--remove]: nothing -> nothing {
  fw access --remove=$remove
}
