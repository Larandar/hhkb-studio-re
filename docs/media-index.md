# Media catalog

All board photos and trace maps under [media/](../media/) come from the PD-ID100 rev A2 unit.

## Capture and processing

`toolkit trace enhance <dng> --width 0` (`toolkit/lib/trace.nu`) built the board trace maps from raw DNG sensor captures. It pulls the red channel, runs flat-field correction and CLAHE contrast enhancement, and writes 8-bit grayscale PNGs at native 6140 × 8156 resolution.

Filenames follow `<board>-<side>-<index>-<region>__<hhmmss>.png`. The 67 raw source DNGs (~3.1 GiB) sit outside this archive because of their size.

## Raw captures (`media/raw/`)

The repo keeps thirteen controller-board DNGs because a plain color crop often shows copper and designators that the contrast-enhanced trace maps lose on angled shots. Location, XMP, and maker-note metadata are stripped; the files still decode with libraw. Each is 54 to 58 MiB (725 MiB in total). Never add a DNG straight from the phone: the originals carry GPS coordinates.

| File | Side | Region |
| --- | --- | --- |
| [ctrl-front-1-usbc-FL-SL__184942.dng](../media/raw/ctrl-front-1-usbc-FL-SL__184942.dng) | Front | USB-C end, F-L and S-L connectors |
| [ctrl-front-2-mid-left__184946.dng](../media/raw/ctrl-front-2-mid-left__184946.dng) | Front | Mid-left section |
| [ctrl-front-3-mcu-context__184951.dng](../media/raw/ctrl-front-3-mcu-context__184951.dng) | Front | STM32 and surrounding traces |
| [ctrl-front-4-mcu-close__185032.dng](../media/raw/ctrl-front-4-mcu-close__185032.dng) | Front | Close-up of the STM32 |
| [ctrl-front-6-dip-SR-FR__184956.dng](../media/raw/ctrl-front-6-dip-SR-FR__184956.dng) | Front | DIP switches, S-R and F-R connectors |
| [ctrl-front-7-dip-FR__184954.dng](../media/raw/ctrl-front-7-dip-FR__184954.dng) | Front | DIP switches and F-R; the sharpest view of F-R (`J9`), not among the trace maps |
| [ctrl-back-1-power__185056.dng](../media/raw/ctrl-back-1-power__185056.dng) | Back | Power regulation area |
| [ctrl-back-2-padrow__185059.dng](../media/raw/ctrl-back-2-padrow__185059.dng) | Back | Test pad row including SWD pads |
| [ctrl-back-3-ffc-fanout__185204.dng](../media/raw/ctrl-back-3-ffc-fanout__185204.dng) | Back | Matrix FFC fanout |
| [ctrl-back-5-usbc-end__185143.dng](../media/raw/ctrl-back-5-usbc-end__185143.dng) | Back | Bluetooth-module corner, including the area behind F-R next to `J12` |
| [ctrl-back-6-label-mid__185104.dng](../media/raw/ctrl-back-6-label-mid__185104.dng) | Back | Label and mid section; not among the trace maps |
| [ctrl-back-7-battery-end__185106.dng](../media/raw/ctrl-back-7-battery-end__185106.dng) | Back | Battery-spring end; not among the trace maps |
| [ctrl-back-8-bt-corner__185108.dng](../media/raw/ctrl-back-8-bt-corner__185108.dng) | Back | Bluetooth-module corner, second angle; not among the trace maps |

## Controller and key PCBs (`media/board/`)

### Controller board (`27-050-0767-105S V1.5 PFU Mocha KB USB Board`)

The `front` side holds the STM32L433RCT6, DIP switches, USB-C port, and the F-L, F-R, S-L, and S-R FFC connectors.

| File | Side | Region |
| --- | --- | --- |
| [insitu-ctrl-in-case__091855.png](../media/board/insitu-ctrl-in-case__091855.png) | In-situ | Controller board in the case for orientation |
| [ctrl-front-1-usbc-FL-SL__184942.png](../media/board/ctrl-front-1-usbc-FL-SL__184942.png) | Front | USB-C end, F-L and S-L FFC connectors |
| [ctrl-front-2-mid-left__184946.png](../media/board/ctrl-front-2-mid-left__184946.png) | Front | Mid-left section |
| [ctrl-front-3-mcu-context__184951.png](../media/board/ctrl-front-3-mcu-context__184951.png) | Front | STM32L433RCT6 and surrounding traces |
| [ctrl-front-4-mcu-close__185032.png](../media/board/ctrl-front-4-mcu-close__185032.png) | Front | Close-up of STM32L433RCT6 pins |
| [ctrl-front-5-mcu-to-FR__185036.png](../media/board/ctrl-front-5-mcu-to-FR__185036.png) | Front | Routing from MCU toward F-R connector |
| [ctrl-front-6-dip-SR-FR__184956.png](../media/board/ctrl-front-6-dip-SR-FR__184956.png) | Front | DIP switches, S-R and F-R FFC connectors |
| [ctrl-back-1-power__185056.png](../media/board/ctrl-back-1-power__185056.png) | Back | Power regulation area |
| [ctrl-back-2-padrow__185059.png](../media/board/ctrl-back-2-padrow__185059.png) | Back | Test pad row including SWD pads |
| [ctrl-back-3-ffc-fanout__185204.png](../media/board/ctrl-back-3-ffc-fanout__185204.png) | Back | FFC connector fanout |
| [ctrl-back-4-label__185102.png](../media/board/ctrl-back-4-label__185102.png) | Back | Board silkscreen and revision label |
| [ctrl-back-5-usbc-end__185143.png](../media/board/ctrl-back-5-usbc-end__185143.png) | Back | USB-C end underside |

