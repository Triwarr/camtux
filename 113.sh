export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd ~/probe; mkdir -p src/bin; sed 's/h.default_output_device().unwrap()/h.output_devices().unwrap().find(|d| d.description().is_ok_and(|x| x.name().contains("BlackHole"))).unwrap()/' src/main.rs > src/bin/two.rs; cargo build 2>&1 | tail -2
log stream --style compact --predicate 'subsystem=="com.apple.TCC" AND eventMessage CONTAINS "AUTHREQ_CTX" AND eventMessage CONTAINS "Microphone"' > ~/tcc.log 2>&1 & L=$!
sleep 1; ./target/debug/two; date; afplay /System/Library/Sounds/Glass.aiff;sleep 2; kill $L; cut -c1-260 ~/tcc.log | head -20
sed -n '/fn configure_stream_format_and_buffer/,/^}/p' ~/.cargo/registry/src/*/cpal-0.18.2/src/host/coreaudio/macos/device.rs | head -80
grep -rn "AudioUnitInitialize\|EnableIO" ~/.cargo/registry/src/*/coreaudio-rs-*/src/audio_unit/*.rs | head
