# Elevation: run privileged commands (hidraw, dfu-util, dumpcap, modprobe,
# serial) through sudo, doas, run0 or pkexec. The tool is $env.TOOLKIT_ELEVATE,
# set by the root flag `toolkit --elevate <tool>`. Unset or "" elevates
# nothing, which is enough once udev uaccess rules are in place.

const ELEVATORS = ["sudo" "doas" "run0" "pkexec"]

# Completions for --elevate.
export def elevators []: nothing -> list<string> { $ELEVATORS }

# Validate an elevation tool name; null and "" both mean: elevate nothing.
export def check-elevator [tool: any]: nothing -> string {
  let name = ($tool | default "")
  if $name != "" and $name not-in $ELEVATORS {
    error make --unspanned { msg: $"--elevate takes one of ($ELEVATORS | str join ', '), not '($name)'." }
  }
  $name
}

# The session's elevation tool, validated.
export def elevator []: nothing -> string {
  check-elevator ($env.TOOLKIT_ELEVATE? | default "")
}

# Prefix argv with the elevation tool. pkexec and run0 reset PATH and the
# working directory: the program is resolved to an absolute path here, and file
# arguments must already be absolute.
export def elevated [tool: string, argv: list<string>]: nothing -> list<string> {
  if $tool == "" { return $argv }
  let found = (which ($argv | first) | where type == "external")
  if ($found | is-empty) {
    error make --unspanned { msg: $"($argv | first) is not on PATH." }
  }
  [$tool ($found | first | get path)] ++ ($argv | skip 1)
}
