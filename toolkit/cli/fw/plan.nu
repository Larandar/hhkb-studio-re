use ../../lib/fw.nu

def main [image: string]: nothing -> nothing {
  fw plan $image
}
