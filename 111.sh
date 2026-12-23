export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO; for i in $(seq 1 12); do grep -q "Executable\|error" test-build.log && break; sleep 10; done; T=$(sed -n 's/.*(\(target.*\)).*/\1/p' test-build.log | head -1); echo $T
export CAMTUX_REC_TEST=1 CAMTUX_SOUND_TEST=1
for d in "BlackHole 2ch" "Apple Virtual Sound Device" "Null Audio Device"; do SwitchAudioSource -t output -s "$d"; sleep 1; for i in 1 2; do $T --nocapture --test-threads=1 system_audio_is 2>&1 | grep -E "TAP|panick|nothing|instead"; done; done
SwitchAudioSource -t output -s "BlackHole 2ch"; $T --nocapture --test-threads=1 everything_ the_sound_card 2>&1 | grep -E "SYNC|SOUND sound|REC S|REC M|panic|ok"
