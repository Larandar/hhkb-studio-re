use ../../lib/fw.nu

def main [
  container: path
  --out-dir: path
]: nothing -> nothing {
  if $out_dir != null {
    fw unpack $container --out-dir $out_dir
  } else {
    fw unpack $container
  }
}