### Key matrix PCB (`27-050-0768-103S V1.3 PFU Mocha KB US`)

`trace` shots show the SMD and diode underside, wide tiles left to right then close-ups. `switch` shots show the hot-swap switch side with key legends. The space-bar row sits on its own board, `27-050-0770-104S`.

| File | Side | Region |
| --- | --- | --- |
| [keypcb-trace-1-left__184736.png](../media/board/keypcb-trace-1-left__184736.png) | Trace | Left section |
| [keypcb-trace-2-left-mid__184742.png](../media/board/keypcb-trace-2-left-mid__184742.png) | Trace | Left-center section |
| [keypcb-trace-3-center__184746.png](../media/board/keypcb-trace-3-center__184746.png) | Trace | Center section |
| [keypcb-trace-4-right__184748.png](../media/board/keypcb-trace-4-right__184748.png) | Trace | Right section |
| [keypcb-trace-close-diode-cluster__184821.png](../media/board/keypcb-trace-close-diode-cluster__184821.png) | Trace | Close-up of matrix diode cluster |
| [keypcb-trace-close-ffc__184827.png](../media/board/keypcb-trace-close-ffc__184827.png) | Trace | Close-up of FFC header |
| [keypcb-trace-close-center-right__184856.png](../media/board/keypcb-trace-close-center-right__184856.png) | Trace | Close-up of center-right routing |
| [keypcb-trace-close-right__184903.png](../media/board/keypcb-trace-close-right__184903.png) | Trace | Close-up of right edge routing |
| [keypcb-switch-1-top-rows__184801.png](../media/board/keypcb-switch-1-top-rows__184801.png) | Switch | Top rows |
| [keypcb-switch-2-left__184926.png](../media/board/keypcb-switch-2-left__184926.png) | Switch | Left side |
| [keypcb-switch-3-space__184923.png](../media/board/keypcb-switch-3-space__184923.png) | Switch | Space-bar row and SW1 |
| [keypcb-switch-4-right__184919.png](../media/board/keypcb-switch-4-right__184919.png) | Switch | Right side |

## Gesture pads (`media/touchpads/`)

The four capacitive touchpad strips stayed lodged in the plastic rim during teardown, so these are edge-on shots showing connector placement and seating rather than chip markings. Each angle comes as a grayscale trace map (`-trace`, PNG) and a color render (`-color`, JPEG), which reads better under warm light.

| Index | Color JPEG | Grayscale trace PNG |
| --- | --- | --- |
| 1 | [touchpad-1-color__192738.jpg](../media/touchpads/touchpad-1-color__192738.jpg) | [touchpad-1-trace__192738.png](../media/touchpads/touchpad-1-trace__192738.png) |
| 2 | [touchpad-2-color__192742.jpg](../media/touchpads/touchpad-2-color__192742.jpg) | [touchpad-2-trace__192742.png](../media/touchpads/touchpad-2-trace__192742.png) |
| 3 | [touchpad-3-color__192752.jpg](../media/touchpads/touchpad-3-color__192752.jpg) | [touchpad-3-trace__192752.png](../media/touchpads/touchpad-3-trace__192752.png) |
| 4 | [touchpad-4-color__192757.jpg](../media/touchpads/touchpad-4-color__192757.jpg) | [touchpad-4-trace__192757.png](../media/touchpads/touchpad-4-trace__192757.png) |
| 5 | [touchpad-5-color__192804.jpg](../media/touchpads/touchpad-5-color__192804.jpg) | [touchpad-5-trace__192804.png](../media/touchpads/touchpad-5-trace__192804.png) |
| 6 | [touchpad-6-color__192807.jpg](../media/touchpads/touchpad-6-color__192807.jpg) | [touchpad-6-trace__192807.png](../media/touchpads/touchpad-6-trace__192807.png) |
| 7 | [touchpad-7-color__192813.jpg](../media/touchpads/touchpad-7-color__192813.jpg) | [touchpad-7-trace__192813.png](../media/touchpads/touchpad-7-trace__192813.png) |
| 8 | [touchpad-8-color__192816.jpg](../media/touchpads/touchpad-8-color__192816.jpg) | [touchpad-8-trace__192816.png](../media/touchpads/touchpad-8-trace__192816.png) |

## SWD corner crops (`media/swd-traces/`)

Channel-separated and tight crops around the STM32 SWD pins (`PA13` pin 46, `PA14` pin 49) and backside test pads `T15` and `T16`:

| File | Description |
| --- | --- |
| [swd-corner.png](../media/swd-traces/swd-corner.png) | Wide crop of the SWD corner |
| [corner-tight.png](../media/swd-traces/corner-tight.png) | Tight crop around MCU SWD pins and vias |
| [PXL_20261130_085355973.R.crop.png](../media/swd-traces/PXL_20261130_085355973.R.crop.png) | Red-channel crop of SWD routing |
| [tr-R.png](../media/swd-traces/tr-R.png) | Red channel isolation |
| [tr-G.png](../media/swd-traces/tr-G.png) | Green channel isolation |
| [tr-B.png](../media/swd-traces/tr-B.png) | Blue channel isolation |
