export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
mkdir -p ~/demo; cp $RUNNER_TEMP/in/demo/* ~/demo/; sed -i '' "s#/tmp/demo/#$HOME/demo/#g" ~/demo/demo.camtux
ls -la ~/demo; python3 -c "
import json;d=json.load(open('$HOME/demo/demo.camtux'));print(json.dumps(d)[:1500])"
ls -laR ~/Library/Application\ Support/camtux | head -40
time open ~/demo/demo.camtux
shot o1 2
shot o2 4
pgrep -lf -i 'camtux|ffmpeg|ffprobe'
