export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO; git fetch -q origin mac-port && git reset -q --hard FETCH_HEAD; git log --oneline | head -1
nohup cargo build --release > build.log 2>&1 &
cat setup.log | cut -c1-160 | head -50; which cliclick SwitchAudioSource ffmpeg cargo nasm cmake ninja meson; SwitchAudioSource -a; sleep 60; tail -2 build.log
