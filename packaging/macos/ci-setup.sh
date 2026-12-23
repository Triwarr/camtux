#!/bin/bash
# Makes a throwaway Mac on GitHub ready for testing: a virtual sound card, and
# the permissions a person would give by hand. (Only for such a machine: it
# needs System Integrity Protection off.)
set -x
HOMEBREW_NO_AUTO_UPDATE=1 brew install --cask blackhole-2ch 2>&1 | tail -4
HOMEBREW_NO_AUTO_UPDATE=1 brew install switchaudio-osx cliclick 2>&1 | tail -2
sudo killall coreaudiod || true
sleep 4
SwitchAudioSource -a || true
SwitchAudioSource -t output -s "BlackHole 2ch" || true
SwitchAudioSource -t input -s "BlackHole 2ch" || true
SYS="/Library/Application Support/com.apple.TCC/TCC.db"
USR="$HOME/Library/Application Support/com.apple.TCC/TCC.db"
sqlite3 "$USR" ".schema access" | head -30
grant() { # service, client, type (0: bundle, 1: path)
  local q="INSERT OR REPLACE INTO access (service,client,client_type,auth_value,auth_reason,auth_version,indirect_object_identifier_type,indirect_object_identifier,flags) VALUES ('$1','$2',$3,2,4,1,0,'UNUSED',0);"
  sudo sqlite3 "$SYS" "$q"; sqlite3 "$USR" "$q"
}
for s in ScreenCapture Microphone Camera AudioCapture Accessibility PostEvent SystemPolicyAllFiles; do
  grant kTCCService$s com.triwarr.camtux 0
  for p in /bin/bash /bin/sh /usr/bin/osascript /opt/homebrew/bin/cliclick /usr/local/bin/cliclick /opt/hca/hosted-compute-agent "$@"; do grant kTCCService$s "$p" 1; done
done
sudo killall tccd || true; killall tccd || true
sqlite3 "$USR" "select service,client,auth_value from access" | grep -iE "screen|audio|micro" | head -40
sudo sqlite3 "$SYS" "select service,client,auth_value from access" | grep -iE "screen|audio|micro" | head -40
true
