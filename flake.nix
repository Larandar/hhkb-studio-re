{
  description = "HHKB Studio (PD-ID100) reverse engineering dossier, HID flasher, STM32 firmware, and NixOS udev rules";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
    }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems =
        f:
        nixpkgs.lib.genAttrs systems (
          system:
          f (
            import nixpkgs {
              inherit system;
              overlays = [ rust-overlay.overlays.default ];
            }
          )
        );
      udevRulesText = ''
        # HHKB Studio application mode: VIA raw HID + firmup entry (0B 02)
        SUBSYSTEM=="hidraw", ATTRS{idVendor}=="04fe", ATTRS{idProduct}=="0016", MODE="0660", TAG+="uaccess"
        # PFU HID bootloader (firmup target): FirmupStart/Send/End
        SUBSYSTEM=="hidraw", ATTRS{idVendor}=="04fe", ATTRS{idProduct}=="0015", MODE="0660", TAG+="uaccess"
        # STM32 ROM DFU bootloader
        SUBSYSTEM=="usb", ATTRS{idVendor}=="0483", ATTRS{idProduct}=="df11", MODE="0660", TAG+="uaccess"
        # hhkb-studio-re-prober / hhkb-studio-re-rmk USB CDC AT console
        SUBSYSTEM=="tty", ATTRS{idVendor}=="1209", ATTRS{idProduct}=="0001", MODE="0660", TAG+="uaccess"
      '';
    in
    {
      packages = forAllSystems (
        pkgs:
        let
          lib = pkgs.lib;
          rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
          rustSrc = lib.fileset.toSource {
            root = ./.;
            fileset = lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./crates/hhkb-studio-re-flasher
              ./crates/hhkb-studio-re-board
              ./crates/hhkb-studio-re-proto
              ./crates/hhkb-studio-re-prober
              ./crates/hhkb-studio-re-rmk
            ];
          };
          firmwareSrc = lib.fileset.toSource {
            root = ./.;
            fileset = lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./crates/hhkb-studio-re-flasher
              ./crates/hhkb-studio-re-board
              ./crates/hhkb-studio-re-proto
              ./crates/hhkb-studio-re-prober
              ./crates/hhkb-studio-re-rmk
              ./toolkit/lib/pack.nu
            ];
          };
          hhkb-studio-re-flasher = pkgs.rustPlatform.buildRustPackage {
            pname = "hhkb-studio-re-flasher";
            version = "0.1.0";
            src = rustSrc;
            cargoLock.lockFile = ./Cargo.lock;
            cargoBuildFlags = [
              "-p"
              "hhkb-studio-re-flasher"
            ];
            cargoTestFlags = [
              "-p"
              "hhkb-studio-re-flasher"
            ];
            meta = {
              description = "HHKB Studio HID firmware-update flasher (Studio F7/F6 dialect)";
              license = lib.licenses.bsd3;
              mainProgram = "hhkb-studio-re-flasher";
              platforms = lib.platforms.linux;
            };
          };
          mkFirmware =
            name:
            pkgs.stdenv.mkDerivation {
              pname = name;
              version = "0.1.0";
              src = firmwareSrc;
              cargoDeps = pkgs.rustPlatform.importCargoLock {
                lockFile = ./Cargo.lock;
              };
              nativeBuildInputs = [
                rustToolchain
                pkgs.rustPlatform.cargoSetupHook
                pkgs.nushell
                pkgs.gzip
              ];
              buildPhase = ''
                runHook preBuild
                cargo build --offline --release --target thumbv7em-none-eabihf -p ${name}
                runHook postBuild
              '';
              installPhase = ''
                runHook preInstall
                mkdir -p $out
                nu -c "use toolkit/lib/pack.nu pack-elf; pack-elf target/thumbv7em-none-eabihf/release/${name} $out/${name}.bin"
                (cd $out && sha256sum ${name}.bin > ${name}.bin.sha256)
                runHook postInstall
              '';
              meta = {
                description = "HHKB Studio STM32L433 firmware image (${name})";
                license = lib.licenses.bsd3;
                platforms = lib.platforms.linux;
              };
            };
          hhkb-studio-re-prober = mkFirmware "hhkb-studio-re-prober";
          hhkb-studio-re-rmk = mkFirmware "hhkb-studio-re-rmk";
          firmware = pkgs.symlinkJoin {
            name = "hhkb-studio-re-firmware-0.1.0";
            paths = [
              hhkb-studio-re-prober
              hhkb-studio-re-rmk
            ];
          };
          udev-rules = pkgs.writeTextDir "lib/udev/rules.d/70-hhkb-studio-re.rules" udevRulesText;
        in
        {
          inherit
            hhkb-studio-re-flasher
            hhkb-studio-re-prober
            hhkb-studio-re-rmk
            firmware
            udev-rules
            ;
          default = hhkb-studio-re-flasher;
        }
      );

      apps = forAllSystems (pkgs: {
        hhkb-studio-re-flasher = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.hhkb-studio-re-flasher}/bin/hhkb-studio-re-flasher";
        };
        default = self.apps.${pkgs.stdenv.hostPlatform.system}.hhkb-studio-re-flasher;
      });

      overlays.default = final: prev: {
        inherit (self.packages.${prev.stdenv.hostPlatform.system})
          hhkb-studio-re-flasher
          hhkb-studio-re-prober
          hhkb-studio-re-rmk
          firmware
          udev-rules
          ;
      };

      nixosModules = {
        hhkb-studio-re = import ./nixos/hhkb-studio.nix self;
        default = self.nixosModules.hhkb-studio-re;
      };

      devShells = forAllSystems (
        pkgs:
        let
          rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
        in
        {
          default = pkgs.mkShell {
            name = "hhkb-studio-re";
            packages = [
              rustToolchain
              pkgs.nushell
              pkgs.gzip
              pkgs.dfu-util
              pkgs.usbutils
              pkgs.imagemagick
              pkgs.libraw
            ];
            shellHook = ''
              unset CARGO_PROFILE_DEV_CODEGEN_BACKEND CARGO_PROFILE_TEST_CODEGEN_BACKEND
            '';
          };
        }
      );
    };
}
