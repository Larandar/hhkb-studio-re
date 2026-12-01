# NixOS module for HHKB Studio RE host setup.
#
# Import `inputs.hhkb-studio-re.nixosModules.default` in your NixOS
# configuration, rebuild, and replug the keyboard. The udev uaccess rules grant
# your logged-in session direct read/write access to the keyboard's HID, DFU,
# and USB CDC AT console interfaces without sudo or run0.
self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.hardware.hhkb-studio-re;
  system = pkgs.stdenv.hostPlatform.system;
  flasher = self.packages.${system}.hhkb-studio-re-flasher;
  udevRules = self.packages.${system}.udev-rules;
in
{
  options.hardware.hhkb-studio-re = {
    enable = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Install hhkb-studio-re-flasher and udev uaccess rules for the HHKB Studio.";
    };

    enableUsbmon = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Load the usbmon kernel module and enable Wireshark for USB capture (add your user to the wireshark group).";
    };
  };

  config = lib.mkIf cfg.enable {
    environment.systemPackages = [
      flasher
      pkgs.dfu-util
      pkgs.usbutils
    ];

    services.udev.packages = [ udevRules ];

    programs.wireshark.enable = lib.mkIf cfg.enableUsbmon true;
    boot.kernelModules = lib.mkIf cfg.enableUsbmon [ "usbmon" ];
  };
}
